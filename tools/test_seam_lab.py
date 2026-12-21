import tempfile
import unittest
from pathlib import Path

import numpy as np

import seam_lab as lab


class Lab(unittest.TestCase):
    def test_reject_duplicate_or_existing(self):
        with tempfile.TemporaryDirectory() as d:
            out = Path(d)
            with self.assertRaises(ValueError):
                lab.run(None, [out, out], out/'result', 2)
            with self.assertRaises(FileExistsError):
                lab.run(None, [out], out, 2)

    def test_normalization_and_holes(self):
        eyes = [np.full((2001, 1), x) for x in (40, 100)]
        lenses = np.ones((2, 2001, 1, 3))
        share = np.full((401, 1), .5)
        lenses[0, ..., 2] = .5
        np.testing.assert_array_equal(lab.crop(eyes, lenses, share), 80)
        lenses[:, 1800, :, 2] = 0
        with self.assertRaises(ValueError):
            lab.crop(eyes, lenses, share)
