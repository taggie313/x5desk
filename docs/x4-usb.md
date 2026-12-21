# X4 USB on Windows

Hardware evidence from 2026-12-14 covers one Insta360 X4 on v1.9.21,
configuration 46, with in-camera stitching off. The Windows native Rust
worker controlled the device. WSL provided a shell to launch it. No USB
forwarding was needed. Media checks ran on macOS and in WSL. The full Windows GUI,
other firmware and mobile remain unverified. See the separate Windows
wireless results below.

## Connect and identify

1. Close other camera tools. Start the listener before choosing **Control
   with Android** on the camera. Allow the storage interface to disappear.
2. Expect vendor interface 0, class 255, on `2e1a:0002`. If Windows sees
   it with problem 28 and no service, the native USB library may see
   nothing. On this PC the camera reverted after roughly 15 seconds.
   A generic WCID install did not bind. We used Zadig 2.9, Device →
   Load Preset Device, with the specific ID `2e1a:0002`, no MI, and
   installed WinUSB with administrator approval. Verify WinUSB and
   problem 0. Leave storage `070a:4026` and webcam `2e1a:0003` alone.
3. Use the [V1 session](camera-api.md#framing) and its sync marker.
   The internal transport name `is_x5_usb` also covers this X4.
   The USB ID alone cannot identify the model. Read settings (8), status
   (15), active sensor (66) and /CONF. Require the model and firmware
   above plus both Sphere586 and Fisheyes586 blocks for X4 writes.
4. Only change mode at idle. Check settings keys 40, 41 and 82 against
   the requested photo mode, video mode and lens. The inactive mode is
   100. Sensor selection (65) worked with front 1, rear 2 and both 3.
   Verify 66 and 82 agree. Re-read the profile (10) before editing.
   Check the returned parameter keys even when the scalar value is zero.

## Capture evidence

Each row groups entries from /CONF. The numbers are mode settings,
not profile IDs or record opcodes. A capture required new media in the
inventory. This does not imply every file was decoded.

| Lens | Photo mode | Observed |
| --- | --- | --- |
| 360 | Single 0, HDR 1 | INSP for each. Single PureShot RAW added both INSP and DNG |
| 360 | Burst 3 | 15 INSP in one burst |
| 360 | Interval 2, Starlapse 7 | Two interval INSP files and a Starlapse JPG |
| Single | Single 0 | INSP, plus INSP and DNG together with PureShot RAW on each lens |

| Lens | Video mode | Observed |
| --- | --- | --- |
| 360 | Normal 0, Bullet Time 1, Timelapse 2, HDR 3, TimeShift 4 | Start, stop and new media |
| Single | Normal 0, FreeFrame 5, Me Mode 10 | MP4, MP4 and INSV respectively |
| 360 | Loop 6 | Record mode 6, state 18, INSV and LRV |
| Single | Loop 6 | Record mode 6, state 18, MP4 and LRV on both front and rear |
| 360 | Dashcam 14 | Record mode 12, state 29, INSV and LRV |

This covers capture in 17 of 17 local lens/mode entries. Single is one
configuration block shared by two lenses. The two additional live publishing
entries were excluded. Each 360 Loop and Dashcam test issued Stop four
seconds after Start returned. Elapsed time advanced, both stop URIs were
listed, and all 80 earlier entries remained in the final inventory of 84.
Separate four-second front and rear Loop checks each returned a listed MP4
and added an LRV. The inventory grew from 84 to 88 with all prior entries
retained. A fresh session confirmed idle 360 HDR Photo and the same settings
across 12 profiles, excluding remaining capacity.

### Loop segmentation

Loop and Dashcam may recycle footage. Use a backed-up card. With Loop
set to 60 seconds, an 80-second 360 recording stayed in state 18 through
elapsed second 79. Stop returned a listed URI. All prior entries remained.
Two INSV files reported 60,000 and 19,719 ms (metadata field 93).
Their 1664×832 H.264 proxies decoded to 1,800 and 590 frames with AAC.
The device retained both segments at Stop. A 60-second setting does not
guarantee an exact trailing 60-second clip. This test did not establish
when older segments are discarded. Two highlight requests were acknowledged
but type 10 retrieval timed out, so persistence remains unknown.

### Shutter selection

Use Single for the HDR photo shutter after selecting HDR. Use the dedicated
HDR record mode for HDR video. Interval, Starlapse and Timelapse use the
lapse start/stop path. Reconcile timeouts by reading state and inventory.

H.264 USB preview decoded at 2880×1440 in 360 and 1024×576 on each
single lens, with gyro and exposure data. FreeFrame preview was 832×832.
During front 4K30 Video, Loop and FreeFrame, method 65 acknowledged Rear
after 3–4 elapsed camera seconds. Both 66 and setting 82 stayed Front.
We kept preview running, checked again several seconds later and decoded
the saved HEVC clips (267, 267 and 293 frames). No visible cut was
detected in the downsampled luma comparisons. In-recording switching
stays disabled on X4.

### Stills while recording

Require a fresh single-lens profile, a present resolution key, the right
recording state, at least three elapsed camera seconds, and an explicit
true value from the current /CONF shoot_on_video list. Send TAKE_PHOTO once
with Single (0) and Plain (0). Check that recording continues and the clock
does not regress. Do not repeat a shutter on an empty path. Verify the
inventory after Stop. Both lenses passed each row below.

| Mode | Setting | State | Decoded still |
| --- | --- | --- | --- |
| Video | 4K30 (24) | 1 | JPEG 3840×2160 |
| Loop | 4K30 (24) | 18 | JPEG 3840×2160 |
| FreeFrame | 1080p30 (29) | 17 | INSP 2880×2880 |

FreeFrame explicitly excludes 4K30 stills. Give its still five seconds
to settle before another request. Stop remains available. The extra raw
listing beside each still was not verified as a usable file. Standalone
Photo in PureShot RAW produced a separate DNG on each lens.

On this firmware a still during recording can change parameter 25 on
the video profile from 5 to 3. The change was visible from both lenses
and survived rate restoration and reconnecting. The meaning of 5 is
unconfirmed. Never set it as a default. Remember the original only for
a confirmed X4 still request. On a successful desktop Stop, verify idle,
mode, active sensor, profile, resolution and returned keys. Restore only
the observed 5 → 3 transition, then re-read. An external stop, a lost
connection or a timeout can prevent this cleanup. Recheck the profile
if interrupted. The Windows worker checks use live preview and verify
both the new media and format readback.


## FreeFrame rates and recorded dimensions

Read Fisheyes586 → VIDEO_SUPER → record_resolution. On configuration
46 all 65 options on each lens accepted a write to profile 16, parameter
31, and returned the requested value. All 130 readbacks preserved
UltraWide and the other sampled settings except capacity. The Windows
desktop worker also offered 65 options per lens and switched through four
representative crops on each before restoring 4K30. The app intersects
the tested set with the live list and filters out rates that exceed the
current manual shutter limit. See the [numeric table](../crates/cam/src/capture/x4.rs)
for exact codes. Code 167 here means 3840×3840 at 30 fps. It also
represents 8K30 in 360 Video, so use the active lens and profile.

| Shapes, in pixels | Rates per shape |
| --- | --- |
| 3840×2160, 2160×3840, 4000×3000, 3000×4000, 3840×3840 | 24, 25, 30 |
| 2720×1530, 1530×2720, 2720×2040, 2040×2720, 2720×2720 | 24, 25, 30, 50, 60 |
| 1920×1080, 1080×1920, 1920×1440, 1440×1920, 1920×1920 | 24, 25, 30, 50, 60 |

Four additional hardware recordings held the requested rate in state 17,
returned a listed MP4, added an LRV, and preserved all previous entries.
The originals decoded as HEVC with stereo AAC at 48 kHz. Field 19 describes
the encoded square. Field 44 is the selected crop. Keep them distinct in
library details. A setting readback alone does not establish encoded size.

| Lens | Code | Selected crop | Encoded frame | Actual fps | Decoded frames |
| --- | ---: | --- | --- | ---: | ---: |
| Front | 167 | 3840×3840 | 4608×4608 | 29.97 | 96 |
| Front | 38 | 2720×1530 | 2880×2880 | 59.94 | 195 |
| Rear | 124 | 2160×3840 | 4608×4608 | 29.97 | 95 |
| Rear | 31 | 4000×3000 | 4608×4608 | 29.97 | 95 |

## Accessory discovery

The owner confirmed no guards were fitted. On this unit, method 8
returned the following in 360 HDR Photo, front and rear FreeFrame,
and 360 Video. Accessory settings were read only.

| Setting | Observed | Handling |
| --- | --- | --- |
| 49, 50 | No remote version or type, even when requested separately | Display missing data as unreported. This does not establish pairing state. |
| 103 | 6 | Preserve raw value. Reply body in hex `08 67 12 03 b8 06 06` |
| 150 | 4 | Preserve raw value. Reply body in hex `08 96 01 12 03 b0 09 04` |
| 110, 114, 198 | Not echoed in the discovery query | No firmware or link inference |

Recorded metadata field 68 was 6 on eight prior MP4 samples and all four
new clips. Keep the recording model with each code, including files on
mixed cards. Neither the unguarded observation nor the matching number
proves that setting 103 tracks physical lens guards. A controlled comparison
with known guards and a paired remote is still needed. No automatic
correction or accessory writes are enabled.

## Settings and restoration

- Normal Video resolution key 31 passed 72 readbacks, 16 in 360 and
  28 on each single lens including portrait. Code 0 is 3840×1920 at
  30 fps. See [the rate table and tests](../crates/cam/src/capture/x4.rs)
  for exact codes. The sweep changed 69 combinations and restored three.
  These were setting checks. The media checks below cover two 360 rates.
- White balance 5000 K, EV +0.3, manual ISO 400 at 1/200 s and return
  to auto were exercised. Restore the prior manual values before auto,
  which retains dormant axes. Snapshot key 24 separately on profiles
  6, 7 and 8. An extended sweep left ISO ceilings changed even after
  mode restoration. The specific trigger is unknown. Restoring the
  ceilings and checking 12 profiles in a fresh session matched baseline
  except for remaining capacity.
- Normal Video gamma key 18 changed between 0 and 2 on all lenses.
  Single-lens FOV key 33 changed between 2 and 13. No usable bitrate
  or extended color control was established from keys 32 and 35.
  Joystick behavior and the physical meaning of guard codes remain open.
- Single 360 timer 5 → 3 → 5 seconds. Photo size key 40 changed between
  12 and 11 in Single and Interval. Format key 25 changed between 3 and
  4 in Single. Burst changed between 15/1 and 5/1. TimeShift key 37
  changed between 0 and 10. Loop duration key 29 changed between 180 and
  60 seconds at 360 resolution 10 and on both single lenses at 24.
- Single Photo, Loop and FreeFrame on both lenses passed 24 reversible
  writes. White balance, EV and FOV changed to 5000 K, +0.3 and Dewarp
  in each. Photo timer changed from 5 to 3 seconds. Loop and FreeFrame
  changed from Standard to Vivid at 4K30. All original values read back.
- Use lapse options for spacing. Read the whole record again and preserve
  other fields. Interval exercised 3, 5 and 10 seconds. Timelapse at
  resolution 306 exercised 2, 5 and 10 seconds. The wire unit is ms.
- Presets are scoped by model and lens. A worker white balance write and
  preset restore, live preview, sensor changes, a photo and a short video
  succeeded on Windows. Automatic clock sync is excluded on X4.

## Real media

The tested firmware string in clips was v1.9.21_build5. Type 71 v3
calibration uses a 16000×6000 canvas. Each 8000×6000 half contains a
centered 6000 square. Account for the half stride and 1000 pixel inset.
The two real INSP checks exported 5888×2944 and 11904×5952 panoramas
and flat views. Mean absolute luma differences from the embedded preview
were 9.75 and 2.76 on a 255 scale.

8K30 and 5.7K30 INSV samples had two HEVC tracks, AAC, gyro and highlight
data. Both reported stream and category 0. The tested 3840-square/crop
5632 and 2880-square/crop 5760 layouts required reversed tracks to match
the preview. The [metadata predicate](../crates/media/src/insv.rs)
preserves raw fields. Luma errors were 3.28 and 1.77 with zero yaw shift.
USB and local shutter extraction agreed on the primary exposure.

## Reproduce

Start in idle 360 HDR Photo with more than 20% battery and 5 GB free.
Use one command at a time. The write checks attempt to restore HDR Photo
and the three ISO ceilings. Inspect settings after any interruption.
The capture check leaves a new photo and video on the card.

```sh
cargo run -p cam --example x4_worker -- --accessories
cargo run -p cam --example x4_worker -- --recent-shutters
cargo run -p cam --example x4_worker -- --verify-x4-writes --freeframe-rates
cargo run -p cam --example x4_worker -- --verify-x4-writes
cargo run -p cam --example x4_worker -- --verify-x4-writes --controls
cargo run -p cam --example x4_worker -- --verify-x4-writes --capture
cargo run -p cam --example x4_worker -- --verify-x4-writes --video-still
cargo run -p cam --example x4_worker -- --verify-x4-writes --freeframe-still
cargo run -p cam --example x4_worker -- --verify-x4-writes --loop-still
```

The accessories check only reads settings. The FreeFrame rate check assumes both lenses start at 4K30. The controls check cycles modes and checks available choices. It does
not start Loop. Only use the explicit loop test with a backed-up card.
The three still checks start from single-lens 4K30 settings
and each leave a recording and a still on the card. The FreeFrame check
temporarily selects 1080p30. For offline verification use a real 360 photo and a
marked 360 clip matching one of the two tested layouts.

```sh
tools/camera-test -p cam --lib x4
X5DESK_INSP=/path/to/photo.insp tools/camera-test -p app --bin x5desk real_insp -- --nocapture
X4_INSV=/path/to/clip.insv tools/camera-test -p app --bin x5desk real_x4_video -- --nocapture
```

## Extended checks on 2026-12-14 (v1.9.21, configuration 46)

- In 360 and front standard Video, key 24 accepted 800 and returned to
  3200 and 1600 respectively. Offer those ceilings only with a known
  nonzero starting value in Full Auto. Key 21 accepted manual 400 at
  1/200 s and shutter priority 1/100 s (ISO returned 0). Preview delivered
  28 or more video packets per 950 ms window after each change. Requesting
  ISO priority with both axes populated returned manual 800 instead.
  Restore both manual axes before Full Auto. Check inactive profiles too.
- Front Me Mode profile 22 key 62 round-tripped 1 → 2 → 1 (Me, Torch,
  Me). This is a framing selection. Subject acquisition remains unverified.
- Front 4K30, four short clips in order, measured video rates in Mbit/s
  were 30.890 (baseline), 29.605 (key 32 set to 10485760), 30.255
  (80000000) and 30.852 (0). No scalar returned for key 32. Global 66
  read 0 despite HEVC Main video. Audio was AAC LC stereo at 48 kHz.
  Global 4/5 returned no values. Metadata 61 was 8 (reserved), insufficient
  to identify the microphone or wind mode.
- Start reply took 10–21 ms, first observed recording state 40–61 ms,
  stop reply 1928–2111 ms. These are host observations, not frame times.
  Five batches of six key 29 reads over 67 s gave a first-to-last median
  midpoint offset change of +1.3 ms, inside transport uncertainty.
- Single PureShot returned in 3822 ms and was listed by 4386 ms. Read a
  2560×1280 thumbnail, downloaded 11161871 bytes, then removed only the
  unique new reply URI after comparing both inventories. All 166 prior
  entries remained. Favorites read (201) twice returned status 400.
- HDR PureShot RAW (25 = 4) accepted bracket counts 5, 7 and 3 (27).
  **Do not repeat the RAW shutter test.** A Single request with format 4
  at 3 brackets timed out after 90 s. A fresh connection still saw state
  5 (HDR shooting), elapsed 1, and no new main entry after two minutes.
  Require echoed PureShot (25 = 3) before enabling the HDR shutter.
- Windows BLE saw one advertiser with both X4 in its name and service
  BE80 during USB control. Global 97 read 1. Wi-Fi settings 36 reported
  channel 36, mode 0, state 1. No X4 SSID was observed on the PC. These
  checks did not pair, join a network, wake the camera or test streaming.
- A single empty CancelCapture (6) was acknowledged while the same HDR
  shot was stuck, but state remained 5. Do not infer idle from that reply.
  After recovery verify profile 8 format 3, brackets 0 and ISO ceiling
  3200, then compare the lens-specific and full profile surveys.
- **Recovery verified later that night.** The operator manually restarted
  the X4. Windows saw storage followed by USB control, a reset media
  clock and two independent idle sessions. Format 4, brackets 3 and ISO
  ceiling 1600 persisted. Restoring format 3 cleared brackets to 0.
  Restored key 24 to 3200 separately. No software reboot was demonstrated.
- After restart the main list dropped from 166 to 154 unique paths with
  the same 208978837504 bytes free. The 96 metadata paths, 55 LRV files
  and 3 DNG files account for 154. There is no pre-restart path manifest
  to identify the difference. Do not infer either deletion or preservation
  from the counts. Save a private manifest before future restart tests.
- In 360 Video key 46 read true → false → true. This verifies metering
  readback only. Starlapse manual ISO 400 returned 30 → 10 → 30 seconds.
  After this sequence profile 8 key 24 again read 1600. Restored 3200
  and confirmed all 12 survey profiles and 8 single-lens snapshots
  matched baseline apart from remaining capacity. No shutter retried.

## Windows wireless bench with USB still attached (2026-12-14)

Tom's Windows 11 PC found exactly one X4 name with service BE80. The
six-character suffix matched the 5 GHz SSID at 5180 MHz on two scans.
Manufacturer record 1A2B reported timer byte 255 and version 1 even
while the network was visible. Do not infer AP availability from that
byte alone. Windows permitted temporary Wi-Fi radio use. The original
software-off state was restored and Ethernet remained the default route.

BE81 read/write and BE83 read each returned four bytes on read. BE82
notification subscription succeeded. No greeting or protocol replies
arrived for the V1 identity request, its CRC16 wrapper, or a sync probe.
This is GATT connectivity only. No authorization, Wi-Fi association,
camera status or preview was confirmed over wireless. After these tests
Windows still enumerated the USB device, but V1 USB sync stopped
answering. Clearing the WinUSB pipes did not recover it. Causality is
unknown. No further shutter commands were sent.

## Windows wireless bench with USB disconnected (2026-12-17)

Two consecutive runs of the separate Windows diagnostic succeeded with
one awake X4. Start with the phone app closed and watch the camera for
approval. Keep the same local client ID between runs. Never log the ID,
serial or Wi-Fi password.

1. Discover the X4 by name and BE80, subscribe to BE82, wait for the
   greeting and check identity. Command 39 returned 1 on the first run.
   After camera approval the client could read status. On reconnect it
   returned 0 without another prompt, even though Windows reported no
   Bluetooth pairing. Persistence across power cycles is untested.
2. Read setting 36, send command 33 and reread 36. Both runs found the
   exact advertised network at 5180 MHz. Bind TCP to the Wi-Fi adapter
   and connect to 192.168.42.1 port 6666. Repeat identity and authorization
   checks. Both TCP sessions returned 0 for command 39.
3. BLE and TCP agreed on photo 1, video 100, lens 3 and idle capture 0.
   Each TCP run started preview, counted 45 video packets (type 1,
   stream 32), acknowledged preview stop and restored Windows Wi-Fi to
   its original off state.

This verifies packet delivery only. Neither run decoded frames, started
recording or tested wake from power-off. The earlier USB-attached failure
does not isolate USB as the cause.

## Wireless on wall power (2026-12-17)

A separate test build read setting 11 on BLE and TCP. Power was 1
(adapter), level rose from 96 to 97 and scale was 0. Do not divide by
that scale. Setting 97 returned 1. With the same preview request, the
Windows test stripped V1 padding and concatenated stream 32 payloads
from byte 16. Local FFmpeg decoded all 45 frames with -xerror, H.264
High 2880×1440. The temporary preview was removed.

Normal recording needs a mode check. In HDR Photo (40=1, 41=100),
method 4 returned success but status stayed idle for four samples and
stop returned no file. Use method 7 (global settings), not 9 (profile
parameters), to set key 41 to Normal. A mistaken method 9 attempt left
the mode unchanged. Subsequent photo resolution reads for default,
HDR and Single were 11, 11 and 12. No pre-test resolution snapshot.

- Verify idle and 40=100, 41=0, 82=3. Send 4 with body 08 01.
- Method 15 returned recording state 1 at elapsed 0, 1, 2 and 3 s.
  Method 5 with body 10 01 returned a nonempty file URI. The recorded
  clip itself was not downloaded or decoded.
- After idle readback, restore key 40 to HDR Photo without firing the
  shutter. Verified 40=1, 41=100, 82=3 and Windows Wi-Fi off.

One BLE attempt ended with ObjectDisposedException before Wi-Fi
association. A subsequent connection succeeded without reapproval.

## X4 power controls (2026-12-18)

For unattended tests on the wall charger, note the old value, then use
Settings → Auto Power Off → Never. Leave Screen Auto Sleep enabled.
Restore the old timeout after testing. The [X4 manual](https://onlinemanual.insta360.com/x4/en-us/operating-tutorials/step/auto-sleep)
lists 3, 5 and 15 minutes plus Never. Wall power alone did not guarantee
continued reachability. The cause of the loss of contact is unknown.

Read global settings individually with method 8. Preserve missing values.
Key 97 is Bluetooth wake (1 = on, previously read on this X4). Key 54
is standby_duration in the reference schema. Its relationship to Auto
Power Off, units and sentinel for Never are unverified on X4. Compare
readbacks after changing only that menu option before attempting any
write. Do not assume zero means Never. Method 56 requires a working
session and cannot reach a camera that has disappeared from Bluetooth.

The [official wake workflow](https://onlinemanual.insta360.com/app/en-us/operation-tutorial/camera-connection/bluetooth-wakeup)
for the X series requires a prior connection in the iOS app with wake
enabled and that camera selected last. A Windows client authorization
does not establish these prerequisites.

Windows reported Started for targeted ORBIT broadcasts with the saved
X4 suffix, both the 24-byte project format and a 23-byte variant. Neither
45-second trial yielded a matching BLE advertisement. Wi-Fi scans during
the 24-byte trial found no X4. No independent RF capture or physical
confirmation of camera state was available. This does not establish
that the camera was off or that Windows wake is impossible.

## X4 wireless power and preview restarts (2026-12-20)

The operator reported selecting Auto Power Off → Never. On BLE and Wi-Fi,
method 8 with a single key returned the following results.

| Request body (hex) | Key echoed | Settings length | Value |
|---|---|---:|---|
| 08 61 | yes | 3 | Bluetooth wake 1 |
| 08 36 | no | 0 | standby duration absent |

BLE repeated these results after disconnecting Wi-Fi. Power type was 0
and level 100 with scale 0 on both transports. Preserve the absent key.
This does not establish how to write Never. No power setting was changed.

With the X4 idle in 360 Single Photo, method 7 with body `08 29 12 00`
selected standard Video (40/41/82 read back 100/0/3). Body `08 28 12 00`
restored Single Photo (0/100/3). Verified independently over BLE and
Wi-Fi, then checked the restored mode and idle status on a fresh BLE link.

One 30 s photo-mode preview returned 887 video packets. A second Wi-Fi
session started, stopped and restarted preview in Video mode (297 and 295
packets in two 10 s windows). Maximum arrival gaps including startup were
486, 165 and 175 ms. No video timestamp went backwards within a run.
Each stop left capture idle and the same 112 video paths in memory.
These were packet checks without recording, saving or decoding the stream.

## X4 Wi-Fi recording with live preview (2026-12-20)

Windows 11, X4 v1.9.21, same paired BLE client and TCP handoff as above.
Three short standard 360° recordings on one camera. Read back both mode
banks and lens before recording. Restore Single Photo only after idle.

- Preview first, then record and stop with preview running. The first
  recording returned 100 stream-32 packets in 4.3 s. A repeat using the
  phone's identity query before both writes returned 78 in 3.5 s. The
  largest gaps were 959 and 961 ms near start. After stop the stream
  continued without a restart. No backwards timestamps within windows.
- Record first, then start and stop preview. Received 94 packets in 3.1 s.
  Method 15 still reported state 1 at elapsed 3 s after preview stopped.
  Method 5 then stopped the recording. Keep the two stop actions separate.
- Video inventory grew 112 → 114 → 116 → 118. Each prior set was retained.
  The first check expected one path and failed. The next two compared the
  difference directly. Each added a VID slot 00 INSV matching the stop URI
  and an LRV slot 01 proxy. Count logical shots separately from paths.
  The originals were left on the card and were not decoded.
- Separately, closed TCP without method 2 during an idle photo preview.
  A fresh BLE and Wi-Fi handoff found idle, 114 paths and zero unsolicited
  video packets before requesting preview. A new preview returned 67
  packets in 2.3 s and stopped cleanly. Disconnect during recording remains
  untested.

### Wireless album

Method 13 with media 2, offsets 0 through 160 and limit 20 listed 162
distinct video and photo paths. Method 11 with URI field 1, kind 2 and
field 3 containing hex 12 00 returned status 200, payload type **1**
(binary) at V1 byte 9. A parser requiring type 2 for every reply rejects
these. Accept binary for the outstanding thumbnail sequence only. Validate
the 40-byte header and exact NV12 length before rendering.

| Extension | Width × height | Payload bytes |
|---|---:|---:|
| INSV | 1280 × 640 | 1228840 |
| INSP | 1024 × 576 | 884776 |
| JPG | 576 × 1024 | 884776 |
| LRV | 768 × 576 | 663592 |

One sample per extension, checked in RAM on the Windows host. Dimensions
can vary. The 118 video paths were unchanged across the read.

### Standalone BLE recording

A fourth short recording used the authorized BLE connection alone for
mode selection, start, six status reads, stop and mode restoration.
Elapsed seconds were 0, 0, 1, 2, 3, 3 in state 1. Stop returned an INSV.
Only then did Windows join camera Wi-Fi. The 120-path video inventory
contained the returned filename and the X4 was idle in Single Photo.
This is bench evidence for future Bluetooth-only controls.

### Wi-Fi settings readback

On standard 360° Video (rate 167), method 10 profile 7 read keys
7, 39, 21, 31 and 18. Method 9 set EV +0.3 (key 7, zigzag 6) and
5000 K (39) independently. Both read back immediately. Each restore
used its key and an empty parameter message. The profile payload after
each restore and separate ISO ceiling (24) at the end matched baseline
byte for byte. Returned to idle Single Photo, Windows Wi-Fi off.

## Wireless field matrix — X4 v1.9.21, configuration 46

Windows 11, one X4, December 20, 2026. Method 83 kind 3 returned /CONF
version 46. Each capture below used a fresh status check. All controls
were exercised locally on the camera network. Phone testing is separate.

| Operation | Evidence | Limit |
|---|---|---|
| Recover recording | Closed TCP in state 1. Reauthorized a new socket on the same AP. Elapsed 2 → 3 seconds, one Stop, receipt listed. Video paths 124 → 126, prior set preserved. | No radio power loss. Do not replay Start. |
| BLE adjustments | Profile 7 EV +0.3, WB 5000 K, Vivid 2, 8K25 code 166 independently read back. Each restored the original keys 7/39/21/31/18/24, including 8K30 and ISO ceiling 3200. | These are reversible settings checks. |
| Single PureShot | Profile 6, format 3, resolution 12, HDR off. Method 3 body hex 20 03 returned INSP in 3932 ms with timer 5. Size field zero. | Do not rely on a camera countdown or that size field. |
| Transfer | Active Wi-Fi session, HTTP port 80. Range 0–262143 and remainder matched a full 11722201-byte INSP. Another GET closed after 524288 bytes. A 206 from that offset reconstructed the entire 11435219-byte file exactly. | Verified in memory, no on-camera checksum. |
| High frame rate | Standard 360° Video key 31 set to 250, recording state 1, INSV. Restored 167 and compared profile. | Use 4K100 for slow playback. No dedicated slow-motion write. |
| Front lens | Commands 65 and 66 and global 82 agreed on Front 1. Standard 24 and FreeFrame 24 produced MP4, states 1 and 17. | Each had a new receipt and proxy. |
| Timelapse | Lens 3, video mode 2. Method 17 mode 1 reported 2000 ms, duration 0. Methods 22/23, state 2, elapsed 19 seconds. New receipt present. | Interval unchanged. |
| BLE to Wi-Fi | Requested AP over BLE before starting on BLE. New Wi-Fi session found recording at 7 seconds. Ran preview for 5.2 seconds, 156 packets, max gap 80 ms. Stopped preview then recording at elapsed 12. Receipt listed, idle restored. | Test did not turn on the AP mid-take. |
| Controller interval and brackets | Three Single PureShots at 8.5-second scheduled spacing with timer 0 and EV −0.3, 0 and +0.3. All three receipts matched the entire inventory delta. Restored timer 5 and original EV. | Schedule checks preceded shutter preflight. No sensor-level timing claim. |

Advanced video inventory progressed 126 → 128 → 130 → 132 → 134.
Each step retained all previous paths. Handoff brought the count to 136.

### Telemetry and capability interpretation

Battery 11 reported 100 with power type 0 throughout. Storage 20 fell from
208282845184 to 207719235584 free bytes. Temperature 77 reported raw 0.
Do not present this as degrees. Global 9/10 were absent. Profile 7 key 41
reported 9989 in standard Video. In Single Photo every queried profile
reported 39517, so interpret capacity in the active mode only. These are
estimates, not measured continuous recording limits.

Profiles 6, 7, 2, 16, 21, 3, 4, 8, 9, 12, 17, 18 and 63 echoed the
same keys 7/18/21/24/25/26/31/32/33/35/39/40/41/77. Even profile 21
echoed keys while returning a zero/default resolution. Use the camera
configuration and verified mode, readback and recording results above.
An echo alone cannot qualify a profile, bitrate control or slow-motion mode.

### Sustained preview and recorded tracks

Six 30-second windows on one idle Wi-Fi connection returned 899, 901,
900, 900, 900 and 898 stream-32 packets. Maximum arrival gap within
the windows was 128 ms. No timestamp regressions within a window.
Status and power were read between windows. Inventory remained unchanged
after preview stop. This does not test overnight reliability.

On the same Windows host, ranged reads of the latest test files located
the ISO BMFF moov box. Dimensions come from the video sample entry.
Sample counts and rates use stts deltas and the mdhd time scale. These
are track-level checks, not frame decodes. The FreeFrame MP4 was located
separately because a VID-only filename filter missed it.

| Take | Video tracks | Coded size per track | Samples per track | fps |
|---|---:|---|---:|---:|
| TCP recovery | 2 | 3840×3840 | 102 | 29.970 |
| High rate | 2 | 1920×1920 | 362 | 100.000 |
| Single lens | 1 | 3840×2160 | 80 | 29.970 |
| FreeFrame | 1 | 4608×4608 | 102 | 29.970 |
| Timelapse | 2 | 5632×5632 | 9 | 29.970 |
| BLE handoff | 2 | 3840×3840 | 392 | 29.970 |

The shared mobile controller repeated the four BLE adjustments via a
Windows GATT relay. In profile 7, exposure key 21 had program 5 (Full
Auto), ISO 200 and shutter 1/100. The controller initially treated these
retained numbers as manual exposure and blocked the rate edit. Using the
program field on the qualified X4 allowed 167 → 166 → 167 without writing
key 21. A final independent BLE read confirmed idle 360 Single Photo.
