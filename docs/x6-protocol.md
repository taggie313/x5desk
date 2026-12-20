# Insta360 X6: what is known so far

Measured on one X6 (USB `bcdDevice` 0x0601) from macOS on 2026-12-11 with `tools/x6probe`. This is what the camera
was seen to do, not a specification; anything marked *guess* has not been confirmed.

## USB

| Mode | VID:PID | Interface 0 | Notes |
|---|---|---|---|
| U-disk | `2e1a:100a` | mass storage (08/06/50) | two LUNs: internal storage and the SD card, both exFAT, `DCIM/Camera01` as on the X5 |
| Android App | `2e1a:0002` | vendor (ff/ff/00) | bulk OUT `0x01`, bulk IN `0x81` (1024), interrupt IN `0x82` (8 bytes, interval 9) |

Compared with the X5:

- The X5 is `070a:4027` as a disk. The X6's `2e1a:100a` maps to `Plug::X6Disk` even before the volumes mount.
- Both cameras use `2e1a:0002` in app mode. The captured product string `Insta360 X6` identifies `Plug::X6App`
  and keeps it out of the X5 session opener. If the OS withholds the product string the existing X5 fallback
  still applies. The app-mode PID alone cannot distinguish the cameras.
- In app mode macOS has already set configuration 1 (it leaves the X5's unconfigured).
- Interrupt IN `0x82` sends 8-byte words about every 200 ms (alternating with empty reads), even before the host
  sends anything: `ff 00 00 00 00 00 00 00`, then `ff 00 ff ff 00 00 00 00`, then steadily `ff 00 ff ff 00 00 01 00`.
  Meaning unknown.

## Bulk framing: `UCD2`

As of 2026-12-20, `link::io::framing` selects framing at session open. The same host counter covers
heartbeats, requests, fragments and USB tunnel traffic. The read-only `--x6-status --watch` client checks
identity and requires a capture status. A protocol desync restarts discovery. A missing field or wrong
identity ends watch mode. The desktop session and this diagnostic must take turns using the camera.


The X5's version-1 framing (`syNceNdinS` sync) gets no session. The X6 frames everything as:

```
offset  size  field
0       4     magic "UCD2"
4       1     version, 1
5       1     header length, 0x0c (12)
6       1     type
7       1     counter, use 1 through 255 for host sends
8       4     payload length n, u32 LE
12      n     payload
12+n    4     trailing check
```

**Check, verified 2026-12-11.** Initialise a 32-bit register to `0xffffffff`. For every byte in the 12-byte header
and the payload, XOR the byte into the **low** eight bits, then run 32 MSB-first CRC shifts with polynomial
`0x04c11db7`. This is equivalent to feeding each byte as a big-endian word `00 00 00 xx`. No final XOR.
Append the result little-endian. This supersedes the earlier heartbeat-only fit. The position of the varying ID
bytes in repeated posture messages revealed the 32-bit stride. The same rule reproduces the card, posture,
heartbeat and settings packets, including the response from firmware v1.4.165.

### Host packet counter rollover

On 2026-12-13, outgoing packet byte 7 equal to zero coincided with
both method 15 timeouts in 540 reads. The affected reads were 251 and
495 because heartbeats and setup share that counter. Forcing zero
after 13 instead of 255 reproduced three timeouts on three trials.
Skipping zero yielded 1,060 successful status reads across four
rollovers. Firmware v1.4.165, one X6. This does not establish whether
a write with counter zero could take effect despite a missing reply.

Start a fresh connection with host counter 1. After 255 use 1. Include
heartbeat, command and tunnel packets. The 30-bit transaction ID and
incoming sequence are independent. Preserve the raw decoder's ability
to parse any counter. X5 V1 framing stays unchanged.

With an idle X6 as the only USB app-mode device, repeat the read-only
test using `X6_ROLLOVER=1 cargo test -p link --lib real_x6_rollover`.

**Notifications.** On 2026-12-11, sending a heartbeat as soon as the X6 appeared in Control with Android mode
yielded two complete type-04 packets. Both fit the X5's nine-byte message prefix (`crates/link/src/wire.rs`):
little-endian method, content type 2, little-endian ID with direction and end bits set, two zero bytes.
The method names below are from the X5 mapping. The meanings of individual protobuf fields on X6 are unverified.

| Counter | Payload bytes | Method | Protobuf body | Trailer bytes |
|---|---|---|---|---|
| 5 | 13 | 8198 (card) | `08 00 10 03` | `f6 b8 b0 42` |
| 6 | 11 | 8219 (posture) | `08 03` | `a2 81 c5 b9` |

Complete test vectors are in `crates/link/src/ucd2.rs`, shared with the probe. The two counters are consecutive despite intervening
heartbeats, consistent with independent sequences. The earlier partial 31-byte capture starts with method 8195
(battery) under this interpretation.

## Behaviour

- With nothing sent, bulk IN stays silent.
- On a responsive connection a bulk write starts a heartbeat stream: one type-05 packet a second, its counter restarting at 1 on each new
  connection (the first packet read may be one left over from the previous connection). The X5's 7-byte heartbeat,
  its SYNC and random bytes all start it.
- A host heartbeat with a correct check (type 05, nonzero counter, no payload) gets one type-05 reply about 10 ms later,
  on top of the camera's own once-a-second ticks. Echoing the camera's packets back makes a ping-pong at about
  8 ms per round trip.
- Packets with a wrong check, and non-`UCD2` bytes, get no reply of their own.
- On one connection, passive listening followed by heartbeat writes produced interrupt status but no bulk replies
  across four runs. Reconnecting and sending a heartbeat immediately worked. The cause is unknown. The probe's
  `hb` mode now sends immediately, then once per second.

## USB control session

Tested on macOS with one X6 reporting v1.4.165 on 2026-12-11. On a connection already responding to heartbeats,
the first type-04 read returned status 200. No X5 sync marker or separate authorisation exchange was needed.
The app opens only a device identified as X6 app mode, sends a heartbeat immediately and once per second, then
requires a matched model read before reporting a connection. A queued heartbeat by itself proves nothing.

Type 04 uses the same nine-byte prefix as above. For a single request the 30-bit ID has bit 31 set and bit 30
clear. The response replaces the method with a status (200 for success) and echoes the ID. The envelope counter
can differ. A random starting request ID reduces the chance of accepting a stale reply on reopen.

| Method | Request | Verified reply |
|---|---|---|
| 8, read settings | unpacked keys 48 and 30 (`08 30 08 1e`) | model and firmware |
| 8, read settings | keys 11 and 20 | battery and storage |
| 15, capture status | empty protobuf | idle |
| 1, 2 | start preview with the existing StartPreview request, stop with an empty body | live parameters and stream, clean stop |
| 7, write settings | key 41 for normal video or 40 for single photo, each with an empty Settings message (value 0) | mode read back after each switch |
| 4, 5 | normal recording, start `08 01`, stop `10 01` | capture state and saved .insv file URI |
| 83, 10 | locate configuration and read parameters | /CONF version 37, Sphere01F and Fisheyes01F |
| 13, 38, 201 | list files, metadata and favourites | Camera and SD returned identical lists with this card |
| 11 | read trailer record 2 or 10 | NV12 thumbnail or saved highlight |
| 9 | Photo Single white balance | Auto → 5000 K → Auto, both read back |
| 3 | 360 Single Photo, PureShot | empty success reply followed by a new .insp in the album |
| 60 | highlight during normal recording and Front FreeFrame 418 | [record 10 can repeat kind 1](camera-api.md#recording-highlights) |

The Camera screen uses `Camera::x6_usb` and skips clock sync.

### Additional live checks on 2026-12-12

On v1.4.165, /CONF 37, the following 360 modes switched, reported an active capture,
saved media and returned to idle. The starting mode was Single Photo.

| Mode | Settings key and value | Start and stop | Observed output |
|---|---|---|---|
| Interval | 40 = 2 | Lapse 2 | INSP |
| Starlapse | 40 = 7 | Lapse 5 | MP4 and companions |
| Timelapse | 41 = 2 | Lapse 1 | INSV and LRV |
| TimeShift | 41 = 4 | Recording 4 | INSV and LRV |
| PureVideo | 41 = 11 | Recording 11 | INSV and LRV |
| Bullet Time | 41 = 1 | Recording 2 | INSV and LRV |
| Loop Recording | 41 = 6 | Recording 6 | INSV and LRV |
| Road Mode (Dashcam) | 41 = 14 | Recording 12 | INSV and LRV |
| Slow Motion | 41 = 9 | Recording 1 | INSV, 200 fps on both lens streams |

Slow Motion uses `VIDEO_SLOW_MOTION` in /CONF and `VIDEO_SLOWMO` on the wire. The normal
record command in this mode produced capture state 22 and 1,061 frames per lens over 5.305 s.
The stop URI arrived before idle. Profile 21 returned resolution 410 for 200 fps. Settings 348 (120 fps), 250 (100 fps) and 5000 K read back and restored. Only the 200 fps capture has been measured.

One short Loop Recording stop timed out with recording still active. A second stop recovered
the clip. The worker retries once only for an X6 loop timeout with a fresh Loop Recording
state and advancing elapsed time. A 12-second test stopped normally.

White balance (Auto → 5000 K → Auto) and timer (5 → 3 → 5 s) read back in Single Photo,
Interval and Starlapse. White balance also read back in Video, PureVideo and Bullet Time.
One PureVideo restore timed out and needed a new session to restore Auto. A subsequent
preset test completed all nine changes and restorations. The additional verified parameters are listed below.

### USB imports

Type 7 uses the X5 tunnel's 14-byte payload header inside UCD2. All packet types share a host counter.
Strip the X5 padding before wrapping. One observed HTTP packet carried 0x297791 bytes across multiple
1 MiB USB reads. The first read after an interrupted session may begin mid-packet. The X6 returned
274,547 bytes of JSON and an 87,814,558-byte test recording over the tunnel. Use one connection per
X6 download. Type 4 trailer records have content type 1 (raw), with the same request ID as protobuf
replies. A video thumbnail decoded as 1280 × 640 NV12.

### Preview and capture

Type 01 stream packets contain a kind byte, a little-endian 64-bit timestamp in ms and data. Kind 0x20 is
Annex-B HEVC with VPS/SPS/PPS in band. Kind 0x30 contains 56-byte IMU samples. The X6 also sent 0x40 and 0x84.
Notification 8234 reported 2048 × 1024, crop 7680 on a 7744 calibration side. Setting 170 provided v6 calibration.
On macOS the GPU viewer showed about 23 fps in single photo mode and 30 fps in normal video. The preview kept
running across both switches. A four-second recording returned a file URI and the camera returned to idle.
The test restored Single Photo. In a second seven-second run with guides, histogram,
waveform and zebras enabled, 157 pictures were shown at 22.4 fps, with five decoded
pictures dropped and no packets lost. One multi-file transfer timed out. Reopening USB
per file worked for the capture checks. The Interval INSP stitched and exported at
15,520 × 7,760. The Starlapse MP4 reported 7,680 × 3,840 at 30 fps.

### Local USB preview check

Select Control with Android, close other camera clients and leave the X6 idle.
Run from the workspace root with FFplay installed.

```sh
cargo run --locked -q -p link --example x6_preview -- 30 |
  ffplay -autoexit -an -framedrop -flags low_delay -probesize 512k -analyzeduration 300000 -f hevc -i pipe:0
```

This shows the camera's raw HEVC preview without stitching, audio or recording.
The duration is 3–300 seconds including startup. Close the viewer to end early.
The sender bounds the queue to 16 packets and stops on backpressure. It checks
capture state before and after preview. Keep diagnostics on stderr separate from
the video pipe. On an X6 running v1.4.165, notification 8234 reported 1920 × 960
at 30 fps. The first packet arrived in 0.58 s and 223 distinct frames decoded
during an eight-second check. Read the actual stream dimensions on each start.

### Hardware checks

Close other clients, select Control with Android on the X6 and run these separately from the workspace root.

```sh
X6_CONF=1 cargo test -p link --lib real_x6_conf -- --nocapture
X6_USB=1 cargo test -p link --lib x6::real_x6 -- --nocapture
X6_PREVIEW=1 X5_CAMERA_SECS=3 cargo test -p app --bin x5desk capture::tests::real_camera -- --nocapture
```

The last test starts and stops preview. With the camera idle in dual-lens single photo mode, adding
`X6_SWITCH=1` also switches to normal video and back. Adding `X6_RECORD=1` **records a short clip, adds a highlight and leaves the clip on the card**. It attempts to restore the original mode after stopping. Run only with permission to record.

`X6_PHOTO=1 cargo test -p link --lib real_x6_photo -- --nocapture` requires 360 Single Photo,
PureShot and Auto white balance. It changes white balance to 5000 K, restores Auto and **takes a photo**.
`XDESK_MODES=X6 cargo test -p cam --lib real_mode_roundtrip -- --nocapture` changes modes without
shooting and restores normal video or single photo after each switch. The X5 variant checks twelve 360 modes and also accepts PureVideo as its starting mode.

## Not known yet

- Behaviour on other firmware, startup timing on a cold plug, and the meaning of interrupt endpoint `0x82`.
- Other parameter changes and separate internal storage selection over USB.

## The probe

`tools/x6probe` (standalone, not part of the workspace): `cargo run -- <mode> [secs=n] [raw=<hex>]…` from that
folder, modes `listen`, `x5`, `echo`, `echo-seq`, `hb`; it prints interrupts, outgoing packets and up to 512 bytes per bulk read.
`cargo test` checks captured heartbeats and the notification layout.

## Offline mode check

Run `cargo run -p cam --example x6_modes -- target/x6-conf.json` with a saved X6
configuration. This compares the advertised modes in Sphere01F and Fisheyes01F with the desktop's
verified lists and the USB command filter. It opens no device.

All 11 advertised 360 modes on configuration 37 have verified switches and shutters.
Single Photo supports PureShot and PureShot RAW.

## Single-lens checks on v1.4.165, configuration 37, 2026-12-12

### Active sensor selection

The X6 switches lenses in Control with Android over USB. The vendor documents
[SetActiveSensor](https://insta360develop.github.io/Insta360-Developer_Docs/en/x/desktop/camera/#switch-the-active-lens-setactivesensor)
and Android's [CameraCapture.lensType](https://insta360develop.github.io/Insta360-Developer_Docs/en/x/android/camera-api/).
The command numbers and field layout were identified from
[lib-one-proto 0.1.4](https://pypi.org/project/lib-one-proto/0.1.4/) and verified on hardware.

- Method 65 selects the sensor. Protobuf field 1 is 1 for Front (screen side),
  2 for Rear or 3 for Both. Method 66 takes an empty body and returns the sensor in field 1.
- Setting 82 provides a second readback. Ordinary writes to 82 acknowledged
  without switching, including combined writes with Video mode, during preview
  and while recording. Leave these writes blocked.
- In idle Single Photo and standard Video, selecting a single lens from Both can
  first restore the last single lens. Confirm both indicators, the shooting mode
  and idle status before selecting the target again. Never toggle blindly.
- Stop preview before switching while idle. A new decoder and fresh calibration are needed
  across single-lens and panoramic streams. The first preview start may return
  status 500 immediately after switching in Video. Retry preview once after a delay.

#### Front and rear during recording

On X6 v1.4.165, check the single-lens profile's `recording_switch_lens` list
in `/CONF` 37 for the current resolution. The initial verified subset was
3840 × 2160 at 24/25/30/50/60 fps in Video and PureVideo, and the same
rates except 24 in Loop Recording. The explicit empty 5K lists disable the
feature regardless of the default entry. Keep preview
and recording running. Send method 65 once, even if the reply times out.
Verify both lens indicators, unchanged capture mode and state, and a
nondecreasing elapsed time. Never retry the switch by stopping the clip.

At 30 fps in each mode a rear → front → rear test with preview produced one main MP4
plus a proxy. Full decoding showed two distinct viewpoint cuts. Video timestamp
spacing peaked at 66.73 ms (normally 33.37 ms). Audio timestamps remained
21.33 ms apart. Standard Video also passed with preview off. These short tests
did not cross a loop segment boundary. Additional standard Video clips had
maximum video timestamp steps of 83.33, 80, 160 and 183.52 ms at 24, 25,
50 and 60 fps respectively. PureVideo retained 20 and 16.68 ms steps at
50 and 60 fps. These are measurements of single clips, not timing guarantees.

To repeat the app test, start in idle rear Single Photo with the video profile
already set to a supported 4K rate. This writes a clip to the card. Substitute `VIDEO_PURE`
or `VIDEO_LOOPRECORDING` for `VIDEO_NORMAL` to test the other modes.

```sh
X6_PREVIEW=1 X6_RECORD_LENS=VIDEO_NORMAL X5_CAMERA_SECS=4 tools/camera-test -p app --bin x5desk -- capture::tests::real_camera --exact --nocapture
```

#### Paired timing checks and FreeFrame (2026-12-12)

These X6 v1.4.165 recordings used USB control, SD storage, stitching off
and no preview. Each control kept Rear selected. Switched clips started
on Rear, changed to Front, then returned to Rear. All frames decoded.
The Video menu profile was 3840 × 2160 but these files encoded portrait
pixels. Use the profile ID for control and the actual stream for playback.

| Mode | ID | Encoded pixels | Frames (control / switched) | Max video step ms (control / switched) | Switched gaps |
| --- | ---: | --- | --- | --- | ---: |
| Video | 23 | 2160 × 3840 | 1067 / 1107 | 16.684 / 16.684 | 0 |
| Video | 24 | 2160 × 3840 | 532 / 553 | 33.367 / 66.734 | 3 |
| PureVideo | 23 | 3840 × 2160 | 1065 / 1085 | 16.684 / 16.684 | 0 |
| FreeFrame | 24 | 3840 × 3840 | — / 528 | — / 66.734 | 2 |

Audio steps peaked at 21.334 ms. Video 30 fps cuts at 6.406 and 13.347 s
preceded gaps starting at 6.707, 13.480 and 13.714 s. FreeFrame cuts at
6.139 and 12.713 s preceded gaps at 6.373 and 13.046 s. Gaps exceed 1.5
times the median presentation interval. A clean 60 fps sample does not
rule out the longer gaps seen previously. Run `python3 tools/check-lens-cuts.py
--control baseline.mp4` for an unswitched file and omit `--control` for
a two-cut file. The tool returns nonzero for gaps or failed validation.

FreeFrame (`VIDEO_SUPER`, state 17) omits `recording_switch_lens` in
configuration 37. Method 65 worked on the tested 4K30 profile. The app
requires a confirmed supported rate, at least three seconds of recording and
the firmware above. An explicit denial still wins. Repeat with
`X6_RECORD_LENS=VIDEO_SUPER` in the preview command above. The live
preview test saved 419 frames with cuts at 5.906 and 10.644 s. Both cuts
had a 66.73 ms video interval starting 0.334 s later. Audio stayed
continuous. The worker verified both switches and stopped normally.

In a separate 4K30 standard Video run, TAKE_PHOTO with PureShot (format
3) returned an empty photo and only the MP4 and proxy appeared. The
X5 Plain request was refused locally before transmission. No X6 still
button is enabled by these results.

#### FreeFrame rate and field of view checks

The first 13 mapped Fisheyes01F VIDEO_SUPER rates support visible
in-recording lens changes on configuration 37, v1.4.165, stitching off.
Additional rates tested below can have different switching behavior.
Each pair below used a stationary Rear control and a Rear → Front → Rear
clip without preview. All 26 originals were 3840 × 3840, 10-bit and
decoded completely (14,185 frames). The selected crop is separate from
the encoded dimensions. The FOV column identifies the recording setup.

| ID | Profile | FOV | Control frames | Cut clip frames | Control max ms | Cut clip max ms | Gaps |
| ---: | --- | --- | ---: | ---: | ---: | ---: | ---: |
| 48 | 3840_2160_25 | MaxView | 346 | 348 | 40.0 | 80.0 | 2 |
| 24 | 3840_2160_30 | MaxView | 411 | 418 | 33.367 | 66.734 | 2 |
| 92 | 3840_2160_50 | MaxView | 683 | 708 | 20.0 | 20.0 | 0 |
| 23 | 3840_2160_60 | MaxView | 821 | 847 | 16.684 | 16.684 | 0 |
| 125 | 2160_3840_25 | MaxView | 344 | 348 | 40.0 | 80.0 | 2 |
| 124 | 2160_3840_30 | MaxView | 412 | 416 | 33.367 | 66.733 | 2 |
| 123 | 2160_3840_50 | MaxView | 685 | 706 | 20.0 | 20.0 | 0 |
| 122 | 2160_3840_60 | MaxView | 829 | 847 | 16.684 | 16.684 | 0 |
| 204 | 3840_2880_25 | Ultrawide | 390 | 392 | 40.0 | 80.0 | 2 |
| 203 | 3840_2880_30 | Ultrawide | 470 | 474 | 33.367 | 66.733 | 3 |
| 166 | 3840_3840_25 | Ultrawide | 389 | 393 | 40.0 | 80.0 | 2 |
| 167 | 3840_3840_30 | Ultrawide | 465 | 474 | 33.367 | 66.734 | 3 |
| 402 | 3840_3840_50 | Ultrawide | 776 | 793 | 20.0 | 20.0 | 0 |

No control clip had a video gap. There were 18 gaps across the eight
25/30 fps switched clips. All five 50/60 fps switched clips passed the
same timing check. Audio intervals peaked at 21.334 ms. This is one pair
per profile. It does not establish a guaranteed gap-free rate.

Use a single parameter per write. Select Ultrawide (33 = 2) before
changing resolution (31) to 4:3 or square. Return to 3840_2160_30
(31 = 24) before restoring MaxView (33 = 10). The camera retained
MaxView after accepting 203, 167 or 402, then failed to produce a
recording. Ultrawide worked. Check the target rate's `fov_type` list
against the current setting before offering it. The initial preview test
checked these 13 readbacks with Ultrawide active.

For the rate and FOV test alone, start idle in single-lens FreeFrame
with stitching off. The test uses Dewarp across all 30 profiles,
exercises the available FOV choices at landscape 4K30, then restores
the initial rate and FOV. It checks for new frames after each change
and reads both restored fields together. Run separately from the
recording test to avoid changing the starting setup for that test.

    X6_PREVIEW=1 X6_FREEFRAME_RATES=1 X5_CAMERA_SECS=4 tools/camera-test -p app --bin x5desk -- capture::tests::real_camera --exact --nocapture

The final live run on v1.4.165 confirmed all 30 rates and all six
landscape 4K30 FOV values, then restored Front 6K25 MegaView. A fresh
USB session verified 31 = 418 and 33 = 14. A previous rapid change to
MaxView left Dewarp selected. The test now waits for the matching
command response, ten new displayed frames and at least one second
before the next change. This is a test interval, not a firmware limit.
A new HEVC sequence header on a keyframe can resize the preview without
a reconnect. Replace the decoder and its display bindings together.

Allow the camera to finish saving after Stop returns
a path. On X6 FreeFrame and Loop Recording, the worker retries a timed-out
Stop once only if a new capture status still shows the expected recording
state and the elapsed time has increased.

#### Mapping FreeFrame menu selections over USB

Select a known crop and frame rate on the X6 before connecting in Control
with Android. With the camera idle on v1.4.165, use a fresh output path.

    cargo run -p link --example x6_snapshot -- sample.bin --freeframe

The example checks the active sensor and mode before and after reading
VIDEO_SUPER. It requires parameter 31 in both the full response and a
second targeted read, with matching values. The file contains the first
raw response. Keep it private. Omitting --freeframe selects standard Video.

On 2026-12-12, the camera reported the following additional menu selections.
Configuration 37 lists MegaView only for the landscape 16:9 crop among
the 6K choices. The 6K30 selection returned MegaView (field 33 = 14).
On Front, idle USB writes of parameter 31 alone returned 418 → 417 → 418.
Each rate was read back twice with MegaView and field 35 = 1 unchanged.
At 6K25, parameter 33 also round-tripped through MegaView (14),
Ultrawide (2), Dewarp (13), Linear (1) and back to MegaView.
Desktop rate selection checks the camera's FOV list for each target.
The app checks eligibility for recording switches separately.

| ID | Menu profile | Field 33 |
| ---: | --- | ---: |
| 417 | 6016_3384_30 | 14 |
| 418 | 6016_3384_25 | 14 |

#### 6K landscape recording results (2026-12-12)

In FreeFrame, both 16:9 profiles encoded 6016 × 6016 10-bit video.
Each control stayed on Front. The second clip requested Front → Rear →
Front with MegaView. Both lens indicators followed both commands and
capture state remained 17. All four files decoded completely, but neither
6K recording showed the requested changes. Grayscale frame correlations
between 2 s and 8 s exceeded 0.999 in both clips. The longest audio
interval was 21.334 ms.

| ID | Nominal fps | Control frames | Switch attempt frames | Max video interval, both clips | Visible changes |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 418 | 25 | 401 | 407 | 40.000 ms | 0 |
| 417 | 30 | 483 | 485 | 33.367 ms | 0 |

A matching Front → Rear → Front 4K25 MegaView run (48) showed both
changes at 6.08 and 11.32 s. Two 80 ms intervals started at 6.44 and
11.72 s. It decoded 405 frames. The camera returned to idle Front 6K25
MegaView. Keep 417 and 418 available for idle selection and block
recording switches. Do not infer a recorded switch from a successful
method 65 response or sensor readback.

#### Completing the FreeFrame rate map (2026-12-12)

All 30 entries in Fisheyes01F VIDEO_SUPER on configuration 37 have
wire IDs. The remaining 15 below were verified on Front, starting idle
at 6K25 MegaView. Each case set Dewarp (33 = 13), wrote the requested
ID (31), checked the readback, recorded a short control and downloaded
the new original. Each run restored 418 before restoring 14. An accepted
write can leave 31 unchanged. Treat that as an unsuccessful selection.

| ID | Selected profile | Encoded square side | Control frames |
| ---: | --- | ---: | ---: |
| 393 | 3840_2880_60 | 3840 | 284 |
| 394 | 3840_2880_50 | 3840 | 239 |
| 397 | 2880_3840_60 | 3840 | 283 |
| 398 | 2880_3840_50 | 3840 | 239 |
| 399 | 2880_3840_30 | 3840 | 144 |
| 400 | 2880_3840_25 | 3840 | 122 |
| 401 | 3840_3840_60 | 3840 | 282 |
| 413 | 6016_4512_30 | 6016 | 144 |
| 414 | 6016_4512_25 | 6016 | 121 |
| 421 | 4512_6016_30 | 6016 | 146 |
| 422 | 4512_6016_25 | 6016 | 121 |
| 425 | 3384_6016_30 | 6016 | 145 |
| 426 | 3384_6016_25 | 6016 | 123 |
| 429 | 6016_6016_30 | 6016 | 144 |
| 430 | 6016_6016_25 | 6016 | 121 |

FreeFrame MP4s carry the selected width and height in the metadata record
of the Insta360 trailer (field 44, subfields 1 and 2). Field 20 gives the
nominal rate. The MP4 track and field 19 describe the square encoded image.
This distinction lets a USB client verify a crop without changing settings
on the camera display. For an independent check use the original MP4.

    cargo run --offline -p media --example x6_freeframe -- CLIP.mp4

The example prints the profile, encoded size and frame count in argument
order. It checks metadata against the MP4 track. Use a full decode and
a stationary scene with distinct lens views to check recording switches.

#### Recording switches across all 30 profiles

For each of the last 15 rates, a second clip used Front → Rear → Front
at Dewarp. The controls above were shorter than the switch attempts.
Every control decoded with no video timing gaps. The table below gives
the second clip for each ID. The 425 attempt was repeated because of
motion late in the clip. The table uses the stationary repeat.

| ID | Frames | Visible changes | Max video ms | Gaps |
| ---: | ---: | ---: | ---: | ---: |
| 393 | 813 | 2 | 16.684 | 0 |
| 394 | 678 | 2 | 20.000 | 0 |
| 397 | 820 | 2 | 16.684 | 0 |
| 398 | 674 | 2 | 20.000 | 0 |
| 399 | 403 | 2 | 66.734 | 3 |
| 400 | 338 | 2 | 80.000 | 2 |
| 401 | 810 | 2 | 16.684 | 0 |
| 413 | 405 | 0 | 33.367 | 0 |
| 414 | 339 | 0 | 40.000 | 0 |
| 421 | 406 | 0 | 33.367 | 0 |
| 422 | 340 | 0 | 40.000 | 0 |
| 425 | 405 | 0 | 33.367 | 0 |
| 426 | 340 | 0 | 40.000 | 0 |
| 429 | 405 | 0 | 33.367 | 0 |
| 430 | 340 | 0 | 40.000 | 0 |

Across the 13 initial pairs, two landscape 6K pairs and these 15 pairs,
60 clips decoded to 26,135 frames. The separate 4K25 comparison and
superseded 425 attempt are excluded. All 20 4K profiles showed both
changes. Ten 50/60 fps switch attempts had no video gaps, while all
ten 25/30 fps attempts had gaps (23 intervals over 1.5 times the median
frame interval). This is one run per profile. None of the ten 6K clips
showed the requested changes, even though both sensor indicators tracked
the commands. Allow 4K cuts only, subject to firmware, configuration,
FOV, capture state and any explicit camera denial.

#### Single-lens capture coverage

Front and Rear saved files in the five common single-lens modes. InstaFrame
reported Front. Nine Front setting changes were read back and restored on the
same camera. The table includes the resolutions observed in the original rear run.

| Mode | Lens reported | File observed | Verified adjustable settings |
| --- | --- | --- | --- |
| Single Photo | Front, Rear | 6528 × 6528 JPEG, RAW adds DNG | Timer, PureShot or PureShot RAW, HDR off/on, EV, ISO limit |
| Video | Front, Rear | 3840 × 2160 MP4 | 24/25/30/50/60 fps, EV, ISO limit |
| PureVideo | Front, Rear | 3840 × 2160 MP4 | White balance |
| Loop Recording | Front, Rear | 3840 × 2160 MP4 | — |
| FreeFrame | Front, Rear | 3840 × 3840 MP4, also 6016 × 6016 on Front | — |
| InstaFrame | Front | 3840 × 2160 MP4 | — |

Rear Single Photo preview reported 1280 × 1280 at 23 fps. Its v6 calibration
is for one lens. Display the entire decoded frame directly. The live preview
continued through a switch to Video and back to Photo.

The initial five downloaded video samples were 10-bit at 30000/1001 fps.
For rear standard Video, parameter 31 values 49, 48, 24, 92 and 23 map to
3840 × 2160 at 24, 25, 30000/1001, 50 and 60000/1001 fps respectively.
Downloaded files confirmed the rates. Changes are available only from those
profiles so the original setting can be restored. Rear Photo parameter 77
read back ON (1) with PureShot and PureShot RAW. Both saved 6528 × 6528 JPEGs,
and the RAW capture also saved a DNG. The camera returned to PureShot with HDR off. These are
observations of the selected profiles. A stop URI can precede idle by several seconds.
During Loop Recording a status request timed out after stop, but the MP4 was complete.
Poll status again before the next action. Photo and Video stayed in FULL_AUTO
after AUTO requests. Their white balance list was restricted to 0 in FULL_AUTO.
Camera options display advertised choices. An asterisk means a dependency was
unavailable and the panel shows the combined choices across configurations.

### Repeating the checks

Use `tools/camera-test` to keep the Mac display awake while Cargo runs. Use one camera
client at a time. The shutter command records real media and leaves it on the card.
The controls command changes and restores settings. Check the log for each readback.

```sh
X6_SHUTTERS=VIDEO_SLOW_MOTION,PHOTO_INTERVAL tools/camera-test -p cam --lib real_x6_shutters -- --nocapture
X6_CONTROL_CHECK=PHOTO_SINGLE,PHOTO_INTERVAL,PHOTO_STARLAPSE,VIDEO_NORMAL,VIDEO_PURE,VIDEO_BULLETTIME tools/camera-test -p cam --lib real_x6_controls -- --nocapture
```

For single-lens tests start in rear Single Photo with PureShot and HDR off.
The lens test changes sensors six times while verifying fresh preview frames.
Use `X6_LENSES=video` instead of `1` to repeat in standard Video and return to Photo.
The Front control test switches to Front for the settings checks and returns to Rear.

```sh
X6_PREVIEW=1 X6_LENSES=1 X5_CAMERA_SECS=4 tools/camera-test -p app --bin x5desk -- capture::tests::real_camera --exact --nocapture
X6_FRONT=1 X6_CONTROL_CHECK=PHOTO_SINGLE,VIDEO_NORMAL,VIDEO_PURE tools/camera-test -p cam --lib real_x6_controls -- --nocapture
X6_REAR=1 X6_SHUTTERS=PHOTO_SINGLE,VIDEO_NORMAL,VIDEO_SUPER,VIDEO_GIMBAL,VIDEO_PURE,VIDEO_LOOPRECORDING tools/camera-test -p cam --lib real_x6_shutters -- --nocapture
X6_REAR=1 X6_CONTROL_CHECK=PHOTO_SINGLE,VIDEO_NORMAL,VIDEO_PURE tools/camera-test -p cam --lib real_x6_controls -- --nocapture
```

## X6 professional controls, 2026-12-12

Tested on v1.4.165, configuration 37, both lenses. The normal Video and Single Photo,
Interval and Starlapse profiles accepted a manual exposure (ISO 400 and 1/100 s),
ISO Priority, Shutter Priority, Auto, +0.3 EV and an ISO ceiling of 800. The inactive
part of a priority exposure returns zero. Zero also restores the original ISO ceiling
even when the configuration lists only positive limits. Ten preset changes with
readback and restoration passed. A timed-out settings snapshot is retried once as a
unit. Check the readback after a write timeout before considering another change.

- Video profile 7, parameter 31. Values 165, 166, 167 and 402 recorded dual 3840-square
  streams at 24, 25, 30000/1001 and 50 fps respectively. The test returned to 402.
- Single Photo profile 6, parameter 40. Value 25 is 15520 × 7760 and 27 is 7776 × 3888.
  PureShot RAW (format 4) produced an INSP and DNG. Photo HDR (1) produced an INSP.
  AEB (2) retained format 3 until explicitly set to 4. Five brackets produced five
  INSP/DNG pairs. RAW and ordinary file lists overlap. Count distinct paths.
  Restore the saved bracket count while AEB is still active.
- The two-photo desktop sequence needed extra processing time. It saved two originals
  after the scheduler was changed to wait for idle. A batch export of two real bracket
  frames produced two 7776 × 3888 JPEGs with GPano metadata.
- Setting 176 returns repeated storage records with location in field 4.
  Volume 2 (internal, 50.66 GB) returned zero media and metadata entries.
  Volume 3 (SD, 511.8 GB) and volume 0 (current) each returned 252 paths
  and 143 metadata entries. Keep the internal inventory separate. File retrieval
  by URI from a nonempty internal volume remains untested.
- In 360° 8K50 normal Video with Auto exposure, parameter 6 (sharpness) read
  back 1 → 2 → 1 → 0 → 1. Parameter 63 (HDR flag) read back off → on → off.
  Real 8K50 files with HDR off and on each contained two 3840 × 3840 HEVC
  Main 10 streams at 50 fps, all tagged BT.709 (primaries, transfer and matrix).
  The video tracks summed to 181.03 and 180.99 Mbps respectively. This does
  not establish an HDR delivery format or rule out in-camera tone mapping.
  Parameter 61 retained zero after writes of 1 and 2 at 8K50 and again at
  8K30 in Auto and Manual (ISO 400, 1/100 s). Restored Auto and 8K50.
  Bitrate field 32 was absent even when paired with resolution. Measured
  rates describe these clips only.
- Rear 4K30 normal Video returned 1 → 1.2000000477 → 1 for parameter 53
  (zoom). With preview and recording running the camera also reported 1.10,
  1.15 and 1.05. Values below 1 returned 1. Two longer 1 → 1.2 → 1 cycles
  did not produce matching scale changes in decoded 4K30 frames. The two
  clips measured 51.27 and 51.53 Mbps. The view angle control below supersedes this option. The parameter reply's field 1 lists
  reported keys. Require these for the extra controls so missing fields
  cannot appear as valid zeroes.

The offline mode report lists settings common to the saved configuration and tested
profiles. Actual choices also depend on current values. Other firmware remains unverified.
Unmapped controls include additional IQ profiles, bitrate, independent lens exposure,
camera-side subject tracking and additional resolutions.

The Camera joystick, field of view and person follower operate on the desktop
view shared with Stream. To exercise them on a live X6, start in idle 360°
Photo with a lens preset. The detector test will try to follow the most
confident person for ten steps and reports a skip for this part if nobody
is detected. No output is started or saved.

```sh
X6_PREVIEW=1 X6_FRAMING=1 X6_FOLLOW=1 X5_CAMERA_SECS=4 tools/camera-test -p app --bin x5desk -- capture::tests::real_camera --exact --nocapture
```

The X5 I-Log and Active HDR flags have not been established as X6 equivalents.

### X6 timing and image settings

- Method 17 takes the active lapse mode in field 1. Its reply contains
  options in field 1. Method 18 takes the options in field 1 and mode in
  field 2. Options field 2 is spacing in milliseconds. Only read options
  after the mode switch. Inactive profiles returned misleading defaults.
  In 360° 8K30 Timelapse (mode 1), 500 → 1000, 2000 and 5000 ms round trips
  passed. Interval Photo (mode 2) passed 3000 → 5000 and 10000 ms.
  Require zero duration, speed and output fields and verify the whole reply.
- Duration in the lapse options stayed zero. Photography parameter 29
  accepted 60 → 300 → 60 in both modes and Starlapse, but 60 is absent
  from the configuration lists. A real Timelapse with value 60 still recorded
  at 70 seconds elapsed. An explicit stop saved the INSV. Leave duration read-only.
- To repeat the worker checks, start in idle Rear Single Photo with standard
  Video in rear 4K30 and panoramic 8K50 Auto. Each test changes settings and
  attempts to restore them. Run separately.

```sh
X6_VIDEO_OPTIONS=1 tools/camera-test -p cam --lib real_x6_video_options -- --nocapture
X6_INTERVAL_TEST=1 tools/camera-test -p cam --lib real_x6_rates_and_intervals -- --nocapture
```

### Repeatable tests

The first test changes settings and attempts to restore them. Start in 360 Single Photo
with HDR off and Auto exposure. The second takes two real photos and leaves them on the
card. The third reads at least two local camera originals and exports into a temporary folder.

```sh
X6_CONTROL_CHECK=VIDEO_NORMAL,PHOTO_SINGLE,PHOTO_INTERVAL,PHOTO_STARLAPSE X6_PRO_CHECK=1 tools/camera-test -p cam --lib real_x6_controls -- --nocapture
X6_PREVIEW=1 X6_SEQUENCE=1 X5_CAMERA_SECS=5 tools/camera-test -p app --bin x5desk -- capture::tests::real_camera --exact --nocapture
X6_BATCH=/absolute/path/to/photos tools/camera-test -p app --bin x5desk real_panorama_batch -- --nocapture
```


## Color profiles and restart checks (X6 v1.4.165, CONF 37, 2026-12-12)

A full power cycle left the standard Video reply byte-for-byte unchanged.
The earlier concern that field 35 was stuck at 2 is resolved. At single-lens
4K30 the camera menu showed Normal with 2 and Dolby Vision with 5. The
legacy COLOR_MODE enum uses different values. Field 18 stayed at 0 and
the HDR and log flags were false even for Dolby. The worker switched
Normal → Dolby Vision → Normal on each lens. Unknown readings disable writes.

| Front standard Video, 3840 × 2160 at 30000/1001 | Field 35 | Transfer and primaries | Video Mbps |
|---|---:|---|---:|
| Menu Dolby Vision | 5 | HLG, BT.2020, Dolby Vision profile 8, compatibility 4 | 89.90 |
| USB Normal | 2 | BT.709, BT.709 | 50.94 |
| USB Dolby Vision | 5 | HLG, BT.2020, Dolby Vision profile 8, compatibility 4 | 91.83 |

At 360° standard Video 8K50, three USB-selected recordings each contained
two 3840 × 3840 HEVC Main 10 streams at 50 fps. INSV trailer record 1,
field 22, distinguishes the profiles. The worker round trip passed with
`X6_COLOR=360 tools/camera-test -p cam --lib real_x6_color -- --nocapture`
starting idle at 8K50. This test returns to the starting profile.

| Field 35 | 360° profile | Trailer gamma | Stream tags |
|---|---|---|---|
| 1 | Normal | `standard` | BT.709 |
| 2 | I-Log | `I_Log` | BT.709 |
| 5 | Dolby Vision | `Dolby_Vision` | HLG, BT.2020 |

The 4K30 single-lens file with field 35 set to 2 reported `standard`.
Resolve the code against the active lens. X6 fields 18, 63 and 72 stayed
zero for all three 360° profiles. The 360° Dolby file had no Dolby Vision
configuration record reported by ffprobe. The trailer identifies the
capture profile, while exported playback metadata remains unverified.

In the single-lens comparison, field 99 also changed. Its records pair a count with a storage ID. See the rate and storage checks below.
Method **32** (reboot in the reference) acknowledged an empty request but
USB stayed connected and the operator saw no restart. It remains disabled.
Photography field **32** (bitrate) is a separate namespace. Global settings
1, 3, 4, 28 and 51 returned an empty payload in these two profiles.

### Repeating a comparison

Use an idle X6 in standard Video with Control with Android selected.
Read once per menu choice, keeping rate, lens and mode fixed. The example
does not write settings, start preview or capture media. It creates a new
local file and refuses to overwrite it. Install Python 3.9+ and protoc for
the offline step. Supply a local lib-one-proto 0.1.4 wheel or ZIP.

```sh
cargo run -p link --example x6_snapshot -- target/normal.bin
# Change only the image profile on the camera and reconnect.
cargo run -p link --example x6_snapshot -- target/dolby.bin
python3 tools/protocol-map.py path/to/schema.zip --snapshot target/normal.bin --snapshot target/dolby.bin >target/protocol.csv
```

For the active profile use no mode flag for standard Video, or exactly
one of `--instaframe`, `--pure` and `--freeframe`. The example requires
the expected idle camera, confirms the active sensor, and reads resolution
again before saving a new file. It never changes mode. Three X6 Front
FreeFrame 6K25 captures of the parameter reply on 2026-12-13 were byte
identical. Each contained 59 distinct parameter fields for 115 keys.

There is an experimental X5 v1.14.21 option. Put `--x5` after the
output path and before the mode flag. For example, in 360 PureVideo:

```sh
cargo run -p link --example x6_snapshot -- target/x5-pure.bin --x5 --pure
```

The X5 option requests only the eight keys tested by paired Video
preflight. Do not send the broad X6 query to X5. An earlier snapshot
attempt timed out and the camera disappeared from USB. The failing
stage was not isolated. The smaller query worked during paired checks.
The complete X5 snapshot command still needs a live test. Compare
snapshots from the same model and query only.

The CSV pairs field or enum numbers within related definitions. A matching
number is a lead, not proof that the X6 implements the same behavior.
The inventory includes factory identifiers for reference only. No method
is executed by the generator. Filter **seen_in** for actual payload fields
and **distinct_readings** above one for changes. A repeated field counts
as one ordered collection. The key echo alone is insufficient. Keep binary
snapshots private. The CSV includes snapshot basenames and no camera values.

For a reversible change, take three readings at the same lens, rate
and profile using the same keys. Save the starting state, the changed
state and the restored state. For example, when testing a remote on
InstaFrame, use `--instaframe` for all three snapshots. The offline
comparator needs only Python and keeps unknown field numbers.

```sh
python3 tools/compare-params.py before.bin during.bin after.bin
```

The report groups parameter numbers by their observed values. For
`returned`, only the middle reading differs. For `persisted`, only
the first differs. For `drifted`, only the last differs. All three
differ for `unstable`. The `echo_only` list includes keys absent from
all three parameter bodies. A missing field differs from explicit zero.
Repeated values retain wire order. Nested messages are compared as bytes.
The report omits filenames and values. A field that returns to baseline
is a candidate for retesting. A single sequence cannot establish cause.
The saved InstaFrame before, during and after recording replies had 59
unchanged fields, with no candidate lock indicator in these replies.

For the opt-in write test, start on either single lens in standard Video at
4K30 with Normal selected. It switches both lenses to Dolby and back and
returns to the starting lens. It does not start a recording.

```sh
X6_COLOR=1 tools/camera-test -p cam --lib real_x6_color -- --nocapture
```

### Rate and storage checks (2026-12-12, v1.4.165)

A 29-clip standard Video sweep confirmed the following combinations. Each
file was fetched over USB. Checks included stream count, dimensions, frame
rate, transfer and the original file's trailer gamma. A separate earlier
8K50 sweep covered all three profiles. Ranges below sum the video tracks,
exclude audio and describe this scene only.

| Lens and rate | Normal | I-Log | Dolby Vision |
|---|---:|---:|---:|
| 360° 8K24/25/30 | 119–123 Mbps | 179–186 Mbps | 178–186 Mbps |
| Front 4K24/25/30/50/60 | 47–80 Mbps | unavailable | 97–122 Mbps |
| Rear 4K24/25/30/50/60 | 50–80 Mbps | unavailable | 96–124 Mbps |

Single-lens tests used horizon lock off. Each run reset the lens, rate
and color choice and checked the original 360° 8K50 I-Log snapshot.

Field 99 in standard Video is a repeated estimate. Nested field 1 is
seconds remaining and 2 is the volume (2 internal, 3 SD). The volume 1
entry was zero and is ignored. The SD estimate tracked the selected profile,
free space and countdown during recording. The internal estimate stayed
constant across SD recordings with the same settings and scaled with the
selected rate. Actual internal recording duration remains unmeasured.
In 26 of 29 pre-capture snapshots field 41 differed from the SD estimate,
often still reflecting the previous profile. Avoid combining estimates
or choosing the larger value. A missing or duplicate entry is not a zero.
To check the initial load and periodic refresh on an idle X6 with space
on both volumes, run the following in standard Video or FreeFrame.

On 2026-12-13 the same field in profile 16 tracked Front FreeFrame
resolution with MegaView and horizon lock on. The camera stayed idle.
Field 41 matched SD during these reads. Use field 99 for each volume.
A repeated volume in either the media list or the estimates makes that
volume's estimate unavailable.

| Resolution ID | Menu | Internal seconds | SD seconds |
|---|---|---:|---:|
| 418 | 6K25 | 2668 | 14122 |
| 417 | 6K30 | 2668 | 14122 |
| 24 | 4K30 | 3652 | 19333 |
| 48 | 4K25 | 3652 | 19333 |
| 418 | 6K25 restored | 2668 | 14122 |

The initial worker load and refresh agreed after restoration. These
are estimated times for the available space during testing.

```sh
X6_VOLUME_TIMES=1 tools/camera-test -p cam --lib real_x6_volume_times -- --nocapture
```

### Exposure controls and low-light stabilization (2026-12-12)

On v1.4.165 standard Video, field 100 selects Normal (1, Full Auto)
or Pro (2). Returning to Pro can recall the last exposure program. Read
the program, ISO and shutter again after switching. A manual exposure
also changed field 46 on both single lenses. Switching to Normal alone
did not reset all the previous values. The test harness restored the
original exposure while still in Pro, then Normal and the metering flag.

The local schema now decodes optional field 46 as metering_enable.
Comparing stored standard 4K30 responses on each single lens showed
20, 21 and 100 changing and returning for Pro. Manual ISO 400 at
1/100 s also changed 46 from 1 to 0 and back to 1. On 2026-12-13
two paired read-only checks reported true on X5 360 PureVideo 8K30
and false on X6 Front FreeFrame 6K25. These observations cannot
establish the metering algorithm or whether a scene was metered.
Do not use 46 alone to classify the exposure program.

On both single lenses at 4K30, the camera reported Auto, Manual (ISO 400,
1/100 s), ISO priority (400), and shutter priority (1/100 s) through
recording. Auto accepted 5200 K. The original clips showed changes in
brightness for Manual. Field 42 toggled low-light stabilization and
changed trailer field 124 from 2 to 1. Motion performance is untested.
The 360° 8K50 checks covered field 42 and Normal/Pro readback.

Start idle in 360° standard Video 8K50 Pro Auto with both single lenses
set to standard Video 4K30 Normal Full Auto and low-light stabilization
off everywhere. The opt-in worker test toggles both controls, checks
the manual choices and restores the starting settings on each lens.

```sh
X6_PRO=1 tools/camera-test -p cam --lib real_x6_exposure_controls -- --nocapture
```

### Front and Rear desktop presets (2026-12-12)

On X6 v1.4.165 configuration 37, single-lens standard Video at 4K30, a
Rear Pro Auto setting of 5200 K and +0.3 EV was still present after
selecting Front. Setting Front to 5600 K and −0.3 EV carried back to
Rear. The camera also retained Pro across the switch. These observations
cover sequential single-lens operation. They do not verify independent
exposure of both sensors during 360° capture.

The desktop stores A/B slots by model, selected sensor and mode.
Apply requires an idle matching Pro profile, a fresh settings check
and active sensor confirmation. It never changes resolution, sensor or
Normal/Pro state. The worker verified each row, then restored the original
Pro settings, Normal Full Auto and the initial 360° Video profile.

| Lens | Auto EV | Auto ISO ceiling | Manual ISO | Shutter | WB in both programs |
| --- | ---: | ---: | ---: | --- | ---: |
| Rear | +0.3 | 800 | 400 | 1/100 s | 5200 K |
| Front | −0.3 | 800 | 200 | 1/100 s | 5600 K |

Start idle in 360° standard Video 8K50, single-lens standard Video 4K30
Normal with stitching off. Run
`X6_LENS_PRESETS=1 tools/camera-test -p cam --lib real_x6_lens_presets -- --nocapture`.
This test uses in-memory preset values and leaves saved desktop slots alone.

### Single-lens framing (2026-12-12)

For front and rear standard Video 4K30 Normal with horizon lock off,
parameter 81 controls the view angle. Both the file trailer (field 49
as a double) and image geometry confirmed it. The relative scales below
use matched features from the same fixed camera position and a local
affine fit. Wide-angle distortion makes these approximate.

| Menu | Degrees | Front scale | Rear scale |
|---|---:|---:|---:|
| Max View | 154 | 0.776 | 0.763 |
| MegaView | 110 | 1.000 | 1.000 |
| Linear | 88 | 1.342 | 1.347 |

Field 53 read back 1.2 on the front lens but the measured scale was
1.000. After restoring zoom it took a lens change to recover the
original reported angle. A legacy field 33 Max View trial returned
no clip path. The UI uses field 81 for framing.

At 110°, horizon lock (70) stayed on through recording on both lenses
and changed trailer field 84 from 0 to 1. The two reference clips on
each lens had lock off. A static test cannot measure how well it levels
a moving shot. To include these changes in the exposure worker test,
start with both lenses at 110°, Normal color, zoom 1 and lock off and
add X6_VIEW=1 alongside X6_PRO=1.

### Extended standard Video rates and live cuts (2026-12-12)

Another 54 files passed the stream, frame-rate, color and trailer checks
above, bringing this sweep to 83 original files. Both single lenses used
horizon lock off. Idle writes and live cuts use separate checks. Live
cuts at the new rates require Normal and the camera's explicit permission
for the selected rate in configuration 37.

| Mode | fps | Profiles tested | Largest video timestamp step during cuts |
|---|---|---|---|
| 360° 3840 × 1920 | 24/25/30/48/50/60 | Normal, I-Log, Dolby Vision | n/a |
| Single 2160 × 3840 | 24/25/30 | Normal, Dolby Vision | 83.33/80/66.73 ms |
| Single 2160 × 3840 | 50/60 | Normal, Dolby Vision | 20/16.68 ms |
| Single 3840 × 2880 | 24/25/30 | Normal, Dolby Vision | 83.33/80/66.73 ms |
| Single 3840 × 2160 | 100/120 | Normal | 10/8.34 ms |

The ten additional Normal clips each contained two decoded viewpoint
changes (rear → front → rear) in one MP4 with preview off. Audio steps
peaked at 21.34 ms or less. No duplicate presentation timestamps.
The high-rate landscape options have no color menu. Panoramic 4K30 uses
wire ID zero, so a missing resolution key cannot confirm that rate.

Portrait 50/60 forces 57° Linear and returning to 4K30 can leave 88°.
Review framing after a change. One reconnect after a series of color
changes also returned Dolby and Pro despite the previous readback.
Re-read the active lens before relying on cached state.

### Loop retention and segment boundaries (2026-12-12)

The X6 loop profile (17) uses field 29 for retention in seconds. All
nine choices in configuration 37 round-tripped on rear and front 4K30
and 360° 8K30. The app requires an idle, matching profile with both
duration and resolution keys. The duration sets a rolling window.
It does not schedule a stop.

At rear 4K30 a 195 s capture with a 180 s loop yielded three 60.13 s MP4
files and a final 16.28 s MP4. Six viewpoint cuts were visible when
decoding the four files. The front view carried through all three file
boundaries before the switch back to rear in each next file. The capture
clock continued through the splits. The largest within-file video and
audio timestamp steps were 66.74 ms and 21.34 ms respectively. This
does not establish gapless playback between files.

At the same rate a 195 s capture with a 60 s loop kept one full 60.06 s
segment plus the final 16.65 s. The camera still listed every file
present before the test. Retention at other durations and resolutions
has only been tested by settings readback.

Start idle in 360° standard Video. With Loop Recording previously set
to the above rates, this test changes loop duration to 60 and 300
seconds, restores it and returns to standard Video on each lens.

```sh
X6_LOOP_DURATION=1 tools/camera-test -p cam --lib real_x6_loop_duration -- --nocapture
```

### Desktop stop and preview endurance (2026-12-12)

On X6 v1.4.165, 360° Timelapse at 8K30 with 500 ms spacing continued
past 180 s in two independent runs. With profile field 29 set to 180
we stopped manually at 196 s. With method 18 duration set to 180 we
stopped manually at 195 s. Method 17 returned zero duration. Neither
is a dependable deadline. Loop retention is a different feature.

Desktop stop uses a monotonic deadline on the connected host. The worker
checks session, active mode, capture state and age before sending stop.
A discrepancy over six seconds disarms the stop. Interval Photos state 3
reported field 2 cycling through 4, 0, 0, 1, 2, so use continuous host
observation for that mode. After a disconnect or lost deadline check
the camera manually. A 30 s target stopped Timelapse at 30.087 s and
Interval Photo at 30.287 s. Both returned media paths and restored 360°
standard Video. These are individual measurements, not timing guarantees.

To repeat, start in idle panoramic standard Video. Each run creates media.

```sh
X6_TIMED=VIDEO_TIMELAPSE tools/camera-test -p cam --lib real_x6_timed_capture -- --nocapture
X6_TIMED=PHOTO_INTERVAL tools/camera-test -p cam --lib real_x6_timed_capture -- --nocapture
```

A 20 min preview decoded 35,964 frames with zero USB losses and 199
skipped displays. A 5 min run with guides and waveform decoded 8,994
frames with zero USB losses and 196 skipped displays. Recent median
packet-to-display latency was 54 ms in the second run. Camera and
media clocks disagreed. Do not infer scene-to-display latency from them.

## X6 bench results, 2026-12-13

One X6, v1.4.165, configuration 37, stitching off, premium guards installed.
The camera returned to Front FreeFrame 6K25 (418, FOV 14), with SD active.
Only the SD time remaining changed between the two FreeFrame profile reads.

### HDR and recording bitrate

In 360 standard Video (profile 7, both sensors, Normal color 35 = 1), set
only parameter 63, then read it before and during recording. It returned
off → on → off at all three rates. Two full HEVC 10-bit streams per original
decoded with visible signal. Both reported BT.709 throughout and all six
trailers omitted field 74. Treat this as a preference. These files cannot
establish whether tone mapping took place. Dolby Vision is a separate control.

| Resolution ID | Mode | Off, Mbps | On, Mbps |
|---|---|---:|---:|
| 0 | 4K30 | 41.94 | 46.40 |
| 167 | 8K30 | 109.08 | 108.60 |
| 402 | 8K50 | 169.70 | 169.56 |

A second read using READ_EXTRA kind 1 compared every top-level field
across the three off/on pairs. Fields 15, 16 and 74 were absent in all six.
Only 7, 9, 24, 26, 36 and 213 changed in all three pairs. Fields 40, 71
and 93 also changed in two pairs. None of these fields had one consistent
off value and another consistent on value. All nine also varied between
8K50 I-Log clips recorded with HDR kept off. Field 213 remains unidentified.

Sum each video track's sample bytes × 8 divided by its media duration.
Exclude audio, container and trailer. The Library shows this figure on local
X6 originals. Run `python3 tools/check-x6-video.py CLIP...` with FFmpeg
and FFprobe for per-stream figures and a grayscale check on short test clips.
Exit 1 also flags a clip where a stream is near black in every sample.

[Insta360's desktop SDK](https://insta360develop.github.io/Insta360-Developer_Docs/en/x/desktop/camera/)
describes recording bitrate as advisory. At 360 8K50 I-Log, HDR off, the
following writes were acknowledged, with no useful control of saved bitrate.

| Profile 7 request | Value sent, bps | Measured Mbps |
|---|---:|---:|
| Unchanged baseline | — | 177.55 |
| 32 | 10485760 | 177.98 |
| 32 | 80000000 | 177.57 |
| 32 | 0 | 177.38 |
| 31 = 402 and 32 | 10485760 | 177.21 |
| 31 = 402 and 32 | 0 | 177.09 |

An echoed key 32 can lack a value. Preserve field presence. Global options
3, 4 and 51 were absent. Preview is independent. Requests 40, 20, 80, 40
in StartPreview fields 6 and 9 yielded 3986, 3990, 3986, 3987 kbps in
FreeFrame after skipping 30 frames. The [Standard/High menu](https://onlinemanual.insta360.com/x6/en-us/operating-tutorials/step/image-settings)
still needs paired menu captures. Neither write experiment is enabled in X5Desk.

### InstaFrame and accessories

Front InstaFrame uses video mode 15, profile 64, record mode 13 and
capture state 30. One six-second run with preview reached state 30, but
returned an empty URI and no new album entry. A longer preview-off run
produced a 391-frame 3840 × 2160 MP4 and a proxy. All 13 one-second
grayscale samples were black. Duration differed between runs, so the cause
is unresolved. Check actual files and scene content in addition to state.
A later [recorded comparison](preview-telemetry.md#recorded-instaframe-output)
confirmed scene detail and changes in framing at 80°, 110° and 160°.

The preview sent kinds 0x20, 0x30, 0x40, 0x83 and 0x84. No change in the
profile response identified a subject lock. Neither the mode, follow view
nor the desktop detector establishes native tracking. For a future remote
test, compare an idle, locked and released target against a well-lit moving
subject. Use `cargo run -p link --example x6_snapshot -- target/idle.bin --instaframe`
for the idle reference. [InstaFrame 2.0 controls](https://onlinemanual.insta360.com/x6/en-us/operating-tutorials/capture-preview/shooting-mode/instaframe)
vary by remote. Verify the recorded framing independently.

Read settings 49 (Bluetooth remote version) and 50 (type) as optional.
Neither was reported here. Preserve unknown types. No joystick was present.
Globals 103 and 150 both read zero with premium guards installed. Trailer
field 68 was 5 in all 13 originals. See [footage](x6-footage.md) for the
guards-off comparison. No accessory writes or optical correction.

### Storage

Setting 20 returned volume 3 with the same capacity as SD in setting 176.
Internal 2 had 50,551,980,032 bytes free of 50,658,672,640. SD 3 had
271,802,695,680 free of 511,801,556,992 before the bitrate series.
A write of 2 to candidate 177 left both 177 and active volume at 3, including
after a fresh session. The app excludes this write. The [Android SDK](https://insta360develop.github.io/Insta360-Developer_Docs/en/x/android/camera-api/)
has a main-storage selector, but the USB encoding remains unresolved.

An earlier explicit listing counted 740 media paths, 8 RAW and 393 metadata
entries on SD. Volume 0 matched SD, while 2 returned three empty lists.
Keep inventories separate. To validate internal retrieval, use the
[storage shortcut](https://onlinemanual.insta360.com/x6/en-us/operating-tutorials/storage/internal-storage)
to select internal, record one identifiable file and compare all three
listings. Check for colliding paths before testing a URI-only download.

### Cross-checking the active inventory

With preview stopped and both volumes readable, run
`cargo run --offline -p cam --example x6_storage`. This reads lists and
trailer metadata without saving media or printing paths. It compares
complete URI sets across volumes 0, 2 and 3 and checks one original per
reported X6 guard code through READ_EXTRA kind 1, skipping ambiguous paths.
The probe fails if the storage readings change during the comparison.

On 2026-12-13, SD was active. Volumes 0 and 3 returned identical sets
of 754 paths, while internal returned zero. LIST_ENTRIES reply field 2
decoded as zero for all three requests. Keep the requested volume with
the results. Guard codes 0 and 5 both matched their sampled originals.
The empty internal inventory cannot establish how duplicate URIs resolve.

### Reading X6 per-sensor shutter times (2026-12-13)

Tested on v1.4.165, configuration 37. In Library details, choose **Read
sensor shutter times** on a camera-only INSV with preview stopped. Local
dual-track X6 originals show the medians automatically. Sensor order is
the record order below. Do not assign Front or Rear labels from MP4 track
order, which can be reversed.

1. Confirm idle. Require the original URI on the active volume and in the
   default list, absent from the other explicit volume. READ_EXTRA uses
   only the URI. Recheck idle between requests and storage after reading.
2. Request READ_EXTRA kind 1. Check model (2), first frame timestamp (24),
   frame count (40) and dual-track stream type (131, values 3 or 4).
3. Read kinds 4 and 12 for sensors 0 and 1 respectively. Each sample is
   16 bytes, little-endian u64 timestamp in microseconds followed by f64
   shutter duration in seconds. Start at the first frame, use the reported
   frame count and discard padding. Require increasing timestamps, positive
   finite durations and aligned sensor pairs within 100 µs. X5Desk limits
   each exposure record to 16 MiB for this view.
4. Compute the median time for each sensor, averaging the middle two times
   for even counts. Multiply by 1000 for milliseconds. This measures shutter
   duration only. It does not report ISO, gain or total exposure.

The two USB records returned equal sample counts for all 20 short clips
examined, including the earlier 4K30 / 8K30 / 8K50 HDR and bitrate runs.
The eight new 360° Normal 4K30 originals each matched the USB medians
exactly when opened locally. Their largest observed sensor timestamp
difference was 31 µs. The scene was stationary with different light on
each side of the camera.

| Test | Readback | Median sensor 0 | Median sensor 1 |
|---|---|---:|---:|
| Auto, parameter 61 baseline | 0 | 33.088 ms | 24.990 ms |
| 61 requested 2, then 1, then 0 | 0 each time | 33.088 ms | 24.990 ms |
| Manual ISO 400 at 1/100 s | program 3 | 10.000 ms | 10.000 ms |
| Back to Auto | program 0 | 33.088 ms | 24.990 ms |

The camera acknowledged the legacy panoramic exposure requests but read
zero both before and during recording. The central grayscale averages on
the two streams stayed within one level of their original values across
those four clips. Program 4 (Adaptive) was advertised in Sphere01F and
acknowledged, but read back as Auto. Only the Auto controls before and
after that request were recorded. Separate automatic shutter times are
observable. Independent manual control remains unverified. Neither
experimental choice is offered in the UI. The original 8K50 I-Log and
Front FreeFrame 6K25 settings were restored.

## Front FreeFrame Pro exposure

Tested on 2026-12-13, X6 v1.4.165 configuration 37, Front, 6K25
landscape 16:9 (418), MegaView (14), horizon 1, stitching off. The
camera reported color 1. Select profile 16 for both reads and writes.
Profile 7 belongs to standard Video.

Read keys 31, 33, 70, 100 and 21 with method 10. Require the active
sensor to agree with setting 82. While idle, method 9 key 100 switches
from Normal (1, Full Auto program 5) to Pro (2, initially Auto program 0).
Then key 21 writes an entire exposure triple. Re-read after each change.
Use the profile values from the camera to restore the Pro preferences
before restoring Normal. Do not write key 100 and key 21 together.

| Program | ISO | Shutter in seconds |
|---|---|---|
| 0 Auto | 0 | 0 |
| 1 ISO priority | 200, 400, 800 | 0 |
| 2 Shutter priority | 0 | 0.005, 0.01, 0.02 |
| 3 Manual | 200, 400, 800 | 0.005, 0.01, 0.02 |

All 16 combinations read back exactly. A separate eleven-step Capture
worker test checked Normal → Pro → Manual → ISO priority → Shutter
priority → Auto → Normal with independent reads. New manual axes start
at ISO 200 or 1/100 s. The UI hides axes under automatic control.

Live 0x40 medians were 10 ms at ISO 200 and 400 with 1/100 s, 5 ms
at ISO 800 with 1/200 s and 20 ms in 1/50 s shutter priority.
The 1353-byte 0x84 packets had zero headers. ISO was confirmed by
settings readback only.

Two MP4s recorded with mode 5 reached state 17. Manual ISO 400 at
1/200 s yielded 114 shutter samples of 5 ms. Shutter priority at 1/50 s
yielded 116 samples of 20 ms. USB record 4 matched both downloaded
originals byte for byte. Full Auto, MegaView and 6K25 were restored.

The same 16 combinations also passed on Front 6K30 landscape (417),
MegaView, horizon on, on 2026-12-13. Preview returned status 500 once
after switching to shutter priority. The repeat allowed an extra second
to settle and one preview retry. It measured 20 ms at 1/50 s and 5 ms
at 1/200 s. The eleven-step Capture worker sequence also passed at
6K30. Both runs restored the original 6K25 profile. The two recorded
MP4 checks above were at 6K25 only.

At 4K30 landscape (24) the same 16 combinations passed on both Front
and Rear. Each lens gave 20 ms and 5 ms medians at 1/50 s and 1/200 s.
The first preview request after shutter priority returned 500 on each
lens and succeeded on retry. Rear also passed the eleven-step Capture
worker sequence. Front recorded a [paired manual take](paired-usb.md#matching-freeframe-exposure).
Each run restored Front 6K25, MegaView, horizon on and Full Auto.

### FreeFrame white balance, compensation and ISO ceiling

On both 4K30 lenses and Front 6K25 and 6K30 the [profile 16 tuning
values](camera-api.md#freeframe-white-balance-compensation-and-iso-ceiling)
read back exactly. Each profile passed 17 writes, including zero resets.
White balance was checked in Auto and Manual. Compensation and ISO
ceiling were checked in Auto. A separate 22-step Capture worker test on
Front 6K25 compared the app values to independent camera reads and
restored Normal.
On Rear 4K30 in Auto, +2 EV drove live ISO above 400. The median of
the last 40 timestamp-matched samples on each run measured 505, 400,
498, 400 and 499 at limits Auto, 400, 800, 400 and Auto respectively.
All 80 samples with a ceiling of 400 reported ISO 400. The shutter
stayed at 33.084 ms. This establishes the 400 limit in this preview.

In contrast, at 1/200 s shutter priority, limits 400 and 800 read back
correctly but the matching preview medians were ISO 1360 and 1351.
Keep this control restricted to Auto. Rear 4K60 Auto at +0.3 EV stayed
below ISO 230, too low to test the ceiling. All settings restored.


### FreeFrame 4K exposure across rates

On 2026-12-13, v1.4.165 configuration 37 returned the following
results for landscape MegaView, horizon on. Each row was tested on
both Front and Rear with Pro enabled. Field 21 was compared with
the complete requested exposure and the other profile values after
each write. Each pass restored Front 6K25 Full Auto.

| Resolution ID | Rate | Slowest accepted | ISO values | Shutter choices | Checks per lens |
|---|---|---|---|---|---|
| 48 | 25 | 1/25 | 17 | 26 | 86 |
| 24 | 30 | 1/30 | 17 | 25 | 84 |
| 92 | 50 | 1/50 | 17 | 23 | 80 |
| 23 | 60 | 1/60 | 17 | 22 | 78 |

Each axis was varied twice, once in its priority program and once
in Manual. See the [value list](camera-api.md#manual-iso-and-shutter-choices).
These are accepted settings. Verify actual recording metadata separately,
especially at 1/25 where both lenses reported 33.333 ms at 25 fps. The [paired results](paired-usb.md#verify-the-shutter-in-both-recordings)
include clock and exposure measurements.

The Capture worker independently switched to Manual on each lens at
4K50 and 4K60, set the slowest allowed shutter, set ISO 400 and
selected 5000 K before restoring automatic white balance. Independent
reads agreed, including 0.016666667 s at 60 fps. The worker excluded
1/40 at both rates and 1/50 at 60 fps. These checks were idle.

### Recorded FreeFrame shutter at the frame period

On 2026-12-13 we set ISO 200, 5000 K, MegaView, horizon on and
Manual on the X6. A separate idle profile read confirmed each
setting before recording. The measurement is the median shutter
time in the first second of exposure metadata starting at the
first video frame. It is not an optical measurement.

| Profile | Lens | Requested | Recorded ms | Difference | Video rate | Frames |
|---|---|---|---:|---:|---:|---:|
| 4K25 | Front | 1/25 | 33.333 | −16.67% | 25 | 188 |
| 4K25 | Rear | 1/25 | 33.333 | −16.67% | 25 | 191 |
| 4K30 | Front | 1/30 | 33.118176 | −0.65% | 30000/1001 | 172 |
| 4K50 | Front | 1/50 | 19.744 | −1.28% | 50 | 293 |
| 4K60 | Front | 1/60 | 16.437777 | −1.37% | 60000/1001 | 347 |
| 6K25 | Front | 1/25 | 33.333 | −16.67% | 25 | 140 |
| 6K30 | Front | 1/30 | 33.086788 | −0.74% | 30000/1001 | 172 |

At 4K25 both lenses returned exactly 20 ms with a 1/50 request.
The warning in Capture leaves the 1/25 menu choice available.
Changing the requested value silently would make settings readback
misleading. The measurements came from one firmware version and
do not establish why the times differed.
