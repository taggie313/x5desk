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
when available. By default, dual square INSV video uses static recorded lens calibration,
including eligible X6 guard corrections, with a simple feather. A single
2:1 video is interpreted as equirectangular. Other single tracks, including
square FreeFrame, are shown as flat crops. The default workflow skips gyro stabilization, optical
flow, FreeFrame lens rectification and original-source finishing. Extreme
flat pan or zoom settings can show black edges. Browser previews can drift
by a frame or two. The offline renderer samples from the saved timeline.
There is no frame lock. For longer takes use disk-backed proxies and optional drift fitting below.

## Export from originals on Pinky

Prepare a new project with stabilized proxies so that keyframes line up with
the master. Keep the originals in place. The local originals.json records
paths, sizes and modification times. The HTML contains only proxies and
review metadata. The master renderer checks the originals before encoding.

```sh
cargo build --locked -p export --example multicam_view
cargo build --locked -p cam --example dual_usb
python3 tools/multicam.py project X5.insv X6.insv --log take.log --master
python3 tools/render-multicam.py project multicam.json master.mp4 --master
```

Alternatively double-click export-master.command in the prepared folder and
choose the saved edit. Default output is 3840×2160 at 30 fps, 8-bit H.264, with
continuous camera 1 audio when available. Dual-lens INSV uses X5Desk's native
calibrated stitch and horizon stabilization with 0.35 s smoothing. Single
tracks use the original pixels with the same flat or 2:1 mapping as review.
Square FreeFrame defaults to an uncorrected crop. See the X6 lens option below.
Allow space for temporary HEVC segments and the final MP4. Test short takes
first. Keep the project private and run launchers only from trusted projects.

## Track a detail and review cuts

Pause at the first usable frame. Choose **Select on cameras** and click a
distinctive detail in an angle thumbnail. For different viewpoints mark that
same detail on each camera at the same instant. Unmarked angles try to match
the first selection. Choose 5, 15 or 60 seconds and click **Track forward**.

The editor compares local image patches five times a second within each
starting view. It rejects low contrast and ambiguous matches and periodically
searches again after losing a detail. Similarity measures appearance, not
identity. Inspect matches after occlusion, perspective changes or rapid motion.
For 360° footage, **Search full sphere** follows details near the edges by
recentering and searches 12 overlapping views after loss. A strong match
updates part of the template. Camera handoffs use the suggested cuts.
Similar objects can still cause false matches. Re-select if the tracker drifts.

**Apply keyframes** adds editable camera moves and keeps existing keys at
matching times. Review suggested cuts by clicking their times. Scores combine
visibility, sharpness, framing and movement. A lead must persist for three
samples and cuts stay at least two seconds apart, including existing cuts.
**Apply suggested cuts** adds them separately. Undo reverses each operation.
Save the JSON to preserve accepted changes. Analysis stays in the browser.

Run the numeric tracking checks with `node tools/test_multicam_track.js`.

## Calibrated X6 FreeFrame and color

Build the helper and prepare a new project. Camera numbers start at 1.

```sh
cargo build --locked -p media --example x6_freeframe
python3 tools/multicam.py project X5.insv X6.insv --log take.log --master --rectify 2 --color
```

The X6 helper checks the single-track FreeFrame metadata and reads the recorded
v6 unified lens model, 13 distortion terms, principal point, sensor crop and
shift. The review proxy uses a 90° square perspective plane. The master maps
directly to the original sensor image. Use Wide, Standard and Close for
90°, 70° and 45° views. Pans outside that square or wider custom fields of
view can show black edges in review where the original still contains
pixels. This is a lens-local view. There is no FreeFrame gyro correction or
manufacturer-specific projection emulation. Verify geometry on a straight-line
target before relying on measurements.

Optional color matching uses seven shared timestamps and limits RGB gains
to 0.8–1.25 against camera 1. This assumes the cameras see comparable
lighting and scene colors. Check the resulting gains in sources.json.
This is an SDR balance adjustment. It does not convert Log, HDR or Dolby Vision.

## Long recordings and independent audio

Use `--disk` during preparation, or run `python3 tools/multicam.py project --disk`.
Open index.html and select all camera-N.mp4 proxies together. The browser
reads the files on demand. Check filenames and sizes and use one folder per
project. The editor attempts a browser-local autosave every two seconds after
changes. Use **Restore autosave** in the same browser at the same path. Keep a
saved JSON copy because private browsing and file storage policies vary.

Use `--drift` before editing to fit audio across nine two-second windows. The
fit replaces the initial estimate. Offsets are in seconds internally and
milliseconds in the project. Each camera time is offset plus rate times the
reference clock. Only a span of at least 30 seconds and drift of at least
1 ms qualify for rate correction. Weak, ambiguous and inconsistent audio can
fail alignment. The initial search is ±2 s around the supplied offset.
Without good shared audio, keep the log or set offsets manually. The fit
assumes constant rates throughout the take.

```sh
python3 tools/render-multicam.py project edit.json delivery.mp4 --master --codec hevc10 --mbps 35 --resume --background
python3 tools/render-multicam.py project edit.json sound.mov --master --codec prores --mic recorder.wav
python3 tools/render-multicam.py project edit.json frames --master --codec png
python3 tools/multicam_nle.py project edit.json timeline
```

The external track replaces camera audio. It must cover the whole edit.
Automatic matching uses camera 1 as reference. For a known fixed offset use
`--mic-offset 3.5` when the cue occurs 3.5 seconds later in the mic file.
A manual offset assumes equal rates. Automatic sync uses tempo compensation.
The renderer accepts FFmpeg-readable files, including WAV. It does not read
Mic Pro timecode or assemble split recordings.

The 4K master encodes shots up to 30 seconds long as ProRes 422 HQ. Allow
ample scratch space. `--resume` retains these in .render-cache and reuses
verified frame counts on another run with the same inputs and code. Resume
restarts the final encode. Delete that cache when finished. `--background`
prints a process ID and writes progress beside the output in a new .log file.
Keep the machine awake. The Mac launcher keeps it awake automatically.
H.264 and HEVC Main 10 support target Mbps. ProRes MOV uses PCM and PNG
exports a silent numbered directory. Output bit depth cannot recover detail
from lower-precision inputs.

The timeline tool creates aligned, full-length, reframed angles with cut
handles. Add `--master` for ProRes angles instead of review MP4s. Import
Camera-edit.fcpxml into Final Cut Pro or Camera-edit.xml into Premiere or
Resolve. The XML uses absolute media paths. Cuts remain editable. Reframing,
color and timing are baked into each angle. Application import still needs
verification.

## Experimental stitch diagnostics

Run `python3 tools/seam_residual.py clip.insv > residual.json` after building
the export seam_maps example. The trial uses neighboring disparity estimates
to warp one overlap strip, caps shifts at 1.2° and leaves weak regions alone.
It measures detail residual on the same frames used to estimate shifts.
This is an exploratory score, not independent validation. The production
stitch is unchanged. Check motion, temporal stability and the nadir separately.

### Validate before using a drift estimate

Run `python3 tools/validate_sync.py a.mp4 b.mp4 --lags 0 350 --edit aligned.json`
with files in render order and approximate lags in milliseconds. Use at least
28 shared seconds, preferably a minute with distinct common sounds throughout.
The fit uses nine two-second reference windows. Eight one-second reference
windows in the gaps check residuals. At least five matches must span half
the overlap and none may miss by more than 2 ms. The optional new edit
starts on camera one. Existing edits are never overwritten.

A 69-second controlled audio pair returned 350.036 ms and +208.10 ppm.
The eight validation windows dropped from 8.23 ms RMS with the fitted
intercept alone to 0.044 ms RMS with rate correction (0.125 ms worst).
This checks the estimator. The short real camera pairs lacked reliable
shared audio, so no universal X5/X6 clock correction follows from it.
