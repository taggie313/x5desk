import unittest

import numpy as np

from nadir_motion import speeds


class AngularSpeed(unittest.TestCase):
    def test_small_rotation_wrap_and_stop(self):
        poses = []
        for i, angle in enumerate([359, 0, 0.001, 0.001, 180.001]):
            c, s = np.cos(np.deg2rad(angle)), np.sin(np.deg2rad(angle))
            poses.append((i, [c,-s,0,0,s,c,0,0,0,0,1,0]))
        np.testing.assert_allclose(speeds(poses, 50), [50, .05, 0, 9000], atol=1e-6)
