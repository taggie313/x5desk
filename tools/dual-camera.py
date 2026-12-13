"""Schedule two USB hosts using monotonic clock offsets. No camera clock writes."""
import argparse
import concurrent.futures
from fractions import Fraction
import json
import re
import shlex
import subprocess
import time


def now():
    return time.monotonic_ns() // 1000


def send(proc, text):
    proc.stdin.write(text + "\n")
    proc.stdin.flush()


def prepare(item):
    model, proc = item
    ready = proc.stdout.readline().strip()
    if not ready.startswith(f"READY {model} "):
        raise RuntimeError("USB preflight failed")
    samples = []
    for _ in range(20):
        start = now()
        send(proc, "ping")
        remote = int(proc.stdout.readline())
        end = now()
        samples.append((end - start, remote - (start + end) // 2))
    rtt, offset = min(samples)
    if rtt > 20000:
        raise RuntimeError("minimum host round trip exceeded 20 ms")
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


def frame_plan(outputs, estimate):
    """Convert a usable clock estimate to zero-based presentation-frame starts."""
    if estimate is None or len(outputs) != 2:
        return None
    plan = {}
    residual = Fraction(estimate["x5_minus_x6_us"])
    for model, text in zip(("x5", "x6"), outputs):
        cadence = re.findall(
            r"^CADENCE scale=(\d+) ticks=(\d+) count=(\d+) first_us=(\d+)$", text, re.M)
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["record", "preview", "photo"])
    parser.add_argument("--x5", required=True, help="X5 worker command including x5 argument")
    parser.add_argument("--x6", required=True, help="X6 worker command including x6 argument")
    parser.add_argument("--x5-delay-us", type=int, default=0, help="Signed start and stop offset relative to X6")
    parser.add_argument("--seconds", type=int, help="Recording command interval in whole seconds (7–60, default 7)")
    parser.add_argument("--highlight-at", type=int, metavar="SECOND",
                        help="Request one saved bookmark this many seconds after each start command")
    args = parser.parse_args()
    if args.highlight_at is not None:
        if args.seconds is None:
            args.seconds = 7
        if args.action != "record" or not 4 <= args.highlight_at <= args.seconds - 3:
            parser.error("highlight needs record, at least 4 seconds after start and 3 before stop")
    suffix, armed = "", "ARMED"
    if args.seconds is not None:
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
    processes = {}
    try:
        for model, cmd in (("x5", args.x5), ("x6", args.x6)):
            processes[model] = subprocess.Popen(
                shlex.split(cmd), stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                start_new_session=True,
            )
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            results = list(pool.map(prepare, processes.items()))
        if args.action == "photo":
            if not all(" photo timer=0 " in row[0] for row in results):
                raise RuntimeError("Select 360 Single Photo with timers off on both cameras.")
        target = now() + 2500000
        for model, (ready, rtt, offset) in zip(processes, results):
            print(model, ready, "min_rtt_us", rtt, flush=True)
            delay = args.x5_delay_us if model == "x5" else 0
            print(model, "delay_us", delay, flush=True)
            send(processes[model], f"{args.action} {target + offset + delay}{suffix}")
        for proc in processes.values():
            if proc.stdout.readline().strip() != armed:
                raise RuntimeError("One host could not arm. Pair cancelled.")
        if target + min(0, args.x5_delay_us) - now() < 100000:
            raise RuntimeError("Insufficient scheduling lead. Pair cancelled.")
        for proc in processes.values():
            send(proc, "go")
        outputs = []
        failed = False
        for model, proc in processes.items():
            outputs.append(proc.stdout.read().strip())
            print(model, outputs[-1], flush=True)
            failed |= proc.wait() != 0
        if failed:
            raise SystemExit("Incomplete pair. Check both cameras before another take.")
        if args.action == "photo":
            stamps = [relative_start(text, 20_000_000) for text in outputs]
            if None in stamps:
                print("Photos saved. No reliable timestamp comparison.")
            else:
                delta = stamps[0] + args.x5_delay_us - stamps[1]
                print("PHOTO_CLOCK", f"x5_minus_x6_us={delta}")
        if args.action == "record":
            pair = alignment(outputs, args.x5_delay_us)
            if pair is None:
                raise SystemExit("Recorded. Timing unavailable or unstable. Check alignment manually.")
            print("ESTIMATE", *(f"{k}={v}" for k, v in pair.items()))
            plan = frame_plan(outputs, pair)
            if plan is not None:
                print("FRAMES", json.dumps(plan, sort_keys=True))
    except (BrokenPipeError, RuntimeError, ValueError) as error:
        raise SystemExit(str(error)) from error
    finally:
        for proc in processes.values():
            try:
                proc.stdin.close()
            except BrokenPipeError:
                pass
        for proc in processes.values():
            proc.wait()


if __name__ == "__main__":
    main()
