"""Check a generated X5Desk USB reference offline. No device access or writes."""
import argparse
import json
from pathlib import Path
import struct
import subprocess


def require(ok, context):
    if not ok:
        raise ValueError(context)


def frame(raw, code, label):
    require(len(raw) >= 25 and raw[:7] == b"UCD2\x01\x0c\x04", label + " header")
    length, method, content, flags, reserved = struct.unpack_from("<IHBIH", raw, 8)
    require(length == len(raw) - 16 and (method, content, flags, reserved) ==
            (code, 2, 0x80000001, 0), label + " envelope")
    checksum = 0xffffffff
    for value in raw[:-4]:
        checksum ^= value
        for _ in range(32):
            top = checksum & 0x80000000
            checksum = (checksum << 1) & 0xffffffff
            if top:
                checksum ^= 0x04c11db7
    require(checksum == int.from_bytes(raw[-4:], "little"), label + " checksum")
    return raw[21:-4]


def preview(item):
    """Decode the documented prefixes only. This is a fixture check, not a stream parser."""
    b = bytes.fromhex(item["prefix_hex"])
    kind, n, ts = item["kind"], item["payload_length"], item["ts_ms"]
    x5 = item["model"] == "X5"
    require((x5 or item["model"] == "X6") and ts > 0, "model or timestamp")
    require(len(b) == (60 if kind == 132 else n), "prefix size")
    if kind == 64 and not x5:
        require(n == 8, "X6 shutter")
        return {"ms": [struct.unpack("<d", b)[0] * 1000]}
    if kind == 64:
        require(n == 32 and struct.unpack_from("<QQ", b) == (0xd3575, ts), "X5 shutter")
        return {"ms": [struct.unpack_from("<d", b, 16)[0] * 1000]}
    require(struct.unpack_from("<Q", b)[0] == ts, "embedded timestamp")
    if kind == 131:
        require(n == 72, "framing length")
        return {"header": list(struct.unpack_from("<II", b, 8))}
    require(kind == 132 and n == (229 if x5 else 1353), "auxiliary length")
    require(b[8:12] == (b"\x00\x02\xdc\x00" if x5 else b"\x00\x02\x40\x05"), "auxiliary header")
    require(struct.unpack_from("<I", b, 16)[0] == (4 if x5 else 5), "auxiliary version")
    ms, iso = [], []
    for offset in (20, 44):
        duration, word, repeat, sensitivity = struct.unpack_from("<fIfI", b, offset)
        if not x5:
            require(repeat == duration and word == 16 * sensitivity, "X6 channel")
        ms.append(duration)
        iso.append(word if x5 else sensitivity)
    return {"ms": ms, "iso": iso}


def highlights(item):
    """Require complete blocks for these recorded examples, including repeated kinds."""
    data = bytes.fromhex(item["record10_hex"])
    pos, offsets = 0, []
    widths = {1: 8, 2: 16, 3: 8, 4: 8, 16: 8, 17: 8, 18: 16}
    while pos < len(data):
        require(pos + 5 <= len(data), "short anchor header")
        kind, count = struct.unpack_from("<BI", data, pos)
        pos += 5
        require(kind in widths, "unknown anchor kind")
        end = pos + widths[kind] * count
        require(end <= len(data), "short anchor body")
        if kind == 1:
            for (stamp,) in struct.iter_unpack("<Q", data[pos:end]):
                require(stamp >= item["first_frame_us"], "highlight precedes picture zero")
                offsets.append(stamp - item["first_frame_us"])
        pos = end
    return offsets


def verify(folder, protobuf):
    data = json.loads((folder / "camera-api.json").read_text(encoding="utf-8"))
    require(data["version"] == 1 and data["examples"] and data["preview_examples"], "schema")
    descriptor = "--descriptor_set_in=" + str(folder / "camera.pb")
    for name, example in data["examples"].items():
        method = data["methods"][example["method"]]
        packet = bytes.fromhex(example["ucd2_hex"])
        body = frame(packet, method["id"], name)
        require(packet[7] == 1 and body.hex() == example["body_hex"], name + " body")
        if method["request"] == "empty":
            require(not body, name + " empty request")
        elif protobuf:
            msg = "cam." + method["request"]
            decoded = subprocess.check_output(["protoc", descriptor, "--decode=" + msg], input=body)
            encoded = subprocess.check_output(["protoc", descriptor, "--encode=" + msg], input=decoded)
            require(encoded == body, name + " round trip")
    reply = frame(bytes.fromhex(data["examples"]["identity"]["reply_hex"]), 200, "identity reply")
    if protobuf:
        decoded = subprocess.check_output(["protoc", descriptor, "--decode=cam.ReadSettingsReply"], input=reply)
        require(b"Insta360 X6" in decoded and b"v1.4.165" in decoded, "identity reply")
    for item in data["preview_examples"]:
        require(preview(item) == item["expected"], item["description"])
    marks = data["highlight_examples"]
    require({m["model"] for m in marks} == {"X5", "X6"}, "highlight models")
    for item in marks:
        require(highlights(item) == item["offsets_us"], item["model"] + " highlights")
    print(len(data["examples"]), "request frames, one reply,", len(marks),
          "highlight records and", len(data["preview_examples"]),
          "preview fixtures passed. Protobuf round trips", "enabled" if protobuf else "disabled")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", nargs="?", type=Path, default=Path(__file__).resolve().parent)
    parser.add_argument("--protobuf", action="store_true", help="also decode using protoc on PATH")
    args = parser.parse_args()
    verify(args.folder, args.protobuf)
