# Live preview exposure and framing packets

Measured over Android control USB on X5 v1.14.21 and X6 v1.4.165,
2026-12-13. These are observations for particular modes. Byte offsets
below start at the payload of a type 1 stream packet, after the kind
and outer camera timestamp. All numbers are little endian.

The Capture panel matches readings to the displayed picture by exact
camera timestamp in milliseconds, allowing packets on either side of the
picture. It keeps at most 96 entries and expires them after 500 ms.
A fresh, valid X6 pair takes precedence over the single shutter reading.
Never carry exposure forward to another timestamp. These are live readings.
Use the saved original for recorded exposure.

## Preview video, kind 0x20

The packet payload is an Annex-B access unit. In FreeFrame 4K30 the
X5 sent H.264 and the X6 sent HEVC. Start a fresh decoder on a stream
change. Look for HEVC VPS, SPS and PPS together (NAL types 32, 33, 34)
before identifying HEVC. A single H.264 slice can look like one of
these types. Wait for a decodable keyframe.

## Shutter, kind 0x40

| Camera | Payload | Interpretation |
|---|---:|---|
| X5 | 32 bytes | First eight bytes 75 35 0d 00 00 00 00 00 hex. Offset 8 is u64 outer timestamp. Offset 16 is f64 seconds. Last eight bytes unresolved. |
| X6 | 8 bytes | Offset 0 is f64 seconds. |

Discard zero timestamps, mismatched embedded times, nonfinite, zero,
negative or implausible shutter values. The display converts seconds
to milliseconds. Standard 360 Video was tested at 4K30, along with X5
PureVideo and X6 Front FreeFrame. The X5 shutter can remain at the last
manual setting in a settings read even after selecting automatic exposure.
Use packet data for the live value. To restore a stored manual preference
on X5, reapply the saved manual shutter and ISO before restoring automatic
exposure. Verify both the temporary and original profiles afterwards.

## X6 dual channel exposure, kind 0x84

In 360 standard Video at 4K30, Normal color, the following 1,353-byte
variant was observed. Read both channel blocks before displaying either.

| Offset | Type | Meaning or observed value |
|---|---|---|
| 0 | u64 | Must equal the nonzero outer timestamp |
| 8 | four bytes | 00 02 40 05 hex |
| 12 | u32 | Another clock-like word. Do not join on this value |
| 16 | u32 | 5 |
| 20 and 44 | f32 | A and B shutter time in milliseconds |
| 24 and 48 | u32 | 16 times corresponding ISO |
| 28 and 52 | f32 | Repeated shutter time |
| 32 and 56 | u32 | A and B ISO |

Require exact agreement between duplicate values. Do not assume a physical
Front or Rear lens from A or B. Ignore 1,009-byte startup packets, zero
headers, incomplete pairs and unknown layouts. X6 8K50 I-Log and Front
FreeFrame both sent 1,353-byte packets with zero headers in a separate
test. X5 sent a different 229-byte variant in Adaptive. The layout above
does not apply to those streams.

### Controlled sweep

Each camera was put in 360 standard Video at 4K30 with HDR preference off.
The camera read back the requested manual exposure in all four cases.
The worker stopped preview between changes. No recording was requested
during this sweep. Each row uses the last 45 shutter packets, rounded.

| Requested shutter | Requested ISO | X5 ms | X6 ms | X6 ISO A / B |
|---|---:|---:|---:|---|
| 1/100 | 400 | 10 | 10 | 400 / 400 |
| 1/100 | 800 | 10 | 10 | 800 / 800 |
| 1/200 | 800 | 5 | 5 | 800 / 800 |
| 1/50 | 200 | 20 | 20 | 200 / 200 |

Across Auto and the four manual X6 runs, 713 timestamps had both a valid
0x84 and a 0x40 packet. Channel A agreed with 0x40 to within 0.001 ms
in every case. Auto also produced distinct values, including A at 24.99 ms
and ISO 117 with B at 33.048 ms and ISO 154. This establishes separate
reported values. Independent manual writes remain unverified.

## InstaFrame, kind 0x83

The observed payload is 72 bytes. The first u64 repeats the outer timestamp.
Two u32 words follow at offsets 8 and 12. They were (0, 0) on X5 and
(6, 0) on X6. The remaining 14 f32 values start at byte 16.
In a stationary run all 410 X5 and 403 X6 packets had matching timestamps.
The vector at bytes 24 through 39 had norm within 0.00000005 of one
in both samples. This is consistent with an orientation quaternion.
The axis order, coordinate convention and relation to subject tracking
are unknown. The cameras were stationary. These packets alone cannot
establish a tracking lock.

Use the [paired preview command](paired-usb.md) to inspect each stream.
The parser is in `crates/link/src/telemetry.rs`. For offline checks run
`cargo test -p link --lib telemetry`.

### InstaFrame field of view

USB tests on 2026-12-13 covered the following two configurations. Capture
checks the model, firmware, lens, active sensor, mode and current values
before writing. Only offer changes while idle. The raw resolution field
is a profile identifier here. It does not establish encoded dimensions.

| Camera | /CONF | Lens | Resolution 31 | FOV 33 | Zoom 53 | Horizon 70 | Starting angle 81 |
|---|---:|---|---:|---:|---:|---:|---:|
| X5 v1.14.21 | 71 | Both | 0 | 14 | 0 | 2 | 135° |
| X6 v1.4.165 | 37 | Front | 43 | 14 | 1 | 0 | 110° |

1. Confirm video mode 15, no photo mode, stitching off and capture state 0.
   Read profile 64 (VideoGimbal) with keys 31, 33, 53, 70 and 81.
   Require all five keys in the response. Preserve the raw integers,
   including X5 horizon 2 and X6 resolution 43.
2. Check the current and requested angles. Both tested profiles offered
   80°, 110° and 160° in the default list for `fov_type_slide`. The X5
   also returned 135° on entry and accepted 135° again on restoration.
   Other aspect ratios have different lists. Avoid writing resolution.
3. Write profile 64 with **only** key 81 and the angle in degrees.
   Standard Video uses profile 7 and different choices. Refresh the mode,
   lens and parameters and check the response. After a timeout, read again
   without repeating the write. Restore the saved angle before leaving
   the mode during tests.

In separate tests with restarted and continuous preview, the first two
floats varied together. These are representative stable readings.

| Setting | X5 offsets 16, 20 | X6 offsets 16, 20 |
|---|---|---|
| 80° | 1.396262, 0 | 1.396263, 0 |
| 110° | 1.628071, 0.199952 | 1.628010, 0.200000 |
| 135° | 1.631499, 0.486749 | untested |
| 160° | 1.634897, 0.749971 | 1.634868, 0.750000 |

Converting the first float from radians alone gives incorrect angles at
110° and above. Both hosts confirmed changes through the Capture worker
and returned to the original profiles. Native subject lock remains open.

### Unassigned InstaFrame values during angle changes

The preview worker reports RAW83 minima and maxima for the eight f32
values at offsets 40 through 68 inclusive. The two arrays use the same
offset order. Only valid packets with an exact video timestamp match
contribute. A range contains no sequence information. Do not interpret
a moving value or a nonzero header as subject lock.

In a stationary X6 Front session without a remote, the angle sequence
was 110 → 160 → 80 → 110 → 80 → 160 → 110 degrees. Preview stayed
open throughout. Sampling began after each setting settled. All 605
sampled timestamps were distinct. The header stayed (6, 0).
Representative values from the first visit to each angle follow.

| Angle | Samples across visits | Offset 40 | Offset 44 |
|---|---:|---:|---:|
| 80° | 177 | 0.998438 | 0.335341 |
| 110° | 250 | 0.998438 | 0.408934 |
| 160° | 178 | 0.841949 | 0.450593 |

Offsets 48 and 52 stayed near 1/640 and 1/360. The remaining four
values were 0, 1, 0, 0. In an earlier session, 110° gave about 0.753
and 0.504 at offsets 40 and 44. These are neither fixed angle constants
nor evidence of a particular coordinate convention. On this bench,
a separate solo preview matched 165 of 165 packets to 110° and all
166 decoded preview frames were dark. No recorded media was needed.

For a future tracking comparison, hold the angle, camera position and
light fixed. Compare a stationary scene, a moving subject without lock,
a confirmed lock and release. Repeat the motion and verify the actual
recorded framing. Use the same mode for every profile snapshot.

### Recorded InstaFrame output

Seven new stationary USB tests on 2026-12-13 confirmed progressively
wider framing in the saved MP4s. Both cameras were restored after each
series. Configure the angle **before** recording with preview off.
We requested six seconds on X5 and twelve on X6. Each original and its
LRV decoded with scene contrast throughout. X5 metadata reported
3840 × 2176 and **zero** frames on all four takes. Count actual video
samples or decode the file. X6 metadata reported 3840 × 2160 and its
frame counts agreed with the decoder.

| Camera | Angle | Decoded frames per file | Relative image scale | Inliers / matches |
|---|---:|---:|---:|---:|
| X5 | 80° | 117 | 1.0000 | reference |
| X5 | 110° | 120 | 0.6385 | 68 / 83 |
| X5 | 135° | 123 | 0.4926 | 55 / 66 |
| X5 | 160° | 122 | 0.4083 | 34 / 45 |
| X6 | 80° | 389 | 1.0000 | reference |
| X6 | 110° | 391 | 0.6457 | 335 / 362 |
| X6 | 160° | 391 | 0.4337 | 147 / 177 |

Run `python3 tools/check-instaframe.py 80.mp4 110.mp4 160.mp4` with
originals from one fixed camera in a textured, stationary scene. Add
135.mp4 before 160.mp4 for the X5. Requires FFmpeg, NumPy and OpenCV
with SIFT. At 1.4 seconds the checker scales each sample to 480 × 270,
matches features to the narrowest picture and fits translation, rotation
and scale with RANSAC. The scene and lens distortion affect scale.
This verifies relative widening only. It cannot establish the absolute
optical angle, correct tracking or reliable recording in every session.

An earlier X6 original and its proxy each decoded to 391 black frames at
128 × 64 gray. In the new tests every frame had a luma range of at least
20 on the same scale, including the 110° take made without an angle
write after entering the mode. The cause of the earlier failure remains
unknown. Check the picture even when duration and frame count look right.

## X5 paired shutter, kind 0x84

On X5 v1.14.21, accept this variant only at 229 bytes with the outer
timestamp repeated as u64 at offset 0, header bytes 00 02 dc 00 at
offset 8 and u32 value 4 at offset 16. Ignore 12,802-byte startup data.
Read positive finite f32 shutter times in milliseconds at 20 and 44.
The words at 28 and 52 can differ substantially. They are not copies.

In 360 standard Video 8K30 with the HDR preference on, u32 values at
24 and 48 matched the ISO readback on all 134 valid packets per case.

| Manual shutter | ISO requested | Channel A | Channel B |
|---|---:|---|---|
| 1/100 | 400 | 10 ms, ISO 400 | 10 ms, ISO 400 |
| 1/100 | 800 | 10 ms, ISO 800 | 10 ms, ISO 800 |
| 1/200 | 800 | 5 ms, ISO 800 | 5 ms, ISO 800 |
| 1/100 | 200 | 10 ms, ISO 200 | 10 ms, ISO 200 |

Keep those two words raw for PureVideo. The Capture panel labels them
as ISO only for the tested 8K30 profile with HDR enabled. At 4K30 the
X5 sometimes supplied only 0x40. A single shutter is shown in that case.

## Simultaneous recording and preview

Six additional short recordings were compared with live packet data
during the same take. The table uses 0x84 timestamps within half a
nominal frame of the exposure record range, rounded to the nearest
record by camera time. Comparisons used a 0.001 ms shutter tolerance.
Offsets are median preview timestamp minus record 4 timestamp.
The 4K30 X5 run had only 0x40 and is listed separately.

| Camera and mode | Matched packets | Offset | A / B median ms |
|---|---:|---:|---|
| X5 360 Video 8K30 | 134 | −0.52 ms | 29.999 / 29.999 |
| X5 360 PureVideo 8K30 | 133 | −0.50 ms | 9.987 / 19.992 |
| X6 360 Video 4K30 | 262 | −7.50 ms | 33.118 / 33.088 |
| X6 360 Video 8K30 | 263 | −7.50 ms | 33.118 / 33.088 |
| X6 360 Video 8K50 | 535 | −4.64 ms | 16.660 / 16.660 |

X5 360 standard 4K30 had 132 overlapping 0x40 samples, each matching
both recorded values near 29.997 ms. Where the two shutters differed,
channel A matched record 12 and B matched record 4 for all 658 overlapping
paired samples. Equal readings cannot establish order. Most of the matched
values were steady, so these comparisons cannot prove exact frame phase
or establish a universal correction. Keep the channels labeled A and B.

There can be more metadata than preview frames. In the X6 8K50 session,
403 of 672 valid auxiliary timestamps had a video packet. In X5 PureVideo,
0x40 sometimes agreed with A and sometimes B. Do not assign it a fixed
lens. Before recording, both live PureVideo shutters were about 30 ms.
They diverged after the recording began. A preview reading cannot predict
the next recording.

## Portable examples

The seven captured examples in `preview-examples.json` are also available
under `preview_examples` in the generated API JSON. The outer timestamp is
in milliseconds. Kind is a decimal byte. Decode `prefix_hex` from hex.
For kind 132 only the first 60 bytes were retained. Pad to `payload_length`
for an offline parser test. The remainder is unknown and must be ignored.
The other examples contain the full payload. Run
`cargo test -p app --bin x5desk captured_preview_packets_match_api_examples`
to check each example against the Rust decoder.

## Single-lens FreeFrame

On X6 Rear at landscape 4K30, MegaView, horizon on, the 1,353-byte
0x84 payload can have the same header and duplicate layout as 360
Video. Channel A tracked the active exposure. Channel B kept reporting
33.048 ms and ISO 173 as A went through ISO 200, 400, 800 and back to
200 at 10 ms. Both copies of B agreed, so internal consistency alone
does not identify a live channel.

For this Rear profile only, join 0x20, 0x40 and validated 0x84 by
exact outer timestamp. Show A when its shutter agrees with 0x40 to
within 0.001 ms. Otherwise use only 0x40. Never display channel B in
this mode. On Front use 0x40 alone. X5 FreeFrame 4K30 also uses only
0x40. The single-lens path ignores dual-lens packets that previously
could displace a valid shutter reading in the cache.

On each Rear camera, the final 40 matched readings in each of three
runs (120 per camera) agreed with manual settings. The combinations
were 5 ms at ISO 400, 20 ms at ISO 200, and 10 ms at ISO 800.
These checks validate X5 shutter and X6 shutter plus ISO. Startup
frames can lack data. The first X6 run had 107 readings for 153
video timestamps.

### Visible changes in the preview

2026-12-13, landscape 4K30 MegaView, horizon on. Each setting was
held through a 3.5 s preview. The test decoded access units in memory,
area-scaled pictures to 32 × 18 RGB and averaged the last 20 frames.
Brightness below is 0.2126 R + 0.7152 G + 0.0722 B on an 8-bit scale.
Each camera viewed a different scene. Compare changes within a row.
These are preview observations, without a calibrated target.

| Body and lens | Brightness at ISO 200 → 400 → 800 → 200 | R/B at 3200 → 5000 → 6400 → 3200 K |
|---|---|---|
| X5 Front | 2.59 → 3.20 → 3.76 → 2.59 | 0.81 → 0.99 → 1.28 → 0.81 |
| X5 Rear | 2.44 → 3.12 → 3.65 → 2.45 | 0.81 → 0.98 → 1.24 → 0.82 |
| X6 Front | 31.04 → 43.40 → 61.30 → 30.99 | 1.08 → 1.79 → 2.17 → 1.08 |
| X6 Rear | 26.27 → 34.39 → 49.80 → 25.66 | 1.09 → 1.73 → 1.98 → 1.10 |

Shutter stayed at 10 ms. White balance tests used ISO 200. On Rear
the test also selected Auto after each extreme. X6 returned to R/B
1.14 and 1.15. X5 gave 1.10 and 0.64 in the very dark scene, so no
claim of stable Auto convergence there.

In Auto exposure, setting EV to 0 → −0.3 → +0.3 → 0 yielded
brightness 93.80 → 90.08 → 98.07 → 93.11 on X6 Front and
88.49 → 83.31 → 92.46 → 87.80 on Rear. X5 reported the selected
compensation but its image response was inconclusive in low light.

### Priority programs

On 2026-12-13 both cameras used FreeFrame 4K30 landscape with MegaView
and horizon on. The Capture worker changed the priority program,
fixed axis, WB and EV in a 12-step sequence on each Front lens.
Separate profile reads matched each step. These preview measurements
used the brightness and color method above on X5 Front and X6 Rear.

At 5000 K, EV followed 0 → −1 → +1 → 0.

| Camera | Fixed setting | Brightness | Shutter ms |
|---|---|---|---|
| X5 | ISO 3200 | 5.04 → 4.73 → 5.01 → 5.16 | 30.092 → 19.417 → 28.542 → 29.950 |
| X5 | 1/100 s | 5.64 → 5.72 → 5.51 → 5.70 | 10 throughout |
| X6 | ISO 3200 | 78.80 → 63.96 → 91.71 → 78.73 | 1.636 → 0.865 → 2.528 → 1.645 |
| X6 | 1/100 s | 78.85 → 64.52 → 92.07 → 78.49 | 10 throughout |

X6 Rear held ISO 3200 in ISO priority. In shutter priority the median
ISO readings from the last 40 matched packets were 499, 279, 800
and 516. X5 Front was near black. Its −1 EV shutter shortened in ISO
priority. Its shutter priority brightness response was inconclusive.

At zero EV, WB followed 3200 → 6400 → 3200 K. The red/blue ratio
increased and returned close to baseline in all four cases.

| Camera | ISO 3200 | 1/100 s |
|---|---|---|
| X5 Front | 0.561 → 1.030 → 0.565 | 0.599 → 1.163 → 0.601 |
| X6 Rear | 1.146 → 2.809 → 1.149 | 1.160 → 2.897 → 1.159 |

A second X5 Front test deliberately used larger negative EV steps
in the dim scene. At ISO 6400 the shutter moved through 15.04,
3.03, 4.72 and 12.03 ms for EV 0, −4, −2 and 0. At fixed 1/40 s
the corresponding brightness readings were 6.00, 3.13, 3.43 and
4.67. The return value drifted and the image was very dark. These
observations support a response without establishing its accuracy.
