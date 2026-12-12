"""Cross-reference local lib-one-proto descriptors and X5Desk, without USB access."""
import argparse
import ast
import csv
import re
import subprocess
import sys
import tempfile
import zipfile
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def decode(kind, data):
    text = subprocess.check_output(
        ["protoc", "--decode=google.protobuf." + kind, "google/protobuf/descriptor.proto"],
        input=data,
    ).decode()
    # Only descriptor names, numbers, kinds and explicit type references are used.
    stack = [defaultdict(list)]
    for line in text.splitlines():
        line = line.strip()
        if line.endswith(" {"):
            node = defaultdict(list)
            stack[-1][line[:-2]].append(node)
            stack.append(node)
        elif line == "}":
            stack.pop()
        elif ": " in line:
            k, value = line.split(": ", 1)
            stack[-1][k].append(value.strip('"'))
    return stack[0]


def reference(path):
    # Parse literal descriptors only. Never import code from the input wheel.
    bundle = bytearray()
    with zipfile.ZipFile(path) as wheel:
        for filename in sorted(wheel.namelist()):
            if filename.endswith("_pb2.py"):
                calls = [x for x in ast.walk(ast.parse(wheel.read(filename)))
                         if isinstance(x, ast.Call) and getattr(x.func, "attr", "") == "AddSerializedFile"]
                if len(calls) != 1:
                    raise ValueError(filename)
                blob = ast.literal_eval(calls[0].args[0])
                # FileDescriptorSet.file is a repeated length-delimited field 1.
                bundle.append(10)
                size = len(blob)
                while size >= 128:
                    bundle.append((size & 127) | 128)
                    size >>= 7
                bundle.append(size)
                bundle.extend(blob)
    return decode("FileDescriptorSet", bundle)["file"]


def local():
    proto = ROOT / "crates/proto/proto"
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "local.pb"
        subprocess.run(["protoc", "--descriptor_set_out=" + str(path),
                        *sorted(p.name for p in proto.glob("*.proto"))], cwd=proto, check=True)
        return decode("FileDescriptorSet", path.read_bytes())["file"]


def index(files):
    groups = {}
    def visit(parent, prefix):
        for kind in ("message_type", "nested_type", "enum_type"):
            for node in parent[kind]:
                name = prefix + node["name"][0]
                rows = defaultdict(list)
                for f in node["field"] + node["value"]:
                    typ = (f["type_name"] or f["type"] or [""])[0]
                    typ = typ.removeprefix(".insta360.messages.").removeprefix(".cam.").removeprefix("TYPE_")
                    if f["label"] == ["LABEL_REPEATED"]:
                        typ += "[]"
                    rows[int(f["number"][0])].append((f["name"][0], typ))
                if name in groups:
                    raise ValueError("duplicate definition " + name)
                groups[name] = rows
                visit(node, name + ".")
    for file in files:
        visit(file, "")
    return groups


def codes():
    source = (ROOT / "crates/link/src/lib.rs").read_text()
    commands = source.split("pub mod code {")[1].split("}")[0]
    for name, code in re.findall(r"pub const (\w+): u16 = (\d+);", commands):
        yield int(code), name
    notes = source.split("let n = match code {")[1].split("_ => None")[0]
    for code, name in re.findall(r"(\d+) => .*?Note::(\w+)", notes, re.S):
        yield int(code), name


# Match only known numbering domains. Matching a number does not prove semantics.
PAIRS = {
    "AuthorizationOperationType": "AuthOp",
    "NotificationAuthorizationResult": "AuthNote",
    "NotificationAuthorizationResult.AuthorizationResult": "AuthNote.Outcome",
    "CheckAuthorization": "Authorize",
    "CheckAuthorizationResp": "AuthorizeReply",
    "CheckAuthorizationResp.AuthorizationStatus": "AuthorizeReply.Status",
    "EditFileInfoList": "FileMarks",
    "EditFileInfo": "FileMark",
    "FavoriteInfo": "Favorite",
    "FileInfo_List": "Entries",
    "FileInfo": "Entry",
    "SetFavorite": "FavoriteFlag",
    "SetFavoriteList": "SetFavorites",
    "PhotographyOptions.FlowStateHorizonType": "Params.Horizon",
    "ExtraMetadata": "Metadata",
    "ExtraMetadata.Vector2": "Metadata.Pair",
    "ExtraMetadata.FileGroupInfo": "Metadata.Group",
    "MessageCode": "link",
    "PhotographyOptions": "Params",
    "PhotographyOptionType": "Param",
    "Options": "Settings",
    "OptionType": "Setting",
    "VideoResolution": "Resolution",
    "PhotoSize": "PhotoResolution",
    "VideoSubMode": "VideoMode",
    "PhotoSubMode": "PhotoMode",
    "SensorDevice": "Lens",
    "FunctionMode": "Profile",
    "GammaMode": "Color",
    "FovType": "Fov",
    "ExposureOptions": "Params.Exposure",
    "ExposureOptions.Program": "Params.Exposure.Program",
    "PhotographyOptions.Pano_Exposure_Mode": "Params.LensExposure",
    "Options.WifiInfo": "Settings.Wifi",
    "Options.WifiInfo.Mode": "Settings.Wifi.Mode",
    "Options.WifiInfo.WifiState": "Settings.Wifi.State",
    "Options.Bt_Wakeup_Sw": "Settings.BleWake",
    "GetOptions": "ReadSettings",
    "GetOptionsResp": "ReadSettingsReply",
    "SetOptions": "WriteSettings",
    "SetOptionsResp": "WriteSettingsReply",
    "GetPhotographyOptions": "ReadParams",
    "GetPhotographyOptionsResp": "ReadParamsReply",
    "SetPhotographyOptions": "WriteParams",
    "SetPhotographyOptionsResp": "WriteParamsReply",
    "GetActiveSensorDeviceResp": "ActiveSensor",
    "SetActiveSensorDevice": "ActiveSensor",
    "TakePicture": "TakePhoto",
    "TakePicture.Mode": "TakePhoto.Kind",
    "TakePictureResponse": "TakePhotoReply",
    "Photo": "PhotoFile",
    "Video": "VideoFile",
    "RawCaptureType": "Format",
    "StartCapture": "StartRecording",
    "StopCapture": "StopRecording",
    "StopCaptureResp": "StopRecordingReply",
    "StartLiveStream": "StartPreview",
    "TimelapseOptions": "LapseOptions",
    "TimelapseMode": "LapseMode",
    "SetTimelapseOptionsResp": "WriteLapseReply",
    "GetTimelapseOptions": "ReadLapse",
    "GetTimelapseOptionsResp": "ReadLapseReply",
    "SetTimelapseOptions": "WriteLapse",
    "StartTimelapse": "StartLapse",
    "StopTimelapse": "StopLapse",
    "StopTimelapseResp": "StopLapseReply",
    "SetKeyTimePoint": "Mark",
    "SetKeyTimePoint.KeyTimePointType": "Mark.Kind",
    "CameraCaptureState": "CaptureState",
    "CameraCaptureStatus": "CaptureStatus",
    "CaptureStatus": "CaptureNote",
    "GetCurrentCaptureStatusResp": "CaptureStatusReply",
    "NotificationBatteryUpdate": "BatteryNote",
    "NotificationBatteryLow": "BatteryLowNote",
    "NotificationShutdown": "ShutdownNote",
    "NotificationShutdown.ErrorCode": "ShutdownNote.Cause",
    "NotificationCaptureStopped": "StoppedNote",
    "NotificationCaptureStopped.ErrorCode": "StoppedNote.Cause",
    "NotificationTakePictureStateUpdate": "PhotoNote",
    "NotificationTakePictureStateUpdate.TakePictureState": "PhotoNote.Stage",
    "TempState": "TempNote",
    "TemperatureState": "Temp",
    "LiveStreamParamsUpdate": "LiveNote",
    "WindowCropInfo": "Crop",
    "BatteryStatus": "Battery",
    "BatteryStatus.PowerType": "Battery.Power",
    "StorageState": "Storage",
    "CardState": "Card",
    "GetFileList": "ListFiles",
    "GetFileListResp": "ListFilesReply",
    "MediaType": "Media",
    "GetFileExtra": "ReadExtra",
    "GetFileExtra.GyroOptions": "ReadExtra.Gyro",
    "DeleteFiles": "DeleteFiles",
    "DeleteFilesResp": "DeleteFilesReply",
    "Error": "Error",
    "Error.ErrorCode": "Error.Code",
    "CaptureMode": "RecordMode",
}


def main():
    arg = argparse.ArgumentParser(description=__doc__)
    arg.add_argument("wheel", type=Path)
    arg.add_argument("--snapshot", action="append", type=Path, default=[],
                     help="ReadParamsReply binary, use only with VIDEO_NORMAL")
    args = arg.parse_args()
    refs = reference(args.wheel)
    ref, app = index(refs), index(local())
    app["link"] = {n: [(name, "")] for n, name in codes()}
    observed = defaultdict(list)
    samples = defaultdict(set)
    for path in args.snapshot:
        decoded = subprocess.check_output(["protoc", "--decode_raw"], input=path.read_bytes()).decode()
        payload = re.search(r"^2 \{\n(.*?)^\}", decoded, re.M | re.S)
        if not payload:
            raise ValueError("missing parameter payload in " + str(path))
        fields = defaultdict(list)
        for entry in re.split(r"(?m)(?=^  \d+(?::| \{))", payload[1]):
            if entry:
                n = int(re.match(r"  (\d+)", entry)[1])
                fields[n].append(entry)
        for n, entries in fields.items():
            observed[n].append(path.stem)
            samples[n].add(tuple(entries))
    out = csv.writer(sys.stdout, lineterminator="\n")
    out.writerow(["reference_scope", "id", "reference_name", "reference_type",
                  "local_scope", "local_name", "local_type", "seen_in", "distinct_readings"])
    for name in sorted(set(ref) | set(PAIRS)):
        scope = PAIRS.get(name, "")
        left, right = ref.get(name, {}), app[scope] if scope else {}
        seen = observed if name == "PhotographyOptions" else {}
        if not left and not right:
            out.writerow([name, "", "", "empty", scope, "", "empty" if scope else "", "", ""])
        for n in sorted(set(left) | set(right) | set(seen)):
            for a, t in left.get(n, [("", "")]):
                for b, u in right.get(n, [("", "")]):
                    out.writerow([name, n, a, t, scope, b, u, " ".join(seen.get(n, [])),
                                  len(samples[n]) if n in seen else ""])
    for scope in sorted(set(app) - set(PAIRS.values())):
        if not app[scope]:
            out.writerow(["", "", "", "", scope, "", "empty", "", ""])
        for n, fields in sorted(app[scope].items()):
            for b, u in fields:
                out.writerow(["", n, "", "", scope, b, u, "", ""])
    print(len(refs), "reference files,", len(ref), "reference groups,", len(observed),
          "distinct reported photography fields", file=sys.stderr)


if __name__ == "__main__":
    main()
