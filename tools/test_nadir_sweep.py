import unittest

from nadir_sweep import paired, STRENGTHS, ZONES


def fixture():
    return [dict(clip="0", frame=i, zone=z, fit_pct=p, detail=(i + 1) * (2 if p == 100 else 1),
                 step=2 if p == -1 else 1)
            for i in range(12) for z in ZONES for p in STRENGTHS]


class TestSweep(unittest.TestCase):
    def test_pair_by_sample(self):
        rows = fixture()
        rows[1::2] = reversed(rows[1::2])
        result = list(paired(rows))
        self.assertEqual(len(result), 5)
        self.assertEqual(result[0], ("0", 0, [0, 0, 0, -50]))
        self.assertEqual(result[-1], ("0", 100, [100, 100, 100, -50]))

    def test_invalid(self):
        rows = fixture()
        for invalid in ([], rows[1:], rows + rows[:1],
                        [dict(rows[0], detail="nan")] + rows[1:],
                        [dict(rows[0], step=0)] + rows[1:]):
            with self.assertRaises(ValueError):
                list(paired(invalid))
