import unittest
import numpy as np
from seam_movie import detail_gain, smooth, geometry, field_tenths


class Movie(unittest.TestCase):
    def test_slew_and_wrap(self):
        a = np.zeros(3600)
        a[:10] = 12
        field = smooth(None,a,50)
        self.assertGreater(field[-1],0)
        self.assertLessEqual(field.max(),6)
        for fps in (30,50):
            step = smooth(field,-np.ones_like(field)*15,fps)-field
            self.assertLessEqual(abs(step).max(),20/fps+1e-6)

    def test_angular_units(self):
        image = np.random.default_rng(719).normal(120,30,(3600,151)).astype('f')
        valid = np.ones_like(image,bool)
        values,_ = field_tenths(image,np.roll(image,4,axis=1),valid)
        np.testing.assert_allclose(smooth(None,values,50),4,atol=1e-5)
        np.testing.assert_allclose(smooth(None,values*2,50),6,atol=1e-5)

    def test_gate_release(self):
        a = np.zeros((90,90),'f')
        g = detail_gain(a,None,None,30)
        self.assertEqual(g.max(),0)
        g = detail_gain(a,a,g,30)
        self.assertTrue(0<g.min()<.45)
        self.assertEqual(detail_gain(a+30,a,g,30).max(),0)

    def test_bottom_only(self):
        grid = np.ones((2,1800,901,3),'f')
        base,detail,bottom = geometry(grid)
        np.testing.assert_array_equal(base[bottom==0],detail[bottom==0])
        self.assertGreater(detail[900,445],base[900,445])
        self.assertEqual(detail[900,450],.5)
        grid[:,900,450,2] = 0
        with self.assertRaises(ValueError):
            geometry(grid)

    def test_guard_ramp(self):
        from seam_movie import center_guard
        guard = center_guard(81)
        np.testing.assert_array_equal(guard,guard[::-1])
        np.testing.assert_array_equal(guard[39:42],0)
        self.assertTrue(np.all(np.diff(guard[40:])>=0))
        np.testing.assert_array_equal(guard[47:],1)
