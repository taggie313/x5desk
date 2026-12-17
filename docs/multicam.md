# Offline multicamera review

Use short local takes. This tool makes a self-contained HTML editor with
embedded 30 fps proxies. Keep the entire folder private. The example commands
run from the repository root with Python 3, OpenCV, NumPy, FFmpeg and ffprobe.

```sh
cargo build --locked -p export --example monitor_map
cargo build --locked -p cam --example dual_usb
python3 tools/multicam.py project X5.insv X6.insv --log take.log
python3 tools/multicam.py other angle1.mp4 angle2.mp4 angle3.mp4
python3 tools/multicam.py manual X5.insv X6.insv --offset-ms 78.401
```

Use a new output folder. With a paired log, supply the measured X5 and X6
originals in order. This checks original metadata and uses the same clock
and shared-audio fallback as [replay](paired-usb.md). Without a log, each
additional camera is matched by sound against camera 1. The matcher uses up
to the first 60 seconds and searches within two seconds of zero. An unaligned
source is parked at zero for inspection. Set the offset before editing. For
manual sync use the cue time in each additional file minus the cue time in
file 1, in milliseconds. A positive number skips that much lead on the
additional file when aligning a pair.

Open index.html in a WebGL 2 browser. Use Space for playback and 1–8 to cut.
Drag the program or move the sliders to add a keyframe on the selected angle.
Each camera keeps its own path through cuts. Click a cut or keyframe to seek
there before removing it. Set offsets first because changing sync clears edits.
Save the edit JSON and load it with the same project. On Pinky double-click
export-multicam.command in the project and choose that JSON, or run

```sh
python3 tools/render-multicam.py project multicam.json review.mp4
```

The 960×540 review MP4 uses nearest proxy frames and keeps camera 1 audio
when available. Dual square INSV video uses static recorded lens calibration,
including eligible X6 guard corrections, with a simple feather. A single
2:1 video is interpreted as equirectangular. Other single tracks, including
square FreeFrame, are shown as flat crops. No gyro stabilization, optical
flow, FreeFrame lens rectification or original-resolution finishing. Extreme
flat pan or zoom settings can show black edges. Browser previews can drift
by a frame or two. The offline renderer samples from the saved timeline.
There is no drift correction or frame lock. Limit projects to 2–8 short clips
that fit comfortably in browser memory.
