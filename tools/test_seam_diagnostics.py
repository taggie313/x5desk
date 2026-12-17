import unittest
import numpy as np
from seam_diagnostics import offsets, hotspots


class DiagnosticTests(unittest.TestCase):
    def test_match_and_wrap(self):
        a = np.random.default_rng(17).uniform(0, 255, (3600, 151)).astype(np.float32)
        b = np.roll(a, -4, axis=1)
        for i in [*range(3550, 3600), *range(50)]:
            b[i] = np.roll(a[i], 12)
        data = offsets(a, b, np.ones_like(a, bool))
        report = hotspots(data)
        self.assertEqual(report['baseline'], -.4)
        self.assertEqual(len(report['sectors']), 1)
        start, end, peak = report['sectors'][0]
        self.assertGreater(start, end)
        self.assertEqual(peak, 1.6)

    def test_low_confidence(self):
        a = np.zeros((3600, 151), np.float32)
        self.assertIsNone(hotspots(offsets(a, a, a == 0))['baseline'])
        a[:] = np.arange(151) % 6 * 20
        self.assertEqual(hotspots(offsets(a, a, a >= 0))['matches'], 0)
        self.assertEqual(hotspots(offsets(a, a, a < 0))['matches'], 0)

    def test_no_localized_error(self):
        d = np.ones(360)
        d[5:7] = 2
        d[7] = -1
        self.assertEqual(hotspots(d)['sectors'], [])
        d[29:] = np.nan
        self.assertIsNone(hotspots(d)['baseline'])


if __name__ == '__main__':
    unittest.main()
