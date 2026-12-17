"""Offline tests for paired USB timing and cancellation."""
from pathlib import Path
import io
from fractions import Fraction
import runpy
import tempfile
import unittest
from unittest.mock import patch

tool = runpy.run_path(str(Path(__file__).with_name("dual-camera.py")))
alignment = tool["alignment"]


def clip(start, drift=0, duration=5000):
    return (f"MEDIA rtt_us=7000/7900\nMETA ms={duration} fps=30\n"
            f"FIRST relative_us={start} post_us={start + drift}\n")


class Replay(unittest.TestCase):
    LOG = ("x5 delay_us 853169\nx6 delay_us 0\n" + "".join(
        f"{model} TIMING start=1 active=Ok(17) idle=true\n"
        "MEDIA rtt_us=5000/6000 drift_us=1\n"
        "SAVED additions=2 mode_unchanged=true\n"
        "META ms=2400 fps=25\n"
        "FIRST relative_us=1200000 post_us=1200001\n"
        "TRACK 3840x3840 frames=60 secs=2.400000\n"
        "HIGHLIGHT late_us=0 offset_us=1000000\n"
        "HIGHLIGHT verified_in_file=true\n"
        "CADENCE scale=25 ticks=1 count=60 first_us=100\n"
        for model in ("x5", "x6")))

    def test_bad_clock_audio_recovery(self):
        broken = self.LOG.replace("relative_us=1200000", "relative_us=3244452265")
        with self.assertRaises(ValueError):
            tool["replay"](broken)
        for skew in (-125500, 659500):
            result = tool["replay"](broken, lambda: {"audio_x5_minus_x6_us": skew})
            self.assertEqual(result["estimate"]["x5_minus_x6_us"], skew)
            self.assertEqual(result["estimate"]["overlap_us"], 2400000-abs(skew))
            self.assertIn("audio_fallback", result)
        self.assertNotIn("audio_fallback", tool["replay"](self.LOG, self.fail))
        with self.assertRaises(ValueError):
            tool["replay"](broken, lambda: {"audio_x5_minus_x6_us": 2500000})

    def test_original_check(self):
        from subprocess import CompletedProcess
        check = tool["verify_originals"]
        def run(model, stamp=100, mark=1000000):
            return CompletedProcess([], 0, (
                f"ORIGINAL {model} bytes=0\nTRACK 3840x3840 frames=60 secs=2.400000\n"
                f"CADENCE scale=25 ticks=1 count=60 first_us={stamp}\nMARK {mark}\n"))

        with tempfile.TemporaryDirectory() as folder:
            paths = [Path(folder) / n for n in ("one", "two")]
            for p in paths:
                p.touch()
            worker = Path("local-worker")
            with patch("subprocess.run", side_effect=[run("x5"), run("x6")]):
                check(self.LOG, paths, worker)
            for bad in [run("x5"), run("x6", stamp=99), run("x6", mark=999999),
                        CompletedProcess([], 1)]:
                with patch("subprocess.run", side_effect=[run("x5"), bad]), self.assertRaises(ValueError):
                    check(self.LOG, paths, worker)
            with patch("subprocess.run", return_value=run("x5")), self.assertRaisesRegex(ValueError, "size"):
                check(self.LOG.replace("TRACK", "MEASURE bytes=88 MBps=5\nTRACK"), paths, worker)

    def test_recomputes_delayed_take(self):
        replay = tool["replay"]
        r = replay(self.LOG + "ESTIMATE x5_minus_x6_us=1\nFRAMES {}\n")
        self.assertEqual(r["estimate"]["x5_minus_x6_us"], 853169)
        self.assertEqual(r["frames"]["x6"]["start_frame"], 21)
        self.assertEqual(len(r["bookmarks"]), 2)
        self.assertFalse(replay(self.LOG.replace("verified_in_file=true", ""))["bookmarks"])

    def test_bad_inputs(self):
        for before, after in [("idle=true", "idle=false"), ("SAVED", "MISSING"),
                              ("x5 delay_us", "missing"), ("853169", "-1000001"),
                              ("2.400000", "2.300000"),
                              ("5000/6000", "30000/6000"), ("frames=60", "frames=59"),
                              ("CADENCE", "MISSING"), ("x6 TIMING", "x5 TIMING")]:
            with self.subTest(before=before), self.assertRaises(ValueError):
                tool["replay"](self.LOG.replace(before, after, 1))
        with self.assertRaises(ValueError):
            tool["replay"](self.LOG * 2)

    def test_no_replacement(self):
        import tempfile
        with tempfile.TemporaryDirectory() as folder:
            log = Path(folder) / "take.log"
            log.write_text(self.LOG)
            with patch("sys.stderr", io.StringIO()), self.assertRaises(SystemExit):
                tool["replay_main"]([str(log), "--frame-map", str(log)])
            self.assertEqual(log.read_text(), self.LOG)


class Cue(unittest.TestCase):
    LOG = ("x5 TIMING idle=true\nSAVED additions=2\n"
           "CADENCE scale=30000 ticks=1001 count=180 first_us=11\n"
           "x6 TIMING idle=true\nSAVED additions=2\n"
           "CADENCE scale=25 ticks=1 count=150 first_us=12\n")

    def test_second_event_keeps_frame_uncertainty(self):
        plan, _ = tool["cue_plan"](self.LOG, (0, 0))
        check = tool["check_second_cue"]
        same = check(plan, (0, 0), (120, 100))
        self.assertEqual(same["x5_minus_x6_us"], 4000)
        self.assertEqual(same["frame_bound_us"], 73367)
        self.assertFalse(same["exceeds_frame_bound"])
        self.assertTrue(check(plan, (0, 0), (120, 103))["exceeds_frame_bound"])
        for indices in [(5, 1), (10, 3), (180, 30), (40, 150), (30,)]:
            with self.assertRaises(ValueError):
                check(plan, (5, 3), indices)

    def test_all_events_must_be_consistent(self):
        first = (6, 5)
        plan, _ = tool["cue_plan"](self.LOG, first)
        series = tool["check_cues"]
        later = [(66, 55), (126, 105)]
        self.assertEqual(series(plan, first, later)["spread_us"], 4000)
        with self.assertRaisesRegex(ValueError, "later"):
            series(plan, first, later[::-1])
        # Each event passes against the first, but together
        # their difference exceeds the sum of the two frame periods.
        conflict = [(66, 56), (126, 104)]
        for event in conflict:
            self.assertFalse(tool["check_second_cue"](plan, first, event)["exceeds_frame_bound"])
        with self.assertRaisesRegex(ValueError, "spacing"):
            series(plan, first, conflict)

    def test_cues_without_clock_estimates(self):
        for indices in [(0, 0), (60, 20), (1, 28), (179, 149)]:
            plan, est = tool["cue_plan"](self.LOG, indices)
            rows = list(tool["frame_map"](plan, est))
            self.assertIn((*indices, 0), [(i, j, diff) for i, j, _, diff in rows])
            self.assertEqual(est["x5_minus_x6_us"],
                             indices[1] * 40000 - indices[0] * Fraction(100100, 3))
            self.assertTrue(all(0 <= i < 180 and 0 <= j < 150 for i, j, _, _ in rows))

    def test_reject_ambiguous_or_incomplete_cue(self):
        for log in [self.LOG * 2, self.LOG.replace("additions=2", "additions=0"),
                    self.LOG.replace("idle=true", "idle=false"),
                    self.LOG.replace("CADENCE", "MISSING"), self.LOG.replace("ticks=1 ", "ticks=0 ")]:
            with self.assertRaises(ValueError):
                tool["cue_plan"](log, [10, 12])
        for indices in [(-1, 0), (180, 8), (8, 150)]:
            with self.assertRaises(ValueError):
                tool["cue_plan"](self.LOG, indices)


class IntervalPhotos(unittest.TestCase):
    def test_matching_profile_required(self):
        def ready(ms, timer=0):
            return (f"READY x5 interval interval_ms={ms} timer={timer} files=1", 1, 0)

        fn = tool["photo_spacing"]
        for ms in (5000, 10000):
            self.assertEqual(fn([ready(ms), ready(ms)]), ms)
        for rows in ([ready(5000)], [ready(5000), ready(10000)],
                     [ready(3000), ready(3000)], [ready(5000), ready(5000, 5)]):
            with self.assertRaises(RuntimeError):
                fn(rows)

    @staticmethod
    def shots(*times):
        return "MEDIA rtt_us=7012/8099\n" + "".join(
            f"SHOT first_us={t+1} relative_us={t} post_us={t} dims=1x1\n" for t in times)

    def test_skip_missing_picture(self):
        a = self.shots(500000, 5500000, 10500000, 25500000)
        b = self.shots(400000, 10400000, 25400000)
        result = tool["interval_pairs"]([a, b])
        self.assertEqual(result["pairs"], [
            dict(x5_index=i, x6_index=j, x5_minus_x6_us=100000)
            for i, j in [(0, 0), (2, 1), (3, 2)]])

    def test_no_reuse_ties_or_bad_clocks(self):
        fn = tool["interval_pairs"]
        self.assertEqual(fn([self.shots(0, 1000000), self.shots(500000)])["pairs"], [])
        self.assertEqual(fn([self.shots(0), self.shots(2500000)])["pairs"], [])
        self.assertEqual(len(fn([self.shots(0, 500000), self.shots(100000)])["pairs"]), 1)
        for bad in ("", self.shots(1, 1), self.shots(1).replace("7012", "30001"),
                    self.shots(1).replace("post_us=1", "post_us=30000")):
            self.assertIsNone(fn([self.shots(1), bad]))


    def test_stop_before_changed_series_white_balance(self):
        class Worker:
            def __init__(self):
                self.stdout = io.StringIO("ARMED manual=200/10000 wb=5000\n" + clip(1200) + "SAVED\n")
                self.stdin = io.StringIO()
                self.sent = []

            def wait(self, timeout=None):
                return 0

        def ready(item):
            model, worker = item
            wb = 5200 if "go" in worker.sent else 5000
            return (f"READY {model} photo timer=0 res=11 manual=200/10000 wb={wb}", 1, 0)

        workers = [Worker(), Worker()]
        argv = ["dual-camera.py", "series", "--match-wb", "--x5", "a", "--x6", "b"]
        with patch.dict(tool["main"].__globals__, prepare=ready,
                        send=lambda w, msg: w.sent.append(msg)), \
             patch("sys.argv", argv), patch("time.sleep"), \
             patch("subprocess.Popen", side_effect=workers), patch("builtins.print"):
            with self.assertRaisesRegex(SystemExit, "Exposure changed"):
                tool["main"]()
        for w in workers:
            self.assertEqual(w.sent[1:], ["go"])

    def test_series(self):
        class Worker:
            def __init__(self, reply):
                self.stdout = io.StringIO(reply)
                self.stdin = io.StringIO()
                self.sent = []

            def wait(self, timeout=None):
                return 0

        shot = "ARMED\n" + clip(1000) + "SAVED\n"
        argv = ["dual-camera.py", "series", "--x5", "a", "--x6", "b"]
        for reply, count in [(shot*3, 3), (shot, 1), (shot.replace("7000", "90000"), 1),
                             (shot + "ARMED seconds=30\n", 1)]:
            workers = [Worker(shot*3), Worker(reply)]
            with patch.dict(tool["main"].__globals__,
                            send=lambda w, msg: w.sent.append(msg),
                            prepare=lambda _: ("READY photo timer=0 res=11", 1, 0)), \
                 patch("sys.argv", argv), patch("time.sleep"), \
                 patch("subprocess.Popen", side_effect=workers), patch("builtins.print"):
                if count == 3:
                    tool["main"]()
                else:
                    with self.assertRaises(SystemExit):
                        tool["main"]()
            for w in workers:
                self.assertEqual(w.sent.count("go"), count)
                deadlines = [int(m.split()[1]) for m in w.sent if m.startswith("photo ")]
                for a, b in zip(deadlines, deadlines[1:]):
                    self.assertEqual(b-a, 20_000_000)


class Timing(unittest.TestCase):
    def test_bookmark_trim_and_sort(self):
        outputs = [clip(t) + "CADENCE scale=25 ticks=1 count=125 first_us=2345\n"
                   for t in (1000000, 1500000)]
        est = alignment(outputs, 0)
        plan = tool["frame_plan"](outputs, est)
        marks = tool["bookmark_pairs"](plan, est, [[100, 2010000], [1000000, 4500000]])
        self.assertEqual(len(marks), 2)
        self.assertEqual([m["source"] for m in marks], ["x6", "x5"])
        self.assertEqual([m["shared_us"] for m in marks], [1000000, 1510000])
        rows = list(tool["frame_map"](plan, est))
        for m in marks:
            self.assertEqual(rows[m["row"]][:2], (m["x5_frame"], m["x6_frame"]))
            self.assertLessEqual(abs(m["rounding_us"]), 20000)

    def test_bookmark_missing_or_unavailable(self):
        fn = tool["bookmark_pairs"]
        self.assertEqual(fn(None, None, [[5], [7]]), [])
        self.assertEqual(fn({"x5": {}}, {}, [[], []]), [])

    def test_earlier_x6(self):
        result = alignment([clip(1700000, 2000), clip(1200000)], 0)
        self.assertEqual(result, dict(x5_minus_x6_us=501000, x5_trim_us=0,
                                      x6_trim_us=501000, overlap_us=4499000))

    def test_signed_delay_and_shorter_video_track(self):
        result = alignment([clip(1500000) + "TRACK 1920x1920 frames=123 secs=4.1",
                            clip(1500000)], -100000)
        self.assertEqual(result["x5_trim_us"], 100000)
        self.assertEqual(result["overlap_us"], 4000000)
        self.assertEqual(alignment([clip(1000), clip(1000)], 300)["x6_trim_us"], 300)

    def test_reject_unreliable_or_missing_clock_and_disjoint_clips(self):
        for bad in ("", clip(-1), clip(100, 20001), clip(100).replace("7000", "30000"),
                    clip(6000000), clip(100, duration=0)):
            self.assertIsNone(alignment([clip(100), bad], 0))

    def test_measured_mixed_pair(self):
        x5 = ("MEDIA rtt_us=10019/10090\nMETA ms=5372 fps=30\n"
              "FIRST relative_us=1676971 post_us=1680174\n"
              "TRACK 3840x3840 frames=161 secs=5.372033\n"
              "TRACK 3840x3840 frames=161 secs=5.372033\n"
              "CADENCE scale=30000 ticks=1001 count=161 first_us=16945268709\n")
        x6 = ("MEDIA rtt_us=7867/7733\nMETA ms=5600 fps=25\n"
              "FIRST relative_us=1640792 post_us=1642050\n"
              "TRACK 6016x6016 frames=140 secs=5.600000\n"
              "CADENCE scale=2500 ticks=100 count=140 first_us=65464356766\n")
        pair = [x5, x6]
        estimate = alignment(pair, 0)
        self.assertEqual(estimate["x5_minus_x6_us"], 37151)
        plan = tool["frame_plan"](pair, estimate)
        self.assertEqual(plan["x5"]["rate_den"], 1001)
        self.assertEqual(plan["x5"]["start_frame"], 0)
        self.assertEqual(plan["x6"]["start_frame"], 1)
        self.assertEqual(plan["residual_x5_minus_x6_us"], -2849)
        rows = list(tool["frame_map"](plan, estimate))
        self.assertEqual(rows[0], (0, 1, 2849, -2849))
        self.assertEqual(rows[3][:2], (4, 4))
        self.assertTrue(all(abs(offset) <= 16684 for _, _, _, offset in rows))
        self.assertTrue(all(a[0]<b[0] and a[1]+1==b[1] for a,b in zip(rows,rows[1:])))
        self.assertLess(rows[-1][0], 161)
        self.assertLess(rows[-1][1], 140)
        self.assertLess(rows[-1][2], estimate["overlap_us"])
        reverse = tool["frame_plan"](pair, alignment(pair, -70000))
        self.assertEqual(reverse["x5"]["start_frame"], 1)
        self.assertEqual(reverse["residual_x5_minus_x6_us"], 518)
        for bad in ("", x6+x6, x6.replace("2500", "0"), x6.replace("140 first", "1 first")):
            self.assertIsNone(tool["frame_plan"]([x5, bad], estimate))
        self.assertIsNone(tool["frame_plan"](pair, None))
        self.assertIsNone(tool["frame_plan"](pair, alignment(pair, 5600000)))

    def test_photo_field_24_has_its_own_window(self):
        start = tool["relative_start"]
        self.assertEqual(start(clip(774194, 416), 20_000_000), 774402)
        self.assertEqual(start(clip(462583, 631), 20_000_000), 462898)
        self.assertEqual(start(clip(8123456), 20_000_000), 8123456)
        self.assertIsNone(start(clip(8123456), 7_000_000))
        self.assertIsNone(start(clip(1000000, -20001), 20_000_000))

    def test_equal_nonzero_photo_timers_cancel_before_arming(self):
        commands = []
        def prepare(item):
            model, _ = item
            timer = 5
            return (f"READY {model} photo timer={timer} res=11", 1000, 0)

        with patch.dict(tool["main"].__globals__, prepare=prepare,
                        send=lambda _, cmd: commands.append(cmd)), \
             patch("sys.argv", ["dual-camera.py", "photo", "--x5", "a", "--x6", "b"]), \
             patch("subprocess.Popen"):
            with self.assertRaisesRegex(SystemExit, "timers off"):
                tool["main"]()
        self.assertEqual(commands, [])

    def test_solo_never_captures(self):
        for action in ("record", "series", "photo", "timelapse", "interval"):
            with patch("sys.argv", ["dual-camera.py", action, "--solo", "--x6", "a"]), \
                    patch("subprocess.Popen") as start, patch("sys.stderr", io.StringIO()):
                with self.assertRaises(SystemExit):
                    tool["main"]()
                start.assert_not_called()

    def test_solo_only_explicit(self):
        for args in [[], ["--x6", "a"], ["--solo"], ["--solo", "--x6", "a", "--x5", "b"],
                     ["--solo", "--x5", "a", "--match-manual"]]:
            with patch("sys.argv", ["dual-camera.py", "check", *args]), \
                    patch("subprocess.Popen") as start, patch("sys.stderr", io.StringIO()):
                with self.assertRaises(SystemExit):
                    tool["main"]()
                start.assert_not_called()

    def test_solo_preview(self):
        sent = []
        with patch("sys.argv", ["dual-camera.py", "preview", "--solo", "--x6", "a"]), \
                patch("subprocess.Popen") as start, patch("builtins.print"), \
                patch.dict(tool["main"].__globals__, send=lambda proc, line: sent.append(line)):
            worker = start.return_value
            worker.stdout = io.StringIO("READY x6 res=418\n" + "100\n" * 20 + "ARMED\nPREVIEW\n")
            worker.returncode = worker.wait.return_value = 0
            tool["main"]()
            self.assertEqual(start.call_count, 1)
            self.assertEqual(sent[:20], ["ping"] * 20)
            self.assertEqual(sent[20].split()[0], "preview")
            self.assertEqual(sent[21:], ["go"])

    def test_check_only_pings(self):
        sent = []
        with patch("sys.argv", ["dual-camera.py", "check", "--x5", "a", "--x6", "b"]), \
                patch("subprocess.Popen") as start, patch("builtins.print"), \
                patch.dict(tool["main"].__globals__, send=lambda proc, line: sent.append(line)):
            from unittest.mock import MagicMock
            workers = [MagicMock(), MagicMock()]
            for model, worker in zip(("x5", "x6"), workers):
                worker.stdout = io.StringIO(f"READY {model} res=1\n" + "100\n" * 20)
                worker.returncode = worker.wait.return_value = 0
            start.side_effect = workers
            tool["main"]()
            self.assertEqual(sent, ["ping"] * 40)

    def test_stalled_worker_before_go(self):
        import shlex
        import sys
        import tempfile
        worker = """
import sys, time
model, phase, path = sys.argv[1:]
if phase == "preflight":
    print("REA", flush=True, end="")
    time.sleep(10)
print("READY", model, "res=1", flush=True)
for line in sys.stdin:
    with open(path, "a") as log:
        log.write(line)
    if line.strip() == "ping":
        print("100", flush=True)
    elif phase == "arming":
        time.sleep(10)
    else:
        print("ARMED", flush=True)
"""
        with tempfile.TemporaryDirectory() as folder:
            for phase in ("preflight", "arming"):
                def command(model, stage):
                    return shlex.join([sys.executable, "-c", worker, model, stage,
                                       str(Path(folder) / model)])
                argv = ["dual-camera.py", "record", "--x5", command("x5", "ok"),
                        "--x6", command("x6", phase), "--x5-delay-us", "-1000000"]
                with patch("sys.argv", argv), patch("builtins.print"), \
                        patch.dict(tool["main"].__globals__, PREFLIGHT_SECONDS=1, CLOSE_SECONDS=0.15):
                    with self.assertRaisesRegex(SystemExit, "x6 " + phase + " timed out"):
                        tool["main"]()
                for log in Path(folder).iterdir():
                    self.assertNotIn("go", log.read_text().splitlines())

    def test_never_terminate_after_go(self):
        from unittest.mock import MagicMock
        worker = MagicMock()
        tool["close_workers"]({"x5": worker}, True)
        worker.wait.assert_called_once_with()
        worker.terminate.assert_not_called()
        worker.kill.assert_not_called()

    def test_bad_duration_before_usb(self):
        for action, value in [("preview", "12"), ("photo", "12"), ("record", "6"),
                              ("record", "61"), ("record", "7.5")]:
            with patch("sys.argv", ["dual-camera.py", action, "--seconds", value,
                                    "--x5", "a", "--x6", "b"]), patch("subprocess.Popen") as start, \
                 patch("sys.stderr", io.StringIO()), self.assertRaises(SystemExit):
                tool["main"]()
            start.assert_not_called()

    def test_no_commit_if_other_worker_fails(self):
        self.record_pair("ARMED", "", None, False)

    def test_both_hosts_must_echo_duration(self):
        for other in ("ARMED", "ARMED seconds=11", "ARMED seconds=12"):
            self.record_pair("ARMED seconds=12", other, 12, other == "ARMED seconds=12")
        self.record_pair("ARMED", "ARMED", None, True)

    def test_highlight_requires_two_matching_replies(self):
        reply = "ARMED seconds=12 highlight=5"
        self.record_pair(reply, reply, 12, True, 5)
        self.record_pair(reply, "ARMED seconds=12", 12, False, 5)
        self.record_pair(reply, "ARMED seconds=12 highlight=4", 12, False, 5)
        for value in ("3", "5"):
            with patch("sys.argv", ["dual-camera.py", "record", "--highlight-at", value,
                                    "--x5", "a", "--x6", "b"]), patch("subprocess.Popen") as start, \
                 patch("sys.stderr", io.StringIO()), self.assertRaises(SystemExit):
                tool["main"]()
            start.assert_not_called()

    def test_manual_pair_requires_fresh_confirmation(self):
        ack = "ARMED seconds=9 manual=400/5000"
        self.record_pair(ack, ack, 9, True, manual=True)
        for other in ("ARMED seconds=9", "ARMED seconds=9 manual=400/20000"):
            self.record_pair(ack, other, 9, False, manual=True)

    def test_lapse_count_and_gap_checks(self):
        def report(frames, stamps):
            text = f"TRACK 3840x3840 frames={frames} secs=0.4\n" * 2
            return tool["lapse_summary"](text + f"LAPSE exposure_us={stamps}", 2000)
        self.assertTrue(report(3, [0, 2000000, 4001000])["regular"])
        self.assertFalse(report(3, [0, 2000000, 6001000])["regular"])
        self.assertFalse(report(2, [0, 1600000, 3200000])["regular"])
        self.assertFalse(report(12, [])["regular"])

    def test_timelapse_requires_both_intervals(self):
        ack = "ARMED seconds=30 interval_ms=2000"
        self.record_pair(ack, ack, None, True, lapse=True)
        long = "ARMED seconds=60 interval_ms=5000"
        self.record_pair(long, long, 60, True, lapse=True)
        self.record_pair(long, ack, 60, False, lapse=True)
        for other in ("ARMED", "ARMED seconds=30", "ARMED seconds=30 interval_ms=500"):
            self.record_pair(ack, other, None, False, lapse=True)

    def test_timelapse_rejects_other_profiles_before_arming(self):
        sent = []
        with patch.dict(tool["main"].__globals__,
                        prepare=lambda _: ("READY x5 timelapse interval_ms=500 res=167 files=1", 1, 0),
                        send=lambda _, line: sent.append(line)), \
                patch("sys.argv", ["dual-camera.py", "timelapse", "--x5", "a", "--x6", "b"]), \
                patch("subprocess.Popen"):
            with self.assertRaisesRegex(SystemExit, "2 s spacing"):
                tool["main"]()
        self.assertEqual(sent, [])

    def test_require_light(self):
        class Worker:
            def __init__(self, result):
                self.stdout = io.StringIO(result)
                self.stdin = io.StringIO()
                self.sent = []

            def wait(self, timeout=None):
                return 0

        for status, changed, err in [
            ("dark", False, "cancelled after preview"),
            ("flat", False, "cancelled after preview"),
            ("unknown", False, "brightness unverified"),
            ("variation", True, "Profile changed"),
            ("variation", False, None),
        ]:
            with self.subTest(status=status, changed=changed):
                workers = [Worker(f"ARMED light\nLIGHT frames=150 status={v}\n")
                           for v in ("variation", status)]
                shots = [Worker("ARMED seconds=12\n" + clip(1000)) for _ in range(2)]
                def prepare(item):
                    res = 418 if changed and item[1] in shots else 167
                    return f"READY {item[0]} res={res} files=20", 1, 0

                argv = ["dual-camera.py", "record", "--require-light", "--seconds", "12",
                        "--x5", "a", "--x6", "b"]
                with patch.dict(tool["main"].__globals__, prepare=prepare,
                                send=lambda w, msg: w.sent.append(msg)), \
                     patch("sys.argv", argv), patch("builtins.print"), \
                     patch("subprocess.Popen", side_effect=workers + shots) as start:
                    if err:
                        with self.assertRaisesRegex(SystemExit, err):
                            tool["main"]()
                    else:
                        tool["main"]()
                    self.assertEqual(start.call_count, 2 if status != "variation" else 4)
                    for i, w in enumerate(workers):
                        self.assertIn("--light", start.call_args_list[i].args[0])
                        self.assertTrue(w.sent[0].startswith("preview "))
                        self.assertEqual(w.sent[1:], ["go"])
                    for w in shots:
                        if err:
                            self.assertEqual(w.sent, [])
                        else:
                            self.assertTrue(w.sent[0].startswith("record "))
                            self.assertEqual(w.sent[1:], ["go"])

    def record_pair(self, first, second, seconds, success, highlight=None, manual=False, lapse=False):
        class Worker:
            def __init__(self, response):
                self.stdout = io.StringIO(response)
                self.stdin = io.StringIO()
                self.sent = []

            def wait(self, timeout=None):
                return 0

        workers = [Worker(reply + "\n" + clip(1000) if reply else "") for reply in (first, second)]
        argv = ["dual-camera.py", "record", "--x5", "a", "--x6", "b"]
        ready = "READY"
        if manual:
            argv.append("--match-manual")
            ready += " manual=400/5000"
        expected = []
        if lapse:
            for w, ack in zip(workers, (first, second)):
                w.stdout = io.StringIO(ack + "\n" + clip(1000)
                                      + "TRACK 3840x3840 frames=2 secs=0.07\n" * 2
                                      + "LAPSE exposure_us=[0, 2000000]\n")
            argv[1] = "timelapse"
            spacing = 5000 if seconds == 60 else 2000
            ready += f" timelapse interval_ms={spacing} res=167 files=20"
            if seconds is None:
                expected.append("30")
        if seconds:
            argv += ["--seconds", str(seconds)]
            expected.append(str(seconds))
        if highlight:
            argv += ["--highlight-at", str(highlight)]
            expected.append(f"highlight={highlight}")
        def send(worker, msg):
            worker.sent.append(msg)

        with patch.dict(tool["main"].__globals__, send=send, prepare=lambda _: (ready, 1, 0)), \
             patch("sys.argv", argv), \
             patch("subprocess.Popen", side_effect=workers), patch("builtins.print"):
            if success:
                tool["main"]()
            else:
                with self.assertRaisesRegex(SystemExit, "could not arm"):
                    tool["main"]()
        for w in workers:
            self.assertEqual(w.sent[0].split()[2:], expected)
            self.assertEqual(w.sent[1:], ["go"] if success else [])


class FrameMap(unittest.TestCase):
    def test_equal_rates_and_shorter_overlap(self):
        import tempfile
        track = dict(rate_num=30000, rate_den=1001, frame_count=100, start_frame=0)
        estimate = dict(x5_trim_us=754326, x6_trim_us=0, overlap_us=100000)
        plan = dict(x5=dict(track, start_frame=23), x6=track)
        rows = list(tool["frame_map"](plan, estimate))
        self.assertEqual(rows, [(23,0,13107,13107), (24,1,46474,13107), (25,2,79841,13107)])
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "frames.csv"
            self.assertEqual(tool["write_frame_map"](path, plan, estimate), 3)
            with self.assertRaises(FileExistsError):
                tool["write_frame_map"](path, plan, estimate)
            with patch("sys.argv", ["dual-camera.py", "record", "--frame-map", str(path),
                                    "--x5", "a", "--x6", "b"]), patch("subprocess.Popen") as start, \
                 patch("sys.stderr", io.StringIO()), self.assertRaises(SystemExit):
                tool["main"]()
            start.assert_not_called()

    def test_skip_ambiguous_opening_on_take_17(self):
        plan = dict(x5=dict(rate_num=30000, rate_den=1001, frame_count=191, start_frame=0),
                    x6=dict(rate_num=25, rate_den=1, frame_count=166, start_frame=1))
        estimate = dict(x5_trim_us=0, x6_trim_us=57729, overlap_us=6373000)
        rows = list(tool["frame_map"](plan, estimate))
        self.assertEqual(rows[0], (1, 2, 22271, 11096))

    def test_x5_slower_negative_offset_and_no_extrapolation(self):
        x5 = dict(rate_num=25, rate_den=1, frame_count=10, start_frame=1)
        x6 = dict(rate_num=30, rate_den=1, frame_count=2, start_frame=0)
        estimate = dict(x5_trim_us=41000, x6_trim_us=0, overlap_us=600000)
        rows = list(tool["frame_map"](dict(x5=x5, x6=x6), estimate))
        self.assertEqual(rows, [(1,0,-1000,-1000), (2,1,39000,5667)])


class ManualPair(unittest.TestCase):
    def test_fixed_balance_and_rounded_shutter(self):
        check = tool["matched_manual"]
        good = "manual=640/16667 wb=5000"
        def pair(a, b):
            return [("READY x5 " + a, 0, 0), ("READY x6 " + b, 0, 0)]
        self.assertEqual(check(pair(good, good), True), good)
        for bad in ["manual=640/16667", "manual=640/16667 wb=0", "manual=640/16667 wb=5100",
                    "manual=640/16668 wb=5000", good + " wb=5000", "manual=650/16667 wb=5000"]:
            with self.assertRaises(RuntimeError):
                check(pair(bad, bad), True)
        with self.assertRaises(RuntimeError):
            check(pair(good, "manual=640/16667 wb=5600"), True)

    def test_whole_clip_shutter(self):
        def clip(high=20000000, frames=200):
            return ("SHUTTER first_second_ns=20000000\n"
                    "CADENCE scale=2500 ticks=100 count=200 first_us=1000\n"
                    f"PRIMARY frames={frames} leading=7 trailing=1 min_ns=20000000 "
                    f"max_ns={high} last_error_us=-1 max_error_us=13\n")

        def result(b):
            return tool["check_shutters"]("manual=200/20000 fps=25", [clip(), b])
        self.assertEqual(result(clip())["full_clip"], "consistent")
        self.assertEqual(result(clip(33333000))["status"], "mismatch")
        self.assertEqual(result(clip(33333000))["full_clip"], "mismatch")
        for partial in (clip(frames=190), clip() + clip(), clip().replace("max_error_us=13",
                                                                         "max_error_us=20000")):
            self.assertEqual(result(partial)["full_clip"], "unverified")

    def test_saved_shutter_checks(self):
        def status(a, b):
            return tool["check_shutters"]("manual=200/40000 fps=25 wb=5000", [a, b])["status"]
        x = "SHUTTER first_second_ns=39960001"
        y = "SHUTTER first_second_ns=33333000"
        self.assertEqual(status(x, y), "mismatch")
        self.assertEqual(status(x, x), "consistent")
        self.assertEqual(status(x, ""), "unverified")
        self.assertEqual(status(x, x + "\n" + x), "unverified")
        self.assertEqual(status("", y), "mismatch")
        self.assertEqual(status("SHUTTER first_second_ns=39650000",
                                "SHUTTER first_second_ns=40350000"), "mismatch")

    def test_25fps_needs_both_hosts(self):
        match = tool["matched_manual"]
        a = "manual=640/40000 fps=25 wb=5000"
        pair = lambda x, y: [("READY x5 " + x, 0, 0), ("READY x6 " + y, 0, 0)]
        self.assertEqual(match(pair(a, a), True), a)
        b = "manual=640/20000"
        for x, y in [(b, b + " fps=25"), (a, a + " fps=25"), (b, b + " fps=50"),
                     ("manual=640/40000", "manual=640/40000")]:
            with self.assertRaises(RuntimeError):
                match(pair(x, y))

    def test_require_equal_verified_manual_values(self):
        check = tool["matched_manual"]
        a = ("READY x5 manual=400/5000", 0, 0)
        b = ("READY x6 manual=400/5000", 0, 0)
        self.assertEqual(check([a, b]), "manual=400/5000")
        for value in ["", "400/500", "400/50000", "400/10000", "800/5000",
                      "400/5000 manual=400/5000"]:
            with self.assertRaises(RuntimeError):
                check([a, ("READY x6 manual=" + value, 0, 0)])


if __name__ == "__main__":
    unittest.main()
