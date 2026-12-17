"""Geometry and timing checks without opening the cameras."""
from pathlib import Path
import runpy
import unittest

import cv2
import numpy as np

render = runpy.run_path(str(Path(__file__).with_name('render-multicam.py')))


class Edit(unittest.TestCase):
    def test_wrap_and_hold(self):
        keys = [{'t': 1, 'pose': [170, -10, 0, 80]}, {'t': 3, 'pose': [-170, 10, 0, 100]}]
        self.assertEqual(render['pose'](keys, 2, True), (180, 0, 0, 90))
        self.assertEqual(render['pose'](keys, 2, False), (0, 0, 0, 90))
        for i,t in enumerate([0,4]):
            self.assertEqual(render['pose'](keys, t, True), tuple(keys[i]['pose']))

    def test_panorama_direction(self):
        for yaw, pitch, x, y in [(0,0,512,256),(90,45,768,128),(-90,-45,256,384)]:
            maps = render['lookup'](1024,512,(yaw,pitch,0,90),True)
            u,v = cv2.convertMaps(*maps,cv2.CV_32FC1)
            self.assertAlmostEqual(u[270,480], x, delta=1)
            self.assertAlmostEqual(v[270,480], y, delta=1)
            self.assertTrue(np.isfinite(u).all() and np.isfinite(v).all())


if __name__ == '__main__':
    unittest.main()
