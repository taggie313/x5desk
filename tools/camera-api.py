"""Build an offline reference using X5Desk's own schemas and captured identity fixture."""
import html
import json
from pathlib import Path
import runpy
import struct
import subprocess
import sys

mapping = runpy.run_path(str(Path(__file__).with_name("protocol-map.py")))
root = mapping["ROOT"]
proto = root / "crates/proto/proto"
sources = sorted(p.name for p in proto.glob("*.proto"))
methods = """# method | request | response | X6 scope | completion check
START_PREVIEW|StartPreview|ack|preview|Wait for 8234, a decodable keyframe and advancing timestamps.
STOP_PREVIEW|empty|ack|preview|Wait for the decoder to drain and close. This does not stop recording.
TAKE_PHOTO|TakePhoto|TakePhotoReply|capture|Single PureShot or RAW. The reply may be empty. Wait for idle and a new original.
START_RECORDING|StartRecording|ack|capture|Read method 15 until the expected mode-specific recording state advances.
STOP_RECORDING|StopRecording|StopRecordingReply|capture|Use the matching record mode in field 2. Confirm idle and find the URI in the source inventory.
WRITE_SETTINGS|WriteSettings|WriteSettingsReply|mode|Only verified submodes on keys 40 and 41. Read both keys and lens 82 again.
READ_SETTINGS|ReadSettings|ReadSettingsReply|read|Check echoed keys. Model 48 and firmware 30 identify the responding unit.
WRITE_PARAMS|WriteParams|WriteParamsReply|profile|Use the active profile and the smallest valid key set. Read 10 again and verify dependent fields.
READ_PARAMS|ReadParams|ReadParamsReply|read|Inspect reported keys. Check the active mode before interpreting 99. Use VideoTimesReply for standard Video or FreeFrame and PhotoCountsReply for Single or Interval photos.
READ_EXTRA|ReadExtra|bytes|read|Raw trailer data. Verify kind and bounds before decoding thumbnails or marks.
DELETE_FILES|DeleteFiles|DeleteFilesReply|excluded|Outside the X6 USB implementation. No write example.
LIST_FILES|ListFiles|ListFilesReply|read|Page by returned count. Stop at total or an empty page. Deduplicate by volume and path.
CAPTURE_STATUS|empty|CaptureStatusReply|read|Require status presence. State 0 is idle. Interpret field 2 according to mode.
READ_LAPSE|ReadLapse|ReadLapseReply|read|Read the active mode after switching. Interval is in milliseconds.
WRITE_LAPSE|WriteLapse|WriteLapseReply|profile|Spacing only. Compare the full method 17 response after writing.
START_LAPSE|StartLapse|ack|capture|Confirm state 2, 3 or 19 according to the active lapse mode.
STOP_LAPSE|StopLapse|StopLapseReply|capture|Check for idle and new originals even if no URI was returned.
ERASE|empty|ack|excluded|Destructive storage operation. Outside the X6 USB implementation.
LIST_ENTRIES|ListEntries|Entries|read|Decode each nonempty Entry.meta independently as Metadata. Proxies can be absent.
AUTHORIZE|Authorize|AuthorizeReply|excluded|Separate Wi-Fi client flow. X6 USB readiness uses a matched model reply.
MARK|Mark|ack|capture|During recording. Verify all kind-1 blocks in saved record 10. The camera chooses the timestamp.
SET_ACTIVE_SENSOR|ActiveSensor|ack|lens|Read 66, setting 82 and capture state. During a cut verify continuity.
GET_ACTIVE_SENSOR|empty|ActiveSensor|read|Compare device in field 1 with setting 82.
LOCATE_FILE|LocateFile|LocateFileReply|read|Kind 3 gives configuration URI and version. Fetch the URI through type 7.
SET_FAVORITES|SetFavorites|ack|excluded|Outside the X6 USB implementation.
READ_FAVORITES|empty|FileMarks|read|Read-only inventory. Join entries by path.
FORMAT_VOLUME|FormatVolume|ack|excluded|Destructive storage operation. Outside the X6 USB implementation."""
examples = """identity|READ_SETTINGS|keys: 48 keys: 30
status|CAPTURE_STATUS|
active-sensor|GET_ACTIVE_SENSOR|
configuration|LOCATE_FILE|kind: 3
state|READ_SETTINGS|keys: 40 keys: 41 keys: 82 keys: 11 keys: 20 keys: 176
remote-status|READ_SETTINGS|keys: 49 keys: 50
instaframe-reference|READ_PARAMS|keys: 31 keys: 35 keys: 78 keys: 81 profile: 64
instaframe-framing|READ_PARAMS|keys: 31 keys: 33 keys: 53 keys: 70 keys: 81 profile: 64
instaframe-angle-80|WRITE_PARAMS|keys: 81 params { view_angle: 80 } profile: 64
instaframe-angle-110|WRITE_PARAMS|keys: 81 params { view_angle: 110 } profile: 64
instaframe-angle-160|WRITE_PARAMS|keys: 81 params { view_angle: 160 } profile: 64
hdr-read|READ_PARAMS|keys: 31 keys: 32 keys: 35 keys: 63 profile: 7
hdr-preference-on|WRITE_PARAMS|keys: 63 params { hdr: true } profile: 7
hdr-preference-off|WRITE_PARAMS|keys: 63 params { hdr: false } profile: 7
internal-inventory|LIST_FILES|media: 2 limit: 100 volume: 2
internal-metadata|LIST_ENTRIES|volume: 2
preview|START_PREVIEW|video: true bitrate: 40 resolution: 44 gyro: true bitrate2: 40 resolution2: 34
preview-stop|STOP_PREVIEW|
standard-video|WRITE_SETTINGS|keys: 41 settings { video_mode: 0 }
single-photo|WRITE_SETTINGS|keys: 40 settings { photo_mode: 0 }
front|SET_ACTIVE_SENSOR|device: 1
rear|SET_ACTIVE_SENSOR|device: 2
panoramic|SET_ACTIVE_SENSOR|device: 3
profile|READ_PARAMS|keys: 31 keys: 35 keys: 41 keys: 99 profile: 7
freeframe-storage|READ_PARAMS|keys: 31 keys: 35 keys: 41 keys: 99 profile: 16
metering-state|READ_PARAMS|keys: 100 keys: 21 keys: 46 profile: 7
pro|WRITE_PARAMS|keys: 100 params { exposure_control: 2 } profile: 7
manual-exposure|WRITE_PARAMS|keys: 21 params { video_exposure { program: 3 iso: 400 shutter: 0.01 } } profile: 7
normal-single|WRITE_PARAMS|keys: 35 params { color_mode: 2 } profile: 7
normal-panoramic|WRITE_PARAMS|keys: 35 params { color_mode: 1 } profile: 7
dolby|WRITE_PARAMS|keys: 35 params { color_mode: 5 } profile: 7
angle|WRITE_PARAMS|keys: 81 params { view_angle: 110 } profile: 7
horizon-off|WRITE_PARAMS|keys: 70 params { horizon: 0 } profile: 7
eis-off|WRITE_PARAMS|keys: 42 params { dark_eis: false } profile: 7
panoramic-4k30|WRITE_PARAMS|keys: 31 params { resolution: 0 } profile: 7
loop-3-min|WRITE_PARAMS|keys: 29 params { duration: 180 } profile: 17
single-photo-capacity|READ_PARAMS|keys: 40 keys: 41 keys: 99 keys: 25 keys: 77 keys: 26 profile: 6
interval-photo-capacity|READ_PARAMS|keys: 40 keys: 41 keys: 99 keys: 25 keys: 77 keys: 26 profile: 3
single-photo-state|READ_PARAMS|keys: 25 keys: 26 keys: 40 keys: 77 profile: 6
single-timer-off|WRITE_PARAMS|keys: 26 params {} profile: 6
single-timer-five|WRITE_PARAMS|keys: 26 params { timer: 5 } profile: 6
single-pureshot|TAKE_PHOTO|format: 3
video-start|START_RECORDING|mode: 1
video-stop|STOP_RECORDING|mode: 1
freeframe-exposure|READ_PARAMS|keys: 31 keys: 33 keys: 70 keys: 100 keys: 21 profile: 16
freeframe-pro|WRITE_PARAMS|keys: 100 params { exposure_control: 2 } profile: 16
freeframe-manual|WRITE_PARAMS|keys: 21 params { video_exposure { program: 3 iso: 400 shutter: 0.005 } } profile: 16
freeframe-iso-priority|WRITE_PARAMS|keys: 21 params { video_exposure { program: 1 iso: 400 } } profile: 16
freeframe-shutter-priority|WRITE_PARAMS|keys: 21 params { video_exposure { program: 2 shutter: 0.02 } } profile: 16
freeframe-auto|WRITE_PARAMS|keys: 21 params { video_exposure {} } profile: 16
freeframe-tuning|READ_PARAMS|keys: 7 keys: 24 keys: 39 profile: 16
freeframe-ev-minus|WRITE_PARAMS|keys: 7 params { ev: -3 } profile: 16
freeframe-ev-zero|WRITE_PARAMS|keys: 7 params {} profile: 16
freeframe-wb-5000|WRITE_PARAMS|keys: 39 params { white_balance: 5000 } profile: 16
freeframe-wb-auto|WRITE_PARAMS|keys: 39 params {} profile: 16
freeframe-iso-limit-800|WRITE_PARAMS|keys: 24 params { iso_max: 800 } profile: 16
freeframe-iso-limit-auto|WRITE_PARAMS|keys: 24 params {} profile: 16
freeframe-normal|WRITE_PARAMS|keys: 100 params { exposure_control: 1 } profile: 16
freeframe-start|START_RECORDING|mode: 5
freeframe-stop|STOP_RECORDING|mode: 5
purevideo-start|START_RECORDING|mode: 11
purevideo-stop|STOP_RECORDING|mode: 11
highlight|MARK|ms: 1500 tag: "com.insta360.keyTime.highlight"
read-highlights|READ_EXTRA|uri: "/DCIM/Camera01/EXAMPLE.insv" kind: 10 gyro { time {} }
read-spacing|READ_LAPSE|mode: 1
spacing-1s|WRITE_LAPSE|options { interval_ms: 1000 } mode: 1
timelapse-start|START_LAPSE|mode: 1
timelapse-stop|STOP_LAPSE|mode: 1
interval-photo-settings|READ_PARAMS|keys: 40 keys: 41 keys: 25 keys: 77 keys: 26 profile: 3
interval-x5-low|WRITE_PARAMS|keys: 40 params { photo_resolution: 12 } profile: 3
interval-x5-high|WRITE_PARAMS|keys: 40 params { photo_resolution: 11 } profile: 3
interval-x6-low|WRITE_PARAMS|keys: 40 params { photo_resolution: 27 } profile: 3
interval-x6-high|WRITE_PARAMS|keys: 40 params { photo_resolution: 25 } profile: 3
interval-read|READ_LAPSE|mode: 2
interval-spacing-5s|WRITE_LAPSE|options { interval_ms: 5000 } mode: 2
interval-spacing-10s|WRITE_LAPSE|options { interval_ms: 10000 } mode: 2
interval-spacing-3s|WRITE_LAPSE|options { interval_ms: 3000 } mode: 2
interval-start|START_LAPSE|mode: 2
interval-stop|STOP_LAPSE|mode: 2
inventory|LIST_FILES|media: 2 limit: 100 volume: 3
metadata|LIST_ENTRIES|volume: 3
favorites|READ_FAVORITES|"""
events = dict(zip([8194,8195,8196,8197,8198,8199,8201,8202,8208,8209,
                   8214,8215,8219,8230,8234,8275,8279,8305,8311,8334],
                  "SplitNote BatteryNote BatteryLowNote ShutdownNote CardNote empty StoppedNote PhotoNote CaptureNote AuthNote TempNote empty PostureNote RecordNote LiveNote ModeNote DeleteNote VolumeNote TakePhotoReply ParamsNote".split()))


def packet(code, body, seq=1):
    payload = struct.pack("<HBIH", code, 2, 0x80000001, 0) + body
    data = struct.pack("<4sBBBBI", b"UCD2", 1, 12, 4, seq, len(payload)) + payload
    crc = 0xffffffff
    for byte in data:
        crc ^= byte
        for _ in range(32):
            crc = ((crc << 1) ^ (0x04c11db7 if crc >> 31 else 0)) & 0xffffffff
    return (data + struct.pack("<I", crc)).hex()


GUIDES = {"camera-api.md": "guide", "x4-usb.md": "x4", "preview-telemetry.md": "preview", "paired-usb.md": "paired"}


def article(filename, section):
    source = (root / "docs" / filename).read_text()
    try:
        import markdown
        from markdown.extensions.toc import slugify
    except ImportError:
        body = "<pre>" + html.escape(source) + "</pre>"
    else:
        # These are trusted, repository-owned docs. Give each article its own
        # anchor namespace and resolve links within the standalone file.
        def anchor(title, separator):
            return section + "-" + slugify(title, separator)

        renderer = markdown.Markdown(
            extensions=["tables", "fenced_code", "toc"],
            extension_configs={"toc": {"slugify": anchor, "toc_depth": "2-3"}},
        )
        body = renderer.convert(source)
        for path, key in GUIDES.items():
            body = body.replace(f'href="{path}#', f'href="#{key}-').replace(
                f'href="{path}"', f'href="#{key}"')
        body = renderer.toc + body
    return f'<article id="{section}"><a href="#lookup">Back to lookup ↑</a>{body}</article>'


def build(out):
    out.mkdir(parents=True, exist_ok=True)
    schema = mapping["index"](mapping["local"]())
    codes = dict(mapping["codes"]())
    commands = {v:k for k,v in codes.items() if k < 8192}
    assert set(events) == {i for i in codes if i >= 8192}
    assert set(events.values()) <= set(schema) | {"empty"}
    ref = {}
    rows = []

    def add(key, label, desc):
        rows.append(f'<tr data-section="{section}">' + "".join("<td>" + html.escape(str(c)) + "</td>"
                                    for c in (key, label, desc)) + "</tr>")

    for line in methods.splitlines()[1:]:
        name, req, res, scope, check = line.split("|")
        assert req in schema or req == "empty"
        assert res in schema or res in ("ack", "bytes")
        ref[name] = dict(id=commands[name], request=req, response=res, scope=scope, check=check)
    assert set(ref) == set(commands)
    section = "Methods"
    for name, i in sorted(commands.items(), key=lambda kv: kv[1]):
        r = ref[name]
        add(i, name, "{request} → {response} · {scope} · {check}".format(**r))
    section = "Notifications"
    notices = {}
    for i, typ in events.items():
        notices[i] = dict(name=codes[i], body=typ)
        add(i, codes[i], "Notification · " + typ)
    section = "Examples"
    vectors = {}
    for line in examples.splitlines():
        label, name, txt = line.split("|")
        m = ref[name]
        assert m["scope"] != "excluded" and label not in vectors
        body = b""
        if m["request"] != "empty":
            body = subprocess.check_output(["protoc", "--encode=cam." + m["request"], *sources],
                                           cwd=proto, input=txt.encode())
        else:
            assert not txt
        frame = packet(m["id"], body)
        vectors[label] = dict(method=name, text=txt, body_hex=body.hex(), ucd2_hex=frame)
        add(label, name, (txt or "empty") + " · " + frame)
    reply = "55434432010c049428000000c800020100008000000830081e1219f2010876312e342e31363582030b496e737461333630205836e4cbc1e3"
    fixture = (root / "crates/link/src/ucd2.rs").read_text()
    assert vectors["identity"]["ucd2_hex"] in fixture and reply in fixture
    raw = bytes.fromhex(reply)[21:-4]
    assert packet(200, raw, 148) == reply
    decoded = subprocess.check_output(["protoc","--decode=cam.ReadSettingsReply",*sources],
                                      cwd=proto, input=raw).decode()
    assert "Insta360 X6" in decoded and "v1.4.165" in decoded
    vectors["identity"]["reply_hex"] = reply
    add("identity", "Captured response", decoded + " · " + reply)
    section = "Schema"
    for group, fields in sorted(schema.items()):
        for num, values in sorted(fields.items()):
            for field, typ in values:
                add(f"{group}.{num}", field, typ or "enum")
    section = "Telemetry"
    telemetry = json.loads((root / "docs/preview-examples.json").read_text())
    for item in telemetry:
        prefix = bytes.fromhex(item["prefix_hex"])
        assert len(prefix) <= item["payload_length"]
        add(f'0x{item["kind"]:02X}', item["model"] + " " + item["mode"],
            item["description"] + " · " + json.dumps(item["expected"]))
    highlights = json.loads((root / "docs/highlight-examples.json").read_text())
    for item in highlights:
        add("record 10", item["model"] + " " + item["mode"],
            "Highlight offsets (µs) " + str(item["offsets_us"]) + " · " + item["record10_hex"])
    data = dict(version=1, methods=ref, notifications=notices, schema=schema, examples=vectors,
                preview_examples=telemetry, highlight_examples=highlights)
    (out / "camera-api.json").write_text(json.dumps(data, indent=2, ensure_ascii=False))
    subprocess.run(["protoc","--descriptor_set_out=" + str(out / "camera.pb"),*sources],
                   cwd=proto, check=True)
    page = """<!doctype html><html lang=en><meta charset=utf-8>
<meta name=viewport content="width=device-width,initial-scale=1">
<title>Camera USB reference</title><style>
body{max-width:1080px;margin:auto;padding:3%;font:16px/1.55 system-ui;color:#17364a;overflow-wrap:anywhere}
nav,.filters{display:flex;align-items:center;flex-wrap:wrap;gap:.6rem 1rem}
nav{padding:.8rem 0;border-block:1px solid #bed7da}
.filters{position:sticky;top:0;background:white;padding:.7rem 0}
input,select{font:inherit;padding:.5rem;min-width:0;max-width:100%;border:1px solid #547783;border-radius:5px}
input{flex:1 1 16rem}output{font-variant-numeric:tabular-nums}
table{border-collapse:collapse;width:100%;font-size:.94rem}
th,td{padding:.55rem;vertical-align:top;text-align:left;border-bottom:1px solid #d6e4e6;overflow-wrap:anywhere}
th{background:#eaf5f5}#index{table-layout:fixed}#index th:first-child{width:21%}#index th:nth-child(2){width:26%}
#index td:first-child{color:#066760}#index td:nth-child(2),code{font:14px/1.5 monospace}
tr:hover{background:#edf8fa}a{color:#006661;text-underline-offset:.15em}
article{max-width:52rem;margin:4rem auto;border-top:3px solid #06756a;padding-top:1rem}
article h2{margin-top:2rem}article li{margin:.35em 0}article ul,article ol{padding-left:1.4em}
.toc,pre{padding:.8rem;background:#f0f6f8;border-radius:6px}pre{white-space:pre-wrap}
:target:is(h2,h3){background:#fff4be}
@media(max-width:620px){
 #index thead{position:absolute;clip-path:inset(100%)}#index,#index tbody,#index td,#index tr:not([hidden]){display:block}
 #index td{padding:.14rem 0;border:none}#index tr{padding:.7rem 0;border-bottom:1px solid #bed7da}
 #index td:first-child{font-weight:bold}article table{display:block;overflow-x:auto}article th,article td{min-width:6rem}
}
</style><main><h1>Camera USB reference</h1><p>X6 v1.4.165 · X5 v1.14.21 · X5Desk · 13 Dec 2026</p>
<nav><a href="#guide">Implementation guide</a><a href="#preview">Preview telemetry</a>
<a href="#x4">X4 USB</a><a href="#paired">Paired cameras</a><a href="camera-api.json">JSON</a><a href="camera.pb">Descriptors</a></nav>
<p>Excluded commands are outside X6 support. Schema entries alone do not establish hardware behavior.
Enter a number for exact method, notification and field IDs. Use Param.35 for a specific field.</p>
<section id="lookup" aria-label="Reference lookup">
<div class="filters"><input type=search aria-label="Filter reference" placeholder="Number, method, field or example">
<select aria-label="Section"><option value="">All sections</option><option>Methods</option>
<option>Notifications</option><option>Examples</option><option>Schema</option><option>Telemetry</option></select>
<output aria-live="polite"></output></div>
<table id="index"><thead><tr><th>Key</th><th>Name</th><th>Definition or evidence</th></tr></thead>
<tbody>""" + "".join(rows) + """</tbody></table></section><script>
const q=document.querySelector('input'), section=document.querySelector('select');
const rows=Array.from(document.querySelectorAll('#index tbody tr'), row=>({
  row, id:row.cells[0].textContent.split('.').pop().toLowerCase(),
  text:Array.from(row.cells,c=>c.textContent).join(' ').toLowerCase()
}));
function filter(){
  const term=q.value.trim().toLowerCase(), numeric=/^(?:[0-9]+|0x[0-9a-f]+)$/.test(term);
  let n=0;
  for(const {row,id,text} of rows){
    row.hidden=(section.value!=='' && section.value!==row.dataset.section) ||
      (numeric ? id!==term : !text.includes(term));
    if(!row.hidden)n++;
  }
  document.querySelector('output').value=n===1?'1 row':n+' rows';
}
q.oninput=section.onchange=filter;
filter();
</script>"""
    page += "".join(article(name, key) for name, key in GUIDES.items()) + "</main></html>"
    (out / "camera-api.html").write_text(page)
    print(len(ref), "methods,", len(events), "events,", len(vectors), "vectors,", len(rows), "rows")


if __name__ == "__main__":
    build(Path(sys.argv[1]).resolve())
