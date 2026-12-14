"""Offline tests for saved READ_PARAMS comparisons."""
from pathlib import Path
import runpy
import unittest

compare = runpy.run_path(str(Path(__file__).with_name("compare-params.py")))["compare"]


def wrap(payload, keys=b"\x08\x06\x08\x2e"):
    return keys + bytes([18, len(payload)]) + payload


class Compare(unittest.TestCase):
    def test_optional_and_echo(self):
        a = wrap(b"")
        b = wrap(b"\xf0\x02\x00", b"\x0a\x02\x2e\x06")
        r = compare(a, b, a)
        self.assertEqual(r["returned"], [46])
        self.assertEqual(r["echo_only"], [6])

    def test_order_and_drift(self):
        x = wrap(b"\x30\x01\x30\x02\xf0\x02\x00")
        y = wrap(b"\xf0\x02\x00\x30\x01\x30\x02")
        z = wrap(b"\xf0\x02\x01\x30\x02\x30\x01")
        self.assertEqual(compare(x, y, z)["drifted"], [6, 46])
        self.assertEqual(compare(x, z, z)["persisted"], [6, 46])
        self.assertEqual(compare(x, y, x)["unchanged"], 2)

    def test_unknown_values(self):
        def packet(v):
            return wrap(b"\x35" + v * 4 + b"\x39" + v * 8 + b"\x42\x01" + v)
        r = compare(*(packet(bytes([x])) for x in range(3)))
        self.assertEqual(r["unstable"], [6, 7, 8])

    def test_incomplete_or_ambiguous(self):
        a = wrap(b"")
        for invalid in [wrap(b"", b"\x08\x07"), b"", a + a, wrap(b"\x80"),
                        wrap(b"\x30" + b"\x80" * 10), wrap(b"\x32\x04a"),
                        wrap(b"\x00\x01"), wrap(b"\x33")]:
            with self.assertRaises(ValueError):
                compare(a, invalid, a)


if __name__ == "__main__":
    unittest.main()
