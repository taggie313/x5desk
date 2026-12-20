# Camera USB API • implementation guide

For the model-by-model results and limits, see the [X-series evidence matrix](x-series-evidence.md).

Original API scope as of 2026-12-14. X5Desk USB on Mac, X6 v1.4.165 configuration 37 and the X5 transport. See x5-11421.md for X5 differences and x6-protocol.md for the hardware evidence. See [X4 USB](x4-usb.md) for Windows v1.9.21 configuration 46. Phone transports remain unverified here. The offline index covers methods implemented in link, including some the X6 client excludes. A declared field alone proves no device support.

## Offline checks

Run `python3 tools/camera-api.py target/api` from the repository with
protoc on PATH. Then run `python3 tools/verify-camera-api.py target/api`
to validate the generated UCD2 examples and captured preview and highlight data.
Append `--protobuf` to decode and re-encode each nonempty protobuf request
using only the generated descriptor set. In the standalone kit the checker
defaults to its own directory. Neither check opens a camera.

For a new client start with the captured identity reply. Compare its
transaction ID, status, model and firmware before implementing any writes.
Use the framing examples only with the profile and lens constraints in
[preview telemetry](preview-telemetry.md). The examples do not form a
command sequence.

## From cable to a read-only session

1. Select Control with Android. X4, X5 and X6 can all use 2e1a:0002. Check product name, vendor interface 0, bulk OUT 01 and IN 81. Queue reads before sending. Keep one owner for USB, heartbeat, reassembly and pending calls.
2. Send empty type 5 immediately and every second. On X4 and X5 wait for the V1 sync marker. X6 uses UCD2 immediately. Treat 30 seconds without sync or traffic as a failed session. Never infer readiness from a successful USB write.
3. Send method 8 with unpacked keys 48 and 30. Require status 200, the matching transaction and expected model. Check firmware. Then read method 15 and require a present status. Only state 0 is idle. Read 8 for keys 40, 41 and 82 and compare with 66.
4. Locate configuration with 83 kind 3 and fetch /CONF. Choose Sphere01F or Fisheyes01F on this X6. Resolve support_attrs and dependencies against the active mode. Empty overrides win over defaults. Disable unknown combinations. Read the current profile with 10 before enabling edits.
5. On disconnect abandon pending calls and timers. Start with a fresh transaction ID and repeat discovery. A timeout after a shutter or lens command has an uncertain outcome. Reconcile with status, settings and file inventory before deciding what to do next.

## Framing

Integers below are little-endian. Accumulate partial USB transfers and split concatenated packets. Bound lengths before allocation. Reject malformed headers and bad checks. Keep transaction IDs independent of packet counters.

- X4 and X5 use V1 with u32 total bytes including padding, u8 type and u16 padding length. Append one pad byte if unpadded length is a multiple of 512. Sync hex 1100000006000073794e63654e64696e53. Busy hex 08000000b0000001.
- X6 uses ASCII UCD2, version 1, header size 12, type and rolling counter (one byte each), u32 payload size, payload and u32 check. No V1 padding or sync. Cap payload at 16 MiB as in this implementation. Start at 0xffffffff. XOR each header and payload byte into the low byte, then perform 32 MSB-first shifts, XORing 0x04c11db7 on each outgoing one bit. Keep 32 bits and append directly.
- For outgoing X6 USB packets on v1.4.165, start at 1, advance once per packet including heartbeats and tunnel traffic, and follow 255 with **1**. Never emit counter 0. Method 15 calls with zero timed out in live tests. The next transaction ID still increments normally. Keep the receiver independent of this sending rule.
- Type 4 payload starts with u16 method (reply uses status), u8 content (2 protobuf or 1 raw), u32 flags and two reserved zero bytes. Bit 31 marks the end, bit 30 identifies notifications, low 30 bits identify the transaction. Reassemble by direction and ID and use the final code. Handle notices asynchronously. Ignore stale replies. On non-200 preserve status and decode Error if possible.
- In camera-api.json each example is a standalone codec test at request ID 1 and packet counter 1. Never replay as a sequence. The identity pair is checked against a captured exchange. Other packets are generated from the local schema. Use the supplied .proto files or descriptor set for wire types, field presence, packed options and defaults.

## Control and evidence

A 200 acknowledges the request. Require echoed keys and fresh readback to claim a setting changed. Require advancing capture state and a new original to claim recording. Decode the original or inspect trailer metadata to claim an image effect. Check persistence separately after reconnect.

- Setting 40 selects Photo and 41 Video with method 7. Profile IDs for methods 9 and 10, submode IDs, and capture command enums are separate domains. For standard Video use video_mode 0, profile 7, RecordMode 1. A zero scalar may be omitted. Include the key and enclosing message. Missing keys are unknown.
- Lens writes to 82 can acknowledge without changing the sensor. Use 65 then 66 and setting 82. Front is 1, rear 2 and panoramic 3. Stop idle preview and rebuild the decoder across projection changes. During single-lens recording only use allowed recording_switch_lens entries. Send once and verify both indicators and uninterrupted capture time.
- Parameter 35 depends on lens. Single 4K30 Normal is 2, panoramic Normal 1 and I-Log 2. Dolby is 5 on tested profiles. Recheck 100 (exposure control), 21 (video exposure), 81 (angle), 70 (horizon) and 42 (low-light stabilization) after rate changes. For remaining time decode VideoTimesReply over the same bytes as ReadParamsReply, matching field 99 entries by volume. Field 41 can be stale.
- Standard Video uses methods 4 and 5 with mode in fields 1 and 2 respectively. Slow Motion also uses Normal after switching mode. Loop uses profile 17 and record mode 6. Field 29 controls retention. Timelapse, Interval and Starlapse use 22 and 23 with lapse modes 1, 2 and 5. Method 18 changes spacing in ms. See the desktop stop experiments for native duration failures.
- No X6 clock sync, deletion, formatting or favorite writes. Command 32 did not restart this camera despite acknowledgement. Keep speculative vendor definitions separate from the supported command set.

### X6 FreeFrame (v1.4.165, configuration 37)

Use Fisheyes01F VIDEO_SUPER with stitching off. All 30 profiles have
verified IDs. For idle changes, save parameters 31 and 33, use Dewarp
(33 = 13) to move between crops, set 31, then select a field of view
allowed for that profile. Send one parameter per write and verify each
readback. Restore the original rate before restoring the original FOV.
HEVC preview dimensions may change in place. Reconfigure the decoder
and display surfaces at the new keyframe with its parameter sets.

During recording (state 17), method 65 changed the saved view at 4K.
In these tests 25/30 fps showed timing gaps, while 50/60 fps had none.
At 6K, both reported lens indicators changed but the saved view did
not. Keep live switching disabled at 6K. Check the original MP4 trailer
field 44 for crop and 20 for nominal fps. See x6-protocol.md for the
paired recordings, measurement method and scope.


### X6 recording and accessory checks

- Read 31, 35 and 63 before changing HDR preference. The new Normal 360 Video cases are 4K30 (0) and 8K30 (167) on v1.4.165 configuration 37. Keep 8K50 (402) support. A false protobuf bool may be omitted from the payload, so include key 63 explicitly. Read back and restore the prior value.
- For exposure read 100, 21 and 46 together. Parameter 46 is the optional metering flag. Preserve absence even when its key is echoed. Do not infer Manual from false. On X6 single-lens standard Video 4K30 both lenses reported false in Manual and true after restoring Full Auto. Other automatic profiles returned false. This flag is independent of global 134. No metering writes are needed for inspection.
- Treat missing bitrate field 32 as unavailable even if echoed. Neither recording hints nor preview requests controlled the saved bitrate in testing.
- Read remote settings 49 and 50 independently of file metadata. LIST_ENTRIES metadata and trailer record 1 both include guard code 68 on tested X6 originals. Check model field 2 before interpreting the code. Native InstaFrame target selection remains unverified.
- For measurements, limitations and reproduction steps see [X6 bench results](x6-protocol.md#x6-bench-results-2026-12-13).

### X5 sensor shutter times

On X5 v1.14.21, read records 1, 4 and optionally 12. The Library displays
the median for the first nominal second of stream 4 clips. A missing
second sensor reading stays unavailable. See [X5 shutter measurements](x5-11421.md#recorded-shutter-times)
for alignment rules and USB validation.

### X6 sensor shutter times

For an unambiguous dual-track INSV, read trailer records 1, 4 and 12 via
READ_EXTRA with preview stopped. Each exposure sample has a little-endian
u64 timestamp in µs and an f64 duration in seconds. Align both records to
the first video frame. See [sensor shutter measurements](x6-protocol.md#reading-x6-per-sensor-shutter-times-2026-12-13)
for validation and limitations. Parameter 61 did not select independent
manual exposure on the tested X6.

## FreeFrame exposure

X6 FreeFrame landscape MegaView uses profile 16. Confirm
resolution 418 (6K25 Front), 417 (6K30 Front), or a 4K landscape rate on
either lens (48 for 25 fps, 24 for 30, 92 for 50 and 23 for 60).
Require FOV 14 and horizon 1. Field 100 selects Normal (1)
or Pro (2). While idle in Pro, write only field 21 as the complete
program, ISO and shutter triple. Use zero for each automatic axis.
Programs 0, 1, 2, 3 mean Auto, ISO priority, shutter priority and
Manual. Restore the saved Pro exposure before returning to Normal.
See [verified combinations and recordings](x6-protocol.md#front-freeframe-pro-exposure).
The capture program is independent of the selected color profile.

X5 MegaView on either lens also uses profile 16, resolution 24 (4K30)
or 48 (4K25), FOV 14
and horizon 1. Skip field 100. Use the same four programs on key 21.
Full Auto (5) remembers the manual axes even when actual shutter time
differs. See [X5 restoration and evidence](x5-11421.md#front-freeframe-exposure).

### Manual ISO and shutter choices

Filter the current configuration by program and frame rate. Zero
means automatic. For a fixed axis use one of the following values.

* ISO 100, 125, 160, 200, 250, 320, 400, 500, 640, 800, 1000, 1250,
  1600, 2000, 2500, 3200 or 6400.
* Shutter in seconds is 1 divided by 8000, 6400, 5000, 4000, 3200,
  2500, 2000, 1600, 1250, 1000, 800, 640, 500, 400, 320, 240,
  200, 160, 120, 100, 80, 60, 50, 40 or 30. Allow 25 at 4K25 and 6K25.
  Filter out denominators below the frame rate, including 40 at 50 fps
  and 50 at 60 fps.

The X5 returned the transmitted doubles. X6 returned the nearest
nanosecond at 1/240, 1/120, 1/60 and 1/30. For example, 1/60 reads
0.016666667. Match either the exact fraction or its nanosecond
representation. Require the ISO and program to match exactly.
Check the active shutter before increasing the frame rate.

**Recorded exception** — X6 read back 1/25 on either 4K25 lens and
Front 6K25. All three saved 33.333 ms in the first second. See
[recorded values by rate](x6-protocol.md#recorded-freeframe-shutter-at-the-frame-period). X5 reported 39.960 ms.
At 1/50 both lenses on both cameras reported 20 ms. See the
[paired verification procedure](paired-usb.md#verify-the-shutter-in-both-recordings).

Each supported 30 fps profile passed 84 individual changes, and
4K25 and 6K25 passed 86 each. Each X6 lens passed 80 at 4K50
and 78 at 4K60. Each ISO was checked in ISO priority and at 1/100 s
in Manual. Each shutter was checked in shutter priority and at ISO
400 in Manual. Other combinations remain untested outside the earlier
16-value matrix. Readback alone does not establish light integration
time at extreme settings.

### FreeFrame white balance, compensation and ISO ceiling

Read keys 7, 24 and 39 on profile 16 and check the returned keys.
On X6 select Pro first. Use one key per method 9 request and read
the profile back each time. A zero scalar disappears on the wire.
Keep the key and the empty params message. See `freeframe-ev-zero`.

| Key | Program | Values tested |
|---|---|---|
| 39 white balance | Auto, Manual or priority at 4K30 | 0 automatic or 2000–10000 K in 200 K steps |
| 7 compensation | Auto or priority at 4K30 | −4 to +4 EV in rounded thirds, encoded as tenths |
| 24 ISO ceiling | Auto | 0 automatic, 400, 800, 1600, 3200 |

At 4K30, programs 1 and 2 also support WB and EV on each lens.
Keep the fixed axis in key 21 and change just one tuning key.
On each body, ISO priority at 400 and shutter priority at 1/100 s
accepted WB 3200, 5000, 6400 K and zero, then −0.3, +0.3 and
zero EV on Front and Rear. Rear additionally accepted 2000 and
10000 K, ±1 and ±4 EV. Other menu values were tested in Auto.
The ISO ceiling stays limited to Auto. See
[priority previews](preview-telemetry.md#priority-programs).

On X6 reset with `freeframe-iso-limit-auto`. On X5 use key 24 for
positive ceilings only. Writing zero on key 24 acknowledges the request
but retains the prior limit. While already in Auto, send `freeframe-auto`
(key 21, empty video exposure triple) to clear it. Confirm zero on key
24 and compare the entire profile including WB and compensation.
Changing program can clear an X5 ceiling. Restore the saved program
before restoring a nonzero limit.

For key 7 the absolute wire values are 0, 3, 7, 10, 13, 17,
20, 23, 27, 30, 33, 37 and 40. Read the allowed choices from
the current mode before writing. The 2026-12-13 sweep covered
all 42 white balance choices in both Auto and Manual, all 25
compensation choices in Auto and the additional 3200 ceiling.
That full sweep covered both 4K30 lenses on both cameras and X6
Front 6K25 and 6K30. At 4K25 on both lenses, both cameras confirmed
automatic WB and 3200, 5000, 5600 and 6400 K in Auto and Manual,
−0.3, 0 and +0.3 EV in Auto, and a 400 ceiling followed by reset.
X6 also confirmed 800 and 1600. The same X6 subset passed
on each lens at 4K50 and 4K60. These are settings readbacks. See [preview measurements](preview-telemetry.md#visible-changes-in-the-preview)
for the subset checked against live pictures.

### Repeat the FreeFrame checks

Start idle in a supported FreeFrame profile above, in Auto (program 0,
Pro selected on X6). Use automatic white balance and ISO ceiling and
zero compensation. Close other USB clients. Replace x5 with x6 as needed.

```sh
cargo run -p cam --example freeframe_check -- x5
cargo run -p cam --example freeframe_check -- x5 --write
```

The first command reads the current profile and lists the controls
available through Capture. The second also sets 5600 K, −0.3 EV and
an ISO ceiling of 800 one at a time, re-reading the full returned profile
and restoring the starting value between tests. Neither command changes
mode or records media. If a session is interrupted or the profile changes
unexpectedly, inspect the last setting before resuming.

## Recording highlights

While recording, send method 60 once with the elapsed milliseconds
in Mark field 1, default instant kind 0 (field 2 omitted) and the tag
`com.insta360.keyTime.highlight` in field 3. Wait for the ack. After
stop and idle, use the saved URI in method 11 ReadExtra. Replace the
illustrative URI in `read-highlights`. Use kind 10 and include the same
empty nested gyro time range as the link client. The reply is raw bytes.

Read repeated blocks until the end. Each header is u8 kind and u32
little-endian item count. Kinds 1, 3, 4, 16 and 17 use 8 bytes per
item. Kinds 2 and 18 use 16. Check bounds before advancing. Stop on
an unknown kind because its size is unknown. Collect every kind-1
item as u64 little-endian microseconds, even across multiple blocks.
Subtract field 24 from record 1 to place each on the clip timeline.
Keep invalid or incomplete results distinct from a verified empty list.

The [two saved examples](highlight-examples.json) are from take 15.
X5 PureVideo used one block of two marks then six empty blocks. X6
Front FreeFrame used two blocks of one mark each. Both saved marks
four seconds apart despite field 1 values only one second apart.
The ack confirms receipt. Use actual saved timestamps for editing.
See [measured offsets](paired-usb.md#highlight-timing) before comparing
cameras. X5 and X6 choose different lead times.

## Single Photo timers

Use profile 6 and parameter 26 in seconds. Read the key list as well as
the value. With timer off the protobuf scalar can be absent. Keep the
enclosing parameters message and key 26 when requesting zero.

On the tested X5 360 PureShot, the USB client waits before TAKE_PHOTO.
With 5 configured, field 24 still landed about 0.77 seconds after the
command, similar to timer off. X5Desk applies the delay once before the
first request in a desktop sequence.

On X6 Single Photo, send TAKE_PHOTO immediately and let the camera run
its countdown. At 5 seconds in 360 mode the photo stamp landed 5.49 s
after the command. With 3 seconds on Front and Rear it landed 3.37 and
3.35 s afterwards. An empty URI is common. Wait for idle and a new file.
A sequence must account for the camera timer on each request. Cancelling
future requests cannot recall a shutter already sent.

In MCP, `capture_photo` returns the total configured delay as
`self_timer_s` and the part executed by the device as `camera_timer_s`.
Setting `self_timer: false` skips a host delay. On X6 Single Photo with
a nonzero camera countdown the request fails before the shutter command.
Turn off the timer explicitly first. If the response has a null URI,
check the library before retrying to avoid creating a second photo.

For [paired stills](paired-usb.md#paired-360-photos), disable both timers.
Clock comparisons alone cannot establish the exact exposure instant.

## Remaining capacity in MCP

Use `capture_status.remaining_photos` for the selected storage and
`remaining_photos_by_volume.internal` or `.sd` for individual X6 Single
Photo and Interval Photo estimates. An unavailable per-volume count is
null. The general counter can report zero while thousands of photos fit.
In a photo mode
parameter 41 may count images and does not contribute to
`remaining_video_s`. On X6 standard Video and FreeFrame, the selected volume's
field 99 estimate takes precedence over the general video estimate.
Read `remaining_video_s_by_volume.sd` and `.internal` independently.
A zero is a reported value. Null means there is no verified estimate
for that volume and mode. Do not add the estimates together or infer
which volume is selected from their order.

### Confirm units before decoding field 99

First read settings 40, 41 and 82 to identify the active photo mode,
video mode and lens. Require the other mode to be inactive (100). Query
only the matching photography profile. The same field 99 wire layout
carries different units. In active Single or Interval Photo, decode the
reply as both ReadParamsReply and PhotoCountsReply. In standard Video
or FreeFrame use VideoTimesReply instead. A key echo alone cannot tell
you the units. Discard estimates on a mode, lens, resolution, photo
format, HDR or storage change and refresh the settings together.

The X6 returned 14,122 in the SD entry when queried for **inactive**
photo profiles 6 and 3 while recording mode was Front FreeFrame 6K25.
That matched the active video time in seconds. Switching modes before
reading produced these image counts on 2026-12-13. All used PureShot
with photo HDR off. Counts are camera estimates for the space available
on that date.

| Active mode | Resolution ID | Internal images | SD images |
|---|---:|---:|---:|
| Front or Rear Single Photo | 26 | 6451 | 34148 |
| 360 Single Photo | 25 | 1142 | 6042 |
| 360 Interval Photo | 25 | 1142 | 6042 |
| 360 Interval Photo | 27 | 5115 | 27075 |

The capture worker agreed on initial load and periodic refresh in all
five cases. Returning to 25 restored 1142 and 6042. The general photo
counter remained zero. No shutter was triggered in these capacity tests.
To repeat the read-only worker check with space on both volumes and the
camera already in the desired mode, run the following.

```sh
X6_PHOTO_COUNTS=1 tools/camera-test --offline -p cam --lib real_x6_volume_times -- --nocapture
```

## 360 interval photos

The interval constants belong to different enums. Select PhotoMode 2,
read or write parameters in Profile 3, use LapseMode 2 for spacing
and start/stop, and observe CaptureState 3 while shooting. Verify idle
before changing settings and after stopping. For paired operation turn
both timers off and verify matching 5000 or 10000 ms spacing. Preserve the other
lapse options when writing. The 5 s setting gave gaps of 8–14 s in
these trials. Resolve all new INSP files after stop, since the stop
reply referenced just one image. Compare field 24 on each original.
See [native intervals](paired-usb.md#native-360-interval-photos) and
[computer-paced singles](paired-usb.md#computer-paced-single-photos).

On X5 v1.14.21 and X6 v1.4.165 with both lenses, PureShot (3) and
photo HDR off, write only Param 40. Read it back in the same profile.
The desktop worker tested high → low → high and verified the other
reported settings. Param 41 is a remaining capacity estimate that
changes with image size. Its observed values below depend on free
space and should never be sent back as part of a resolution change.

| Camera | Param 40 high → low | Saved pixels high → low | Param 41 high → low |
|---|---|---|---|
| X5 | 11 → 12 | 11904 × 5952 → 5888 × 2944 | 20894 → 58502 |
| X6 | 25 → 27 | 15520 × 7760 → 7776 × 3888 | 6070 → 27201 |

X5 configuration labels use 11968 × 5984 and 5952 × 2976. Use original
metadata for output dimensions. Consult the live configuration for
both options before switching.

## Streams and media

See [live preview telemetry](preview-telemetry.md) for byte layouts, per-frame shutter and ISO, and validation on both models.

Type 1 carries u8 kind and u64 millisecond timestamp before data. Video 0x20 uses Annex B (X6 HEVC, X5 H.264). Get the actual size from 8234 and wait for a keyframe. IMU 0x30 records contain i64 time and six f64 values (56 bytes). Exposure is 0x40. Treat unclassified data as opaque. Keep decoder pressure away from the USB reader. Measure local display latency with a monotonic clock.

Stop preview for X6 imports. Serialize transfers. Type 7 has u32 stream ID, u16 flags, u64 window then bytes. Open with 0x2d and 10 MiB window, wait for the peer before continuing with 0x0d. Send 0x08 updates after 2 MiB with cumulative bytes plus 10 MiB. Close with 0x02. Send HTTP/1.1 GET for the returned camera path with Host 127.0.0.1, Connection close and Range bytes=start-. For resume require 206 and a matching Content-Range before appending. Verify length and source identity. Volume 0 follows the camera, 2 is internal and 3 SD. Empty internal storage does not prove internal downloads work.

## Rebuild

Run `python3 tools/camera-api.py OUTPUT_DIR` in the development checkout with Python 3.9+ and protoc. Open camera-api.html offline. The optional Python Markdown package (tested with 3.9) adds formatted articles and section links during generation. Without it, the same articles appear as plain Markdown. A numeric search matches exact IDs across sections. Select Schema to restrict it to fields and enum values. Search for READ_SETTINGS, Param.35, RecordMode or a notification number. The separate protocol comparison includes unverified reference definitions. The recordings report and dated protocol notes document what was actually tested.

Required Notice: Copyright 2026 Andreas Monitzer (https://github.com/anlumo/x5desk)

## Two-host USB comparison

Run the same read-only sample on two separate hosts. Use one command per
host with the matching camera. Close other camera clients first.

```sh
cargo run --offline -p cam --example usb_shutters -- x5
cargo run --offline -p cam --example usb_shutters -- x6
```

Build before switching USB modes. Each process waits up to five minutes
for its own USB app interface, then checks identity, firmware eligibility,
capture state and sensor selection. The X5 can fall back to disk mode if a
client does not open promptly. Select Control with Android after the listener
starts. A disk-mode event by itself does not indicate a control session.

The sample uses up to four existing short dual-track originals among the
last 30 INSV paths in lexical order. No file names or serial numbers are
printed. No recording, mode change or clock sync is requested. A successful
run ends with an idle camera and unchanged mode and storage readings.
Verified on X5 v1.14.21 and X6 v1.4.165 with four originals per host.

See [paired USB recording and preview](paired-usb.md) for the two-host
coordinator, trim estimates, 4K30 results and InstaFrame packet layout.

### FreeFrame MP4 shutter times

Add `--freeframe` after `x5` or `x6` in the usb_shutters commands
above to read up to four FreeFrame samples among 30 recent MP4s.
The sample sorts on the camera date/time portion of the name. Library
details also support both local originals and explicit USB reads on
the active, unambiguous volume.

Require metadata stream 1, category 3 and square sensor dimensions
4608 on X5 or 3840 or 6016 on X6. Use sensor dimensions from field
19 even when the nominal crop in field 44 is rectangular. Decode
record 4 as repeated little-endian u64 timestamps in µs and f64
shutter durations in seconds. There is only one reading per frame.

Find a timestamp within 100 µs of field 24, then take one second of
samples at the rounded nominal frame rate (24, 25, 30, 50 or 60).
Require at least one second of footage, strictly increasing timestamps,
spacing within 10% of nominal and positive finite values within one
frame period plus 1%. Report the median in ms. Do not extrapolate it
to later lens changes or infer ISO from shutter duration.

On 2026-12-13, ten X5 and 32 X6 MP4s passed. Two downloaded originals
per model matched the USB readings. X5 reported zero frames in field
40. Some X5 samples preceded field 24 by hundreds of frames. Some
X6 clips had gaps later in the track. On X6 the original batch timed
out on files 8, 16, 24 and 32. After skipping host counter zero all
32 passed in a single session. Both cameras finished idle.

## Offline wireless reference · 2026.12.19

After generating the API files, build the simulator with
`cargo build -p link --example virtual_camera`, then run
`python3 tools/protocol-explorer.py target/api`. Open
`target/api/explorer.html` locally. The Wireless tab searches by name,
number, model or observation. It separates Windows X4 observations from
reference fields and unconfirmed wake trials. The Methods tab reports
USB evidence. The simulator exchanges are synthetic.

Update the version in `tools/wireless-evidence.json` when changing the
wireless records. For the explorer regression suite use
`target/offline-explorer` as the output directory for both generators,
then run `python3 -m unittest tools/test_explorer.py`.
