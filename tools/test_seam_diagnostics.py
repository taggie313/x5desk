import unittest
import numpy as np
from seam_diagnostics import offsets, hotspots
from seam_residual import displacement, warp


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

    def test_held_displacement(self):
        rng = np.random.default_rng(51)
        valid = np.ones((3600,151),bool)
        a = rng.uniform(0,255,valid.shape).astype('f')
        shift,n = displacement(a,np.roll(a,4,axis=1),valid)
        self.assertEqual(n,360)
        # A second field with the same disparity must align without a refit.
        b = rng.uniform(0,255,valid.shape).astype('f')
        other = np.roll(b,4,axis=1)
        trial = warp(other,valid,shift)
        np.testing.assert_allclose(trial[:,45:106],b[:,45:106])
        np.testing.assert_array_equal(trial[:,:30],other[:,:30])
        np.testing.assert_array_equal(warp(other,~valid,shift),other)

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
