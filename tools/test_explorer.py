"""Offline checks. Run after building the camera API and virtual_camera."""
import json
from pathlib import Path
import runpy
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / "target/debug/examples/virtual_camera"
DIR = ROOT / "target/offline-explorer"
api = runpy.run_path(str(ROOT / "tools/protocol-explorer.py"))


class Explorer(unittest.TestCase):
    def test_lost_response(self):
        data = json.loads((DIR / "camera-api.json").read_text())
        for model in api["MODELS"]:
            trace = api["simulate"](BIN, data, model)
            commands = ["!lose-next", trace[3]["request"], trace[4]["request"]]
            result = subprocess.check_output(
                [BIN, model], input="\n".join(commands)+"\n", text=True).splitlines()
            self.assertEqual(result[:2], ["ARMED", "LOST"])
            self.assertIn("0a020801", result[2])  # status { state: RECORDING }

    def test_page(self):
        chrome = Path("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome")
        if not chrome.exists():
            self.skipTest("local Chrome not installed")
        test = """
        function check(cond) { if(!cond) throw Error('check failed') }
        check(entries().length===27);
        $('search').value='0x41';show();check($('detail').textContent.includes('SET_ACTIVE_SENSOR'));
        $('search').value='';$('model').value='X4';$('type').value='Observed';show();
        check(entries().some(e=>e.id===201));check(!entries().some(e=>e.id===232));
        $('type').value='All methods';
        for (tab=0;tab<5;tab++){
          show(); for(const r of entries())check(r.body().length>0);
        }
        tab=1;$('search').value='82';show();check($('list').textContent.includes('Settings'));
        tab=3;selected='6';$('search').value='';show();
        check($('detail').textContent.includes('LENS_FRONT'));
        $('model').value='X6';show();check($('detail').textContent.includes('LENS_REAR'));
        $('ignore').checked=true;show();check($('detail').textContent.includes('LENS_BOTH'));
        tab=5;$('model').value='X4';$('search').value='0x61';show();
        check($('list').textContent.includes('Wake beacon'));
        $('model').value='X5';show();check(!$('list').textContent.includes('Wake beacon'));
        check($('detail').textContent.includes('standby duration'));
        check($('revision').textContent===data.version);
        tab=6;$('model').value='X6';$('search').value='0x27';show();
        check($('list').textContent.includes('UCD2 control'));
        check(!$('list').textContent.includes('Single remote take'));
        $('search').value='v1.4.165';selected='x6-wifi';show();
        check($('detail').textContent.includes('refused on hardware'));
        check($('detail').querySelector('a[href="#0/AUTHORIZE"]'));
        tab=0;selected='CAPTURE_STATUS';$('search').value='';show();
        check($('detail').querySelector('a[href="#6/x6-wifi"]'));
        document.body.dataset.result='passed';
        """
        with tempfile.TemporaryDirectory() as d:
            html = (DIR / "explorer.html").read_text()
            p = Path(d) / "check.html"
            p.write_text(html.replace("</script></html>", test+"</script></html>"))
            out = subprocess.check_output([chrome, "--headless", "--disable-background-networking",
                                          "--user-data-dir="+d+"/browser", "--no-first-run",
                                          "--dump-dom", p.as_uri()], stderr=subprocess.DEVNULL,
                                          timeout=25)
            self.assertIn(b'data-result="passed"', out[:5000])


if __name__ == "__main__":
    unittest.main()
