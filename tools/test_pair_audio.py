"""Optional real-file tests. Set PAIR_AUDIO_SAMPLES to one take directory
or a collection of subdirectories, each with one INSV and matching LRV.
"""
import os
from pathlib import Path
import runpy
import unittest


@unittest.skipUnless(os.environ.get("PAIR_AUDIO_SAMPLES"), "needs real INSV/LRV pairs")
class Recordings(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tool = runpy.run_path(str(Path(__file__).with_name("check-pair-audio.py")))
        cls.compare = staticmethod(tool["compare"])
        root = Path(os.environ["PAIR_AUDIO_SAMPLES"])
        cls.clips = []
        for folder in [root, *sorted(p for p in root.iterdir() if p.is_dir())]:
            files = list(folder.iterdir())
            mains = [p for p in files if p.suffix.lower() == ".insv"]
            proxies = [p for p in files if p.suffix.lower() == ".lrv"]
            if mains or proxies:
                if len(mains) != 1 or len(proxies) != 1:
                    raise ValueError("Expect one original and one proxy per directory")
                cls.clips.append(tuple(tool["read"](p) for p in [mains[0], proxies[0]]))
        if not cls.clips:
            raise ValueError("No recordings found")

    def test_shared_soundtrack(self):
        for a, b in self.clips:
            for x, y, expected in [(a, b, 0), (a[1254:], b, 78375), (a, b[6001:], -375062)]:
                result = self.compare(x, y)
                self.assertIsNotNone(result)
                self.assertAlmostEqual(result["audio_x5_minus_x6_us"], expected, delta=63)
                self.assertGreaterEqual(result["agreeing_seconds"], 3)

    def test_reject_short_quiet_and_out_of_range(self):
        for a, b in self.clips:
            self.assertIsNone(self.compare(a[:32000], b))
            self.assertIsNone(self.compare(a * 0, b))
            self.assertIsNone(self.compare(a[33000:], b))

    def test_different_takes(self):
        if len(self.clips) < 2:
            self.skipTest("needs two distinct takes")
        for i, (a, _) in enumerate(self.clips):
            for j, (_, b) in enumerate(self.clips):
                if i != j:
                    self.assertIsNone(self.compare(a, b))


if __name__ == "__main__":
    unittest.main()
