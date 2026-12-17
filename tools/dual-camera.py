"""Schedule two USB hosts using monotonic clock offsets. No camera clock writes."""
import argparse
import csv
from contextlib import redirect_stdout
from pathlib import Path
import concurrent.futures
from fractions import Fraction
import json
import re
import shlex
import subprocess
import time
import sys


PREFLIGHT_SECONDS = 30
CLOSE_SECONDS = 4


def now():
    return time.monotonic_ns() // 1000


def send(proc, text):
    proc.stdin.write(text + "\n")
    proc.stdin.flush()


def prepare(item):
    model, proc = item
    ready = proc.stdout.readline().strip()
    if not ready.startswith(f"READY {model} "):
        raise RuntimeError(f"{model} USB preflight failed")
    samples = []
    for _ in range(20):
        start = now()
        send(proc, "ping")
        remote = int(proc.stdout.readline())
        end = now()
        samples.append((end - start, remote - (start + end) // 2))
    rtt, offset = min(samples)
    if rtt > 20000:
        raise RuntimeError(f"{model} minimum host round trip exceeded 20 ms")
    return ready, rtt, offset


def relative_start(text, upper):
    """Return field 24 relative to the requested deadline, in microseconds."""
    first = re.search(r"FIRST relative_us=(-?\d+) post_us=(-?\d+)", text)
    clock = re.search(r"MEDIA rtt_us=(\d+)/(\d+)", text)
    if not (first and clock):
        return None
    a, b = map(int, first.groups())
    if not (0 <= a < upper and 0 <= b < upper):
        return None
    if abs(a - b) > 20000 or max(map(int, clock.groups())) > 20000:
        return None
    return (a + b) // 2


def alignment(outputs, delay):
    """Estimate overlap in microseconds. Positive skew means X5 starts later."""
    starts, durations = [], []
    for text, shift in zip(outputs, (delay, 0)):
        meta = re.search(r"META ms=(\d+)", text)
        start = relative_start(text, 7_000_000)
        if not meta or start is None:
            return None
        starts.append(shift + start)
        lengths = [int(meta[1]) * 1000]
        lengths.extend(round(float(v) * 1e6) for v in re.findall(r"TRACK .*?secs=([\d.]+)", text))
        durations.append(min(lengths))
    if len(starts) != 2:
        return None
    trims = [max(starts) - start for start in starts]
    span = min(duration - trim for duration, trim in zip(durations, trims))
    if span <= 0:
        return None
    return dict(x5_minus_x6_us=starts[0] - starts[1], x5_trim_us=trims[0],
                x6_trim_us=trims[1], overlap_us=span)


CADENCE = r"^CADENCE scale=(\d+) ticks=(\d+) count=(\d+) first_us=(\d+)$"


def frame_plan(outputs, estimate):
    """Convert a usable clock estimate to zero-based presentation-frame starts."""
    if estimate is None or len(outputs) != 2:
        return None
    plan = {}
    residual = Fraction(estimate["x5_minus_x6_us"])
    for model, text in zip(("x5", "x6"), outputs):
        cadence = re.findall(CADENCE, text, re.M)
        if len(cadence) != 1:
            return None
        scale, ticks, count, first = map(int, cadence[0])
        if not (scale and ticks and first and count >= 2):
            return None
        step = Fraction(1_000_000 * ticks, scale)
        trim = estimate[model + "_trim_us"]
        start = int(trim / step + Fraction(1, 2))
        if start >= count or start * step >= trim + estimate["overlap_us"]:
            return None
        residual += start * step * (1 if model == "x5" else -1)
        rate = Fraction(scale, ticks)
        plan[model] = dict(start_frame=start, rate_num=rate.numerator, rate_den=rate.denominator,
                           frame_count=count, first_frame_us=first)
    if abs(residual) >= estimate["overlap_us"]:
        return None
    plan["residual_x5_minus_x6_us"] = round(residual)
    return plan


def frame_map(plan, estimate):
    """Match presentation timestamps at the slower cadence. Never extend a track."""
    step = {m: Fraction(1_000_000 * plan[m]["rate_den"], plan[m]["rate_num"])
            for m in ("x5", "x6")}
    slow, fast = sorted(step, key=step.get, reverse=True)
    trim = {m: estimate[m + "_trim_us"] for m in step}
    end = estimate["overlap_us"]
    for i in range(plan[slow]["start_frame"], plan[slow]["frame_count"]):
        t = i * step[slow] - trim[slow]
        if t >= end:
            break
        # The first kept picture can precede zero by up to half a frame.
        j = int((t + trim[fast]) / step[fast] + Fraction(1, 2))
        if j < plan[fast]["start_frame"]:
            continue
        if j >= plan[fast]["frame_count"]:
            break
        u = j * step[fast] - trim[fast]
        if u >= end:
            break
        if abs(u-t) > step[fast]/2:
            continue
        frames = {slow: i, fast: j}
        yield (frames["x5"], frames["x6"], round(t), round(t-u if slow=="x5" else u-t))


def bookmark_pairs(plan, estimate, offsets):
    """Locate saved bookmarks on the shared timeline without using them as sync cues."""
    if not plan or not offsets or not any(offsets):
        return []
    rows = list(frame_map(plan, estimate))
    if not rows:
        return []
    period = max(Fraction(1_000_000 * plan[m]["rate_den"], plan[m]["rate_num"])
                 for m in ("x5", "x6"))
    results = []
    for model, stamps in zip(("x5", "x6"), offsets):
        for stamp in stamps:
            t = stamp - estimate[model + "_trim_us"]
            if not 0 <= t < estimate["overlap_us"]:
                continue
            index = min(range(len(rows)), key=lambda i: abs(rows[i][2] - t))
            x5, x6, slower, delta = rows[index]
            if abs(slower - t) <= period / 2 + Fraction(1, 2):
                results.append(dict(source=model, offset_us=stamp, shared_us=t, row=index,
                                    x5_frame=x5, x6_frame=x6, rounding_us=slower - t,
                                    x5_minus_x6_us=delta))
    return sorted(results, key=lambda item: item["shared_us"])


def write_frame_map(path, plan, estimate):
    if plan is None:
        raise ValueError("Both workers need --measure and consistent presentation timestamps.")
    rows = list(frame_map(plan, estimate))
    if not rows:
        raise ValueError("No shared presentation frames within the overlap.")
    with path.open("x", newline="", encoding="utf-8") as out:
        writer = csv.writer(out)
        writer.writerow(("x5_frame", "x6_frame", "slower_start_us", "estimated_x5_minus_x6_us"))
        writer.writerows(rows)
    return len(rows)


def both(pool, processes, action, timeout, phase):
    # Stop waiting on the other host as soon as either host fails.
    tasks = {model: pool.submit(action, (model, proc)) for model, proc in processes.items()}
    done, pending = concurrent.futures.wait(
        tasks.values(), timeout=max(0, timeout), return_when=concurrent.futures.FIRST_EXCEPTION)
    for future in done:
        future.result()
    if pending:
        missing = ", ".join(model for model, job in tasks.items() if job in pending)
        if phase == "save verification":
            raise RuntimeError(f"{missing} {phase} timed out. Check both cameras.")
        raise RuntimeError(f"{missing} {phase} timed out. Pair cancelled before go.")
    return [job.result() for job in tasks.values()]


def close_workers(processes, committed):
    for proc in processes.values():
        try:
            proc.stdin.close()
        except BrokenPipeError:
            pass
    for proc in processes.values():
        # After even one go, a worker may own the only scheduled stop.
        if committed:
            proc.wait()
            continue
        try:
            proc.wait(timeout=CLOSE_SECONDS)
        except subprocess.TimeoutExpired:
            proc.terminate()
            try:
                proc.wait(timeout=CLOSE_SECONDS)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


def matched_manual(results, wb=False):
    """Validate each response before comparing. ISO and shutter µs are integers."""
    iso = {100, 125, 160, 200, 250, 320, 400, 500, 640, 800, 1000, 1250, 1600, 2000, 2500, 3200, 6400}
    rates = (8000, 6400, 5000, 4000, 3200, 2500, 2000, 1600, 1250, 1000, 800, 640,
             500, 400, 320, 240, 200, 160, 120, 100, 80, 60, 50, 40, 30)
    times = {(1_000_000 + d // 2) // d for d in rates}
    values = []
    for ready, _, _ in results:
        tokens = ready.split()
        manual = [v for v in tokens if v.startswith("manual=")]
        if len(manual) != 1:
            raise RuntimeError("Missing or ambiguous manual exposure.")
        m = re.fullmatch(r"manual=([1-9][0-9]{2,3})/([1-9][0-9]{2,4})", manual[0])
        # Existing 4K30 workers send no fps token. Require an explicit 25
        # from both new workers for 4K25, including the second read at arm.
        fps = [v for v in tokens if v.startswith("fps=")]
        if fps and fps != ["fps=25"]:
            raise RuntimeError("Unsupported manual frame rate.")
        if fps:
            manual += fps
        valid = times | {40000} if fps else times
        if not m or int(m[1]) not in iso or int(m[2]) not in valid:
            raise RuntimeError("Unsupported manual exposure.")
        if wb:
            balance = [v for v in tokens if v.startswith("wb=")]
            if len(balance) != 1 or balance[0] not in {f"wb={k}" for k in range(2000, 10001, 200)}:
                raise RuntimeError("Select a fixed white balance on each camera.")
            manual += balance
        values.append(" ".join(manual))
    if len(values) != 2 or values[0] != values[1]:
        raise RuntimeError("Manual settings differ. Pair cancelled.")
    return values[0]


def check_shutters(manual, outputs):
    """Compare first-second medians with the armed command and each other."""
    target = int(manual.split()[0].split("/")[1]) * 1000
    measured = {}
    for model, text in zip(("x5", "x6"), outputs):
        ns = re.findall(r"^SHUTTER first_second_ns=([1-9]\d{0,8})$", text, re.M)
        if len(ns) == 1:
            measured[model] = int(ns[0])
    # Allow one percent plus the half-microsecond rounding of the command.
    mismatch = any(abs(t - target) * 100 > target + 50000 for t in measured.values())
    if len(measured) == 2:
        mismatch |= abs(measured["x5"] - measured["x6"]) * 100 > target
    status = "mismatch" if mismatch else "consistent" if len(measured) == 2 else "unverified"
    ranges = {}
    for model, text in zip(("x5", "x6"), outputs):
        cadence = re.findall(CADENCE, text, re.M)
        rows = re.findall(r"^PRIMARY frames=(\d+) leading=\d+ trailing=\d+ min_ns=(\d+) max_ns=(\d+) "
                          r"last_error_us=-?\d+ max_error_us=(\d+)$", text, re.M)
        if len(rows) != 1 or len(cadence) != 1:
            continue
        n, lo, hi, error = map(int, rows[0])
        scale, ticks, frames, first = map(int, cadence[0])
        if (scale and first and n == frames and n >= 2 and 0 < lo <= hi <= 1_000_000_000
                and 2 * error * scale < ticks * 1_000_000):
            ranges[model] = [lo, hi]
    values = [t for bounds in ranges.values() for t in bounds]
    outside = any(abs(t - target) * 100 > target + 50000 for t in values)
    if len(ranges) == 2:
        outside |= (max(values) - min(values)) * 100 > target
    full = "mismatch" if outside else "consistent" if len(ranges) == 2 else "unverified"
    return dict(status="mismatch" if outside else status, requested_ns=target, first_second_ns=measured,
                full_clip=full, primary_range_ns=ranges)


def cue_plan(log, indices):
    """Align the two frames showing a shared visible event. Ignore camera clocks."""
    if " timelapse interval_ms=" in log:
        raise ValueError("Use standard recording logs for event alignment.")
    sections = re.split(r"^(x[56]) TIMING ", log, flags=re.M)
    if len(indices) != 2 or sections[1::2] != ["x5", "x6"]:
        raise ValueError("Supply a log from one paired recording.")
    tracks = sections[2::2]
    cue, length = [], []
    for text, frame in zip(tracks, indices):
        if "idle=true" not in text.partition("\n")[0].split() or not re.search(
                r"^SAVED additions=[1-9]\d*\b", text, re.M):
            raise ValueError("Both recordings need a confirmed save and stop.")
        rates = re.findall(CADENCE, text, re.M)
        if len(rates) != 1:
            raise ValueError("Each worker needs one measured constant cadence.")
        scale, ticks, count, first = map(int, rates[0])
        if not (scale and ticks and first and 2 <= count <= 100000 and 0 <= frame < count):
            raise ValueError("Invalid cadence or cue outside the recorded frames.")
        step = Fraction(1_000_000 * ticks, scale)
        cue.append(frame * step)
        length.append(count * step)
    skew = cue[1] - cue[0]
    trims = [max(0, -skew), max(0, skew)]
    overlap = min(span - trim for span, trim in zip(length, trims))
    estimate = dict(x5_minus_x6_us=skew, x5_trim_us=trims[0],
                    x6_trim_us=trims[1], overlap_us=overlap)
    plan = frame_plan(tracks, estimate)
    if not plan or not any(row[:2] == tuple(indices) and row[3] == 0
                           for row in frame_map(plan, estimate)):
        raise ValueError("No usable overlap containing both cue frames.")
    return plan, estimate


def check_second_cue(plan, first, second):
    """Compare two visible events without stretching either video."""
    if len(first) != 2 or len(second) != 2:
        raise ValueError("Use one frame from each camera for both events.")
    spans, steps = [], []
    for m, a, b in zip(("x5", "x6"), first, second):
        video = plan[m]
        if not 0 <= a < b < video["frame_count"]:
            raise ValueError(f"{m} needs a later check frame inside the recording.")
        step = Fraction(1_000_000 * video["rate_den"], video["rate_num"])
        steps.append(step)
        spans.append((b - a) * step)
    # Assuming the first frame showing each event, an interval between
    # two events can differ from the observed interval by up to one
    # presentation frame per camera, even with perfectly matched clocks.
    band = sum(steps)
    difference = spans[0] - spans[1]
    return dict(x5_span_us=round(spans[0]), x6_span_us=round(spans[1]),
                x5_minus_x6_us=round(difference), frame_bound_us=round(band),
                exceeds_frame_bound=abs(difference) > band)


def check_cues(plan, first, later):
    """Check event order and the full range of observed clock differences."""
    # At constant rates each difference of event times can vary by one
    # period per camera. The extremes suffice to check every pair.
    def period(m):
        return Fraction(1_000_000 * plan[m]["rate_den"], plan[m]["rate_num"])

    x5, x6 = period("x5"), period("x6")
    previous = first
    low = high = first[1] * x6 - first[0] * x5
    anchor = low
    for event in later:
        check_second_cue(plan, previous, event)
        offset = event[1] * x6 - event[0] * x5
        low, high = min(low, offset), max(high, offset)
        previous = event
    if high - low > x5 + x6:
        raise ValueError("Event spacing disagrees beyond frame rounding. Check all cues before mapping.")
    return dict(events=len(later) + 1, spread_us=round(high - low),
                max_change_from_first_us=round(max(high - anchor, anchor - low)),
                frame_bound_us=round(x5 + x6))


def cue_main(argv):
    parser = argparse.ArgumentParser(prog=f"{Path(sys.argv[0]).name} cue",
                                     description="Align measured originals at a shared visible event.")
    parser.add_argument("log", type=Path, help="Standard output of one record run with both workers measured")
    parser.add_argument("--frames", nargs=2, type=int, required=True, metavar=("X5", "X6"),
                        help="Zero-based presentation-frame indices of the same event")
    parser.add_argument("--check-frames", nargs=2, action="append", type=int, metavar=("X5", "X6"),
                        help="Check a later shared event. Repeat in chronological order")
    parser.add_argument("--frame-map", type=Path, required=True, metavar="CSV")
    args = original_options(parser, argv)
    try:
        log = args.log.read_text(encoding="utf-8")
        plan, estimate = cue_plan(log, args.frames)
        if args.originals:
            verify_originals(log, args.originals, args.inspector)
            print("ORIGINALS metadata_matched=true")
        if args.check_frames is not None:
            summary = check_cues(plan, args.frames, args.check_frames)
            for event in args.check_frames:
                comparison = check_second_cue(plan, args.frames, event)
                print("CUE_CHECK", json.dumps(comparison, sort_keys=True))
            if len(args.check_frames) > 1:
                print("CUE_SERIES", json.dumps(summary, sort_keys=True))
        count = write_frame_map(args.frame_map, plan, estimate)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    print("CUE", *(f"{k}={round(v)}" for k, v in estimate.items()))
    print("FRAMES", json.dumps(plan, sort_keys=True))
    print("FRAME_MAP", f"pairs={count}")


def lapse_summary(text, spacing):
    """Keep encoded frame count distinct from the optional exposure sample count."""
    tracks = re.findall(r"^TRACK 3840x3840 frames=(\d+) secs=", text, re.M)
    if len(tracks) != 2 or tracks[0] != tracks[1] or not int(tracks[0]):
        raise ValueError("Expected two equally long 8K timelapse tracks.")
    values = re.findall(r"^LAPSE exposure_us=(\[.*\])$", text, re.M)
    if len(values) != 1:
        raise ValueError("Missing or duplicate timelapse exposure report.")
    samples = json.loads(values[0])
    if any(type(t) is not int or t < 0 for t in samples):
        raise ValueError("Invalid exposure timestamp.")
    gaps = [b - a for a, b in zip(samples, samples[1:])]
    frames = int(tracks[0])
    regular = (len(samples) == frames and len(samples) > 1 and samples[0] <= 100
               and all(abs(g - spacing * 1000) <= 20000 for g in gaps))
    return dict(frames=frames, samples=len(samples), regular=regular,
                min_gap_us=min(gaps, default=None), max_gap_us=max(gaps, default=None))


def photo_spacing(results):
    for ms in (5000, 10000):
        token = f" interval interval_ms={ms} timer=0 "
        if len(results) == 2 and all(token in row[0] for row in results):
            return ms
    raise RuntimeError("Select matching 360 Interval Photo at 5 or 10 s with timers off.")


def interval_pairs(outputs):
    """Pair only reciprocal nearest photo timestamps less than 2.5 s apart."""
    def timeline(text):
        rows = re.findall(r"^SHOT first_us=(\d+) relative_us=(-?\d+) post_us=(-?\d+) ", text, re.M)
        if not rows or len(rows) != len(re.findall(r"^SHOT ", text, re.M)):
            return None
        times = []
        for raw, before, after in rows:
            # Each first-frame stamp shares this worker's pre/post media clock samples.
            reading = relative_start(f"FIRST relative_us={before} post_us={after}\n" + text, 45_000_000)
            if int(raw) <= 0 or reading is None or (times and reading <= times[-1]):
                return None
            times.append(reading)
        return times

    def nearest(t, times):
        distances = [abs(t - u) for u in times]
        best = min(distances)
        if best < 2_500_000 and distances.count(best) == 1:
            return distances.index(best)

    a, b = map(timeline, outputs)
    if not a or not b:
        return None
    pairs = []
    for i, t in enumerate(a):
        j = nearest(t, b)
        if j is not None and nearest(b[j], a) == i:
            pairs.append(dict(x5_index=i, x6_index=j, x5_minus_x6_us=t - b[j]))
    return dict(x5_us=a, x6_us=b, pairs=pairs)


def read_saved(item):
    model, proc = item
    lines = []
    for line in proc.stdout:
        if line.strip() == "SAVED":
            return "".join(lines)
        print(model, line.rstrip(), flush=True)
        lines.append(line)
    raise RuntimeError(f"{model} could not verify the photo. Check both cameras.")


def verified_markers(outputs):
    return [[int(v) for v in re.findall(
        r"^HIGHLIGHT late_us=-?\d+ offset_us=(\d+)$", text, re.M)]
        if "HIGHLIGHT verified_in_file=true" in text.splitlines() else []
        for text in outputs]


def audio_estimate(skew, durations):
    """Audio lag is measured in the files, so do not apply the trigger delay again."""
    a, b = max(0, -skew), max(0, skew)
    overlap = min(durations[0] - a, durations[1] - b)
    if overlap <= 0:
        raise ValueError("No overlapping video after audio alignment.")
    return dict(x5_minus_x6_us=skew, x5_trim_us=a, x6_trim_us=b, overlap_us=overlap)


def match_audio(paths):
    import runpy
    tool = runpy.run_path(str(Path(__file__).with_name("check-pair-audio.py")))
    match = tool["compare"](*(tool["read"](p) for p in paths))
    if not match:
        raise ValueError("No reliable shared sound. Use a visible cue or align manually.")
    return match


def replay(log, audio_fallback=None):
    """Recompute a measured pair from worker lines, ignoring printed edit suggestions."""
    sections = re.split(r"^(x[56]) TIMING ", log, flags=re.M)
    if sections[1::2] != ["x5", "x6"] or " timelapse interval_ms=" in log:
        raise ValueError("Use one ordinary paired recording log.")
    delays = re.findall(r"^(x[56]) delay_us (-?\d+)$", log, re.M)
    if ([m for m, _ in delays] != ["x5", "x6"] or int(delays[1][1]) != 0
            or abs(int(delays[0][1])) > 1_000_000):
        raise ValueError("Missing or invalid worker delays.")
    delay = int(delays[0][1])
    outputs = sections[2::2]
    for m, text in zip(("x5", "x6"), outputs):
        def one(pattern):
            rows = re.findall("^" + pattern + "$", text, re.M)
            if len(rows) != 1:
                raise ValueError(f"{m} missing or duplicate {pattern.split()[0]}")
            return rows[0]

        if not re.search(r"\bactive=Ok\(\d+\) idle=true$", text.partition("\n")[0]):
            raise ValueError(f"{m} recording or stop unconfirmed.")
        one(r"SAVED additions=[1-9]\d* mode_unchanged=true")
        one(r"META ms=[1-9]\d* .*")
        one(r"FIRST relative_us=-?\d+ post_us=-?\d+")
        one(r"MEDIA rtt_us=[1-9]\d*/[1-9]\d* drift_us=-?\d+")
        scale, ticks, n, first = map(int, one(CADENCE[1:-1]))
        if not (scale and ticks and first and 2 <= n <= 100000):
            raise ValueError(f"{m} invalid track cadence.")
        tracks = re.findall(r"^TRACK \d+x\d+ frames=(\d+) secs=(\d+\.\d+)$", text, re.M)
        if not 1 <= len(tracks) <= 2 or any(
                int(count) != n or abs(Fraction(secs) - Fraction(n * ticks, scale)) > Fraction(1, 1000)
                for count, secs in tracks):
            raise ValueError(f"{m} inconsistent video tracks.")
    pair = alignment(outputs, delay)
    plan = frame_plan(outputs, pair)
    evidence = None
    if plan is None and audio_fallback is not None:
        evidence = audio_fallback()
        durations = []
        for text in outputs:
            scale, ticks, count, _ = map(int, re.search(CADENCE, text, re.M).groups())
            durations.append(count * ticks * 1_000_000 // scale)
        pair = audio_estimate(evidence["audio_x5_minus_x6_us"], durations)
        plan = frame_plan(outputs, pair)
    if plan is None:
        raise ValueError("No reliable media clock alignment. Use cue with a shared event.")
    markers = verified_markers(outputs)
    if any(len(values) > 1 for values in markers):
        raise ValueError("More than one requested highlight per worker.")
    report = dict(version=1, x5_delay_us=delay, estimate=pair, frames=plan,
                  bookmarks=bookmark_pairs(plan, pair, markers))
    if evidence:
        report["audio_fallback"] = evidence
    return report


def original_options(parser, argv):
    parser.add_argument("--originals", type=Path, nargs=2, metavar=("X5", "X6"),
                        help="Require matching original media before writing results")
    parser.add_argument("--inspector", type=Path, help="Path to local dual_usb executable")
    args = parser.parse_args(argv)
    if args.inspector and not args.originals:
        parser.error("--inspector requires --originals")
    if args.inspector is None:
        args.inspector = Path("target/debug/examples/dual_usb")
    return args


def verify_originals(log, paths, inspector):
    """Compare local metadata with both worker reports after validating the log."""
    outputs = re.split(r"^x[56] TIMING ", log, flags=re.M)[1:]
    if len(outputs) != 2 or len(paths) != 2:
        raise ValueError("Expected two original files and two worker reports.")
    for model, path, text, marks in zip(("x5", "x6"), paths, outputs, verified_markers(outputs)):
        if not path.is_file():
            raise ValueError(f"{model} original missing.")
        info = subprocess.run([str(inspector.resolve()), "inspect", str(path)], text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        if info.returncode:
            raise ValueError(f"{model} could not inspect original. Check worker version and file.")
        expected = [f"ORIGINAL {model} bytes={path.stat().st_size}"]
        expected.extend(line for line in text.splitlines() if line.startswith("TRACK "))
        expected.extend(line for line in text.splitlines() if line.startswith("CADENCE "))
        sizes = re.findall(r"^MEASURE bytes=(\d+) ", text, re.M)
        if sizes and sizes != [str(path.stat().st_size)]:
            raise ValueError(f"{model} original size differs from log.")
        lines = info.stdout.splitlines()
        if [line for line in lines if not line.startswith("MARK ")] != expected:
            raise ValueError(f"{model} original camera, tracks or first frame differ from log.")
        if marks and [line for line in lines if line.startswith("MARK ")] != [f"MARK {v}" for v in marks]:
            raise ValueError(f"{model} original bookmark differs from log.")


def replay_main(argv):
    parser = argparse.ArgumentParser(prog=f"{Path(sys.argv[0]).name} replay",
                                     description="Rebuild a measured recording's timing JSON offline.")
    parser.add_argument("log", type=Path)
    parser.add_argument("--frame-map", type=Path, metavar="CSV", help="New file for matched frames")
    args = original_options(parser, argv)
    try:
        log = args.log.read_text(encoding="utf-8")
        def fallback():
            verify_originals(log, args.originals, args.inspector)
            return match_audio(args.originals)
        report = replay(log, fallback if args.originals else None)
        if args.originals:
            if "audio_fallback" not in report:
                verify_originals(log, args.originals, args.inspector)
            report["original_metadata_matched"] = True
        if args.frame_map:
            report["pairs"] = write_frame_map(args.frame_map, report["frames"], report["estimate"])
    except (OSError, ValueError, subprocess.CalledProcessError, ImportError) as error:
        parser.error(str(error))
    print(json.dumps(report, sort_keys=True))


def main():
    if sys.argv[1:2] == ["replay"]:
        return replay_main(sys.argv[2:])
    if sys.argv[1:2] == ["cue"]:
        return cue_main(sys.argv[2:])
    parser = argparse.ArgumentParser(
        description=__doc__, epilog="Offline alignment commands include replay --help and cue --help")
    parser.add_argument("action", choices=["check", "record", "preview", "photo", "timelapse", "interval", "series"])
    parser.add_argument("--x5", help="X5 worker command including x5 argument")
    parser.add_argument("--x6", help="X6 worker command including x6 argument")
    parser.add_argument("--solo", action="store_true",
                        help="Inspect one worker with check or preview. No capture commands.")
    parser.add_argument("--x5-delay-us", type=int, default=0, help="Signed start and stop offset relative to X6")
    parser.add_argument("--seconds", type=int, help="Recording command interval in whole seconds (7–60, default 7)")
    parser.add_argument("--highlight-at", type=int, metavar="SECOND",
                        help="Request one saved bookmark this many seconds after each start command")
    parser.add_argument("--require-light", action="store_true",
                        help="Preview first and cancel recording unless both hosts report variation")
    parser.add_argument("--light", action="store_true",
                        help="Check preview brightness with ffmpeg on each worker host")
    parser.add_argument("--match-manual", action="store_true",
                        help="Require matching manual ISO and shutter on FreeFrame 4K25/30 MegaView or 360 Single Photo")
    parser.add_argument("--match-wb", action="store_true",
                        help="Require matching fixed white balance as well as manual ISO and shutter")
    parser.add_argument("--frame-map", type=Path, metavar="CSV",
                        help="Record, measure both originals and save nearest presentation-frame pairs")
    args = parser.parse_args()
    if args.solo:
        if (args.action not in ("check", "preview") or bool(args.x5) == bool(args.x6)
                or args.match_manual or args.match_wb or args.x5_delay_us):
            parser.error("--solo needs check or preview with exactly one worker, no matching or delay")
    elif not args.x5 or not args.x6:
        parser.error("paired operation requires both --x5 and --x6")
    if args.frame_map is not None:
        if args.action != "record":
            parser.error("--frame-map requires record")
        if args.frame_map.exists() or args.frame_map.is_symlink() or not args.frame_map.parent.is_dir():
            parser.error("choose an unused frame map path inside an existing directory")
    args.match_manual |= args.match_wb
    if args.match_manual and args.action not in ("check", "record", "photo", "series"):
        parser.error("--match-manual requires check, record, photo or series")
    if args.highlight_at is not None:
        if args.seconds is None:
            args.seconds = 7
        if args.action != "record" or not 4 <= args.highlight_at <= args.seconds - 3:
            parser.error("highlight needs record, at least 4 seconds after start and 3 before stop")
    spacing = None
    suffix, armed = "", "ARMED"
    if args.light:
        if args.action != "preview":
            parser.error("--light requires preview")
        armed += " light"
    if args.action == "interval":
        if args.seconds not in (None, 30) or args.x5_delay_us:
            parser.error("interval requires 30 seconds and zero delay")
        suffix = " 30"
    elif args.action == "timelapse":
        if args.seconds not in (None, 30, 60) or args.x5_delay_us:
            parser.error("timelapse requires 30 or 60 seconds and zero delay")
        seconds = args.seconds or 30
        spacing = 2000 if seconds == 30 else 5000
        suffix, armed = f" {seconds}", f"ARMED seconds={seconds} interval_ms={spacing}"
    elif args.seconds is not None:
        if args.action != "record" or not 7 <= args.seconds <= 60:
            parser.error("--seconds requires record and a value from 7 to 60")
        suffix = f" {args.seconds}"
        armed = f"ARMED seconds={args.seconds}"
    if args.highlight_at is not None:
        marker = f" highlight={args.highlight_at}"
        suffix += marker
        armed += marker
    if abs(args.x5_delay_us) > 1000000:
        parser.error("delay exceeds one second")
    if args.action == "check" and args.x5_delay_us:
        parser.error("check does not schedule a capture")
    profiles = None
    if args.require_light:
        if args.action != "record":
            parser.error("--require-light requires record")
        preview = argparse.Namespace(**vars(args))
        preview.action = "preview"
        preview.light = True
        preview.frame_map = None
        preview.x5_delay_us = 0
        # Keep the recorded log replayable with only one pair of deadlines.
        with redirect_stdout(sys.stderr):
            profiles = run_workers(preview, "", "ARMED light", verify_light=True)
    run_workers(args, suffix, armed, profiles=profiles, spacing=spacing)


def run_workers(args, suffix, armed, *, profiles=None, verify_light=False, spacing=None):
    processes = {}
    checked = committed = False
    pool = concurrent.futures.ThreadPoolExecutor(2)
    try:
        for model, cmd in (("x5", args.x5), ("x6", args.x6)):
            if cmd is None and args.solo:
                continue
            command = shlex.split(cmd)
            if not command:
                raise ValueError(f"Missing {model} worker command")
            if (args.frame_map is not None or args.action == "timelapse") and "--measure" not in command:
                command.append("--measure")
            if args.light:
                command.append("--light")
            if args.action == "series":
                command.append("--series")
            if args.match_manual:
                command.append("--match-manual")
                if args.match_wb:
                    command.append("--match-wb")
            processes[model] = subprocess.Popen(
                command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                start_new_session=True,
            )
        results = both(pool, processes, prepare, PREFLIGHT_SECONDS, "preflight")
        if args.match_manual:
            stills = [" photo timer=0 " in r[0] for r in results]
            if any(stills) and not all(stills):
                raise RuntimeError("Both cameras must use the same capture type.")
            manual = matched_manual(results, args.match_wb)
            armed += " " + manual
            if manual.split()[0].endswith("/40000"):
                print("WARNING X6 recorded about 1/30 at 1/25 on both lenses in 4K25. Try 1/50.", flush=True)
        current = [row[0].split(" files=", 1)[0] for row in results]
        if args.match_manual:
            current.append(manual)
        if profiles is not None and current != profiles:
            raise RuntimeError("Profile changed after preview. Recording cancelled.")
        if args.action == "check":
            for model, (ready, rtt, _) in zip(processes, results):
                print(model, ready, "min_rtt_us", rtt, flush=True)
            checked = True
            return
        if args.action in ("photo", "series"):
            if not all(" photo timer=0 " in row[0] for row in results):
                raise RuntimeError("Select 360 Single Photo with timers off on both cameras.")
        if args.action == "timelapse" and not all(
                f" timelapse interval_ms={spacing} res=167 " in row[0] for row in results):
            raise RuntimeError(f"Select 360 Timelapse 8K30 at {spacing // 1000} s spacing on both cameras.")
        if args.action == "interval":
            spacing = photo_spacing(results)
            armed = f"ARMED seconds=30 interval_ms={spacing}"
        target = now() + 2500000
        series = args.action == "series"
        action = "photo" if series else args.action
        for index in range(3 if series else 1):
            if index:
                target += 20_000_000
                time.sleep(max(0, (target - now() - 4_000_000) / 1e6))
                results = both(pool, processes, prepare, (target - now() - 1_500_000) / 1e6, "preflight")
                if args.match_manual and matched_manual(results, args.match_wb) != manual:
                    raise RuntimeError("Exposure changed between photos. Remaining shots cancelled.")
                if not all(" photo timer=0 " in row[0] for row in results):
                    raise RuntimeError("Single photo setup changed. Remaining shots cancelled.")
            for model, (ready, rtt, offset) in zip(processes, results):
                print(model, ready, "min_rtt_us", rtt, flush=True)
                delay = args.x5_delay_us if model == "x5" else 0
                print(model, "delay_us", delay, flush=True)
                send(processes[model], f"{action} {target + offset + delay}{suffix}")

            def confirm(item):
                model, proc = item
                if proc.stdout.readline().strip() != armed:
                    raise RuntimeError(f"{model} could not arm. Pair cancelled.")

            cutoff = target + min(0, args.x5_delay_us) - 100000
            both(pool, processes, confirm, (cutoff - now()) / 1e6, "arming")
            if now() > cutoff:
                raise RuntimeError("Insufficient scheduling lead. Pair cancelled.")
            committed = True
            for proc in processes.values():
                send(proc, "go")
            if series:
                outputs = both(pool, processes, read_saved, 100, "save verification")
                stamps = [relative_start(text, 20_000_000) for text in outputs]
                if None in stamps:
                    raise RuntimeError("Photos saved. Series stopped due to unreliable timing.")
                delta = stamps[0] + args.x5_delay_us - stamps[1]
                print("SERIES", f"shot={index+1} x5_minus_x6_us={delta}", flush=True)
        if series:
            if any(proc.wait() != 0 for proc in processes.values()):
                raise RuntimeError("Series saved. Check USB session closure.")
            return
        outputs = []
        failed = False
        for model, proc in processes.items():
            outputs.append(proc.stdout.read().strip())
            print(model, outputs[-1], flush=True)
            failed |= proc.wait() != 0
        if failed and args.solo:
            raise SystemExit("Preview did not complete. Check camera state.")
        if failed:
            raise SystemExit("Incomplete pair. Check both cameras before another take.")
        if args.light:
            unsuitable = []
            for model, out in zip(processes, outputs):
                status = re.findall(r"^LIGHT .* status=(flat|dark|variation)$", out, re.M)
                if len(status) != 1:
                    raise RuntimeError(f"{model} preview brightness unverified.")
                if status != ["variation"]:
                    unsuitable.append(model)
                    print(f"WARNING {model} preview is {status[0]}. Inspect lighting and exposure.")
            if verify_light and unsuitable:
                raise RuntimeError(f"Recording cancelled after preview on {', '.join(unsuitable)}.")
            return current
        if args.action == "interval":
            matches = interval_pairs(outputs)
            print("INTERVAL", json.dumps(matches, sort_keys=True))
            if matches is None:
                print("Photos saved. No reliable timestamp comparison.")
            else:
                counts = [len(matches[k]) for k in ("x5_us", "x6_us")]
                if max(matches["x5_us"][-1], matches["x6_us"][-1]) >= 30_000_000:
                    print("WARNING At least one photo timestamp falls beyond the 30 s window.")
                expected = 30_000 // spacing
                if min(counts) < expected:
                    print(f"WARNING Fewer than {expected} photos in 30 seconds. Check actual spacing.")
                if len(matches["pairs"]) < max(counts):
                    print("WARNING Some photos have no close match.")
        if args.action == "timelapse":
            a, b = [lapse_summary(out, spacing) for out in outputs]
            print("TIMELAPSE", json.dumps(dict(x5=a, x6=b), sort_keys=True))
            if not a["regular"] or not b["regular"] or a["frames"] != b["frames"]:
                print("WARNING Check timelapse frame counts and spacing before pairing.")
        if args.action in ("photo", "timelapse"):
            stamps = [relative_start(text, 20_000_000) for text in outputs]
            if None in stamps:
                print("Capture saved. No reliable timestamp comparison.")
            else:
                delta = stamps[0] + args.x5_delay_us - stamps[1]
                print("PHOTO_CLOCK" if args.action == "photo" else "TIMELAPSE_CLOCK", f"x5_minus_x6_us={delta}")
        if args.action == "record":
            if args.match_manual:
                audit = check_shutters(manual, outputs)
                print("SHUTTER_CHECK", json.dumps(audit, sort_keys=True))
                if audit["status"] == "mismatch":
                    print("WARNING Saved shutter times differ from the target or each other. Verify the originals before editing.")
            pair = alignment(outputs, args.x5_delay_us)
            if pair is None:
                raise SystemExit("Recorded. Timing unavailable or unstable. Check alignment manually.")
            print("ESTIMATE", *(f"{k}={v}" for k, v in pair.items()))
            plan = frame_plan(outputs, pair)
            if plan is not None:
                print("FRAMES", json.dumps(plan, sort_keys=True))
                if args.highlight_at is not None:
                    offsets = verified_markers(outputs)
                    print("BOOKMARKS", json.dumps(bookmark_pairs(plan, pair, offsets), sort_keys=True))
            if args.frame_map is not None:
                try:
                    count = write_frame_map(args.frame_map, plan, pair)
                except (ValueError, OSError) as error:
                    raise SystemExit(f"Recorded. Could not save frame map: {error}") from error
                print("FRAME_MAP", f"pairs={count}")
    except (OSError, RuntimeError, ValueError) as error:
        raise SystemExit(str(error)) from error
    finally:
        # Close the pipes before joining threads blocked in readline().
        close_workers(processes, committed)
        pool.shutdown()
        for proc in processes.values():
            proc.stdout.close()
        if checked:
            for model, proc in processes.items():
                if proc.returncode != 0:
                    raise SystemExit(f"{model} did not close cleanly after check.")


if __name__ == "__main__":
    main()
