"""Offline checks for the mapping tool. Run with python3 tools/test_protocol_map.py."""
import runpy
import unittest
from pathlib import Path

tool = runpy.run_path(str(Path(__file__).with_name("protocol-map.py")))


class ProtocolMap(unittest.TestCase):
    def test_local_definitions(self):
        app = tool["index"](tool["local"]())
        app["link"] = {n: [(name, "")] for n, name in tool["codes"]()}
        self.assertFalse(set(tool["PAIRS"].values()) - app.keys())
        self.assertEqual(app["Params"][35], [("color_mode", "UINT32")])
        self.assertEqual(app["Params.Exposure.Program"][3][0][0], "PROGRAM_MANUAL")
        self.assertEqual(app["link"][10][0][0], "READ_PARAMS")
        self.assertEqual(app["link"][8195][0][0], "Battery")
        self.assertNotIn(32, app["link"])

    def test_reference_namespaces(self):
        pairs = tool["PAIRS"]
        self.assertEqual(pairs["PhotographyOptions"], "Params")
        self.assertEqual(pairs["Options"], "Settings")
        self.assertEqual(pairs["MessageCode"], "link")
        self.assertNotIn("PhotographyOptions.COLOR_MODE", pairs)


if __name__ == "__main__":
    unittest.main()
