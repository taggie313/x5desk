"""Build a private, standalone transport reference and check the simulator's wire transcripts."""
import argparse
import json
from pathlib import Path
import runpy
import struct
import subprocess

TOOLS = Path(__file__).resolve().parent
API = runpy.run_path(str(TOOLS / "camera-api.py"))
frame = runpy.run_path(str(TOOLS / "verify-camera-api.py"))["frame"]
MODELS = dict(X4="v1.9.21", X5="v1.14.21", X6="v1.4.165")
GUIDES = dict(X4="x4-usb.md", X5="x5-11421.md", X6="x6-protocol.md")


def evidence():
    # Deliberately sparse. This is a hand-reviewed method index, not a
    # capability generator. Each model has its own linked bench notes.
    result = {model: {} for model in MODELS}

    def record(models, ids, outcome, note):
        for model in models:
            for method in ids:
                result[model][method] = [outcome, note]

    record(MODELS, [8, 15, 66], "Read", "Bench sessions checked identity, capture state and active sensor.")
    record(MODELS, [10], "Read", "Profile readback is mode dependent. Check the returned keys.")
    record(MODELS, [9], "Write", "Selected profile writes verified by readback. This does not qualify every key.")
    record(MODELS, [4, 5], "Capture", "Standard Video start and stop checked against saved media.")
    record(MODELS, [3], "Capture", "Single Photo produced an original on the tested profile.")
    record(["X4"], [3], "Limited", "Single Photo verified. HDR PureShot RAW stalled in state 5. Do not repeat.")
    record(MODELS, [1], "Preview", "Frames decoded over USB. Layout varies with lens and mode.")
    record(MODELS, [22, 23], "Capture", "Lapse capture verified on selected profiles.")
    record(["X4"], [17, 18], "Spacing", "Interval spacings of 3, 5 and 10 seconds tested.")
    record(["X4"], [201], "Rejected", "Two reads returned status 400.")
    record(["X4"], [12], "Limited", "Only a unique new test file was removed after checking inventory.")
    record(["X4"], [65], "Limited", "Idle switching worked. A live cut acknowledged Rear but remained Front.")
    record(["X5"], [65], "Write", "Idle and live cuts verified, including selected 4K30 single-lens profiles.")
    record(["X6"], [65], "Write", "Selected live cuts verified. Check /CONF, lens readback and recording continuity.")
    record(["X5", "X6"], [60], "Capture", "Check the saved highlight records. The acknowledgement alone is insufficient.")
    return result


def simulate(binary, data, model, ignore=False):
    # Exact canonical developer vectors, no recorded responses or camera files.
    steps = ["identity", "front", "active-sensor", "video-start", "status",
             "rear", "active-sensor", "video-stop", "status"]
    requests = []
    for seq, name in enumerate(steps, 1):
        ex = data["examples"][name]
        method = data["methods"][ex["method"]]
        payload = bytes.fromhex(ex["body_hex"])
        u = bytes.fromhex(API["packet"](method["id"], payload, seq))
        if model == "X6":
            requests.append(u.hex())
        else:
            requests.append((struct.pack("<IBH", len(payload)+16, 4, 0) + u[12:-4]).hex())
    cmd = [binary, model] + (["--ignore-lens"] if ignore else [])
    lines = subprocess.check_output(cmd, input="\n".join(requests)+"\n", text=True).splitlines()
    if len(lines) != len(steps):
        raise ValueError("missing simulator replies")
    trace = []
    for name, request, reply in zip(steps, requests, lines):
        raw = bytes.fromhex(reply)
        if model == "X6":
            body = frame(raw, 200, name)
        else:
            if raw[:16] != struct.pack("<IBHHBIH", len(raw), 4, 0, 200, 2, 0x80000001, 0):
                raise ValueError("unexpected V1 reply")
            body = raw[16:]
        method = data["methods"][data["examples"][name]["method"]]
        response = method["response"]
        decoded = "200 OK"
        if response != "ack":
            decoded = subprocess.check_output(
                ["protoc", "--decode=cam."+response, *API["sources"]],
                cwd=API["proto"], input=body).decode().strip()
        elif body:
            raise ValueError("unexpected acknowledgement body")
        trace.append(dict(step=name, request=request, reply=reply, decoded=decoded))
    expected = "LENS_BOTH" if ignore else "LENS_FRONT" if model == "X4" else "LENS_REAR"
    if (f"Insta360 {model}" not in trace[0]["decoded"] or expected not in trace[6]["decoded"]
            or "RECORDING" not in trace[4]["decoded"]):
        raise ValueError("simulation readback mismatch")
    if body != b"\x0a\x00":
        raise ValueError("expected an explicit idle status")
    return trace


def build(directory, binary):
    data = json.loads((directory / "camera-api.json").read_text())
    data = {k: data[k] for k in ("methods", "schema", "notifications", "examples")}
    for ex in data["examples"].values():
        ex.pop("reply_hex", None)
    wireless = json.loads((TOOLS / "wireless-evidence.json").read_text())
    flows = json.loads((TOOLS / "transport-workflows.json").read_text())
    if len({flow["key"] for flow in flows}) != len(flows):
        raise ValueError("duplicate workflow")
    for flow in flows:
        if not flow["models"] or not set(flow["models"]) <= MODELS.keys():
            raise ValueError("unknown model")
        if not flow["steps"] or not set(flow["steps"]) <= data["methods"].keys():
            raise ValueError("unknown method")
    data["flows"] = flows
    data.update(version=wireless["version"], wireless=wireless["entries"])
    data.update(models=MODELS, evidence=evidence(),
                notes={model: (TOOLS.parent / "docs" / path).read_text() for model, path in GUIDES.items()})
    data["traces"] = {m: [simulate(binary, data, m, fault) for fault in (False, True)] for m in MODELS}
    template = (TOOLS / "explorer.html").read_text()
    output = directory / "explorer.html"
    output.write_text(template.replace("/*DATA*/", json.dumps(data).replace("<", "\\u003c")))
    print(output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--binary", default="target/debug/examples/virtual_camera")
    args = parser.parse_args()
    build(args.directory, args.binary)
