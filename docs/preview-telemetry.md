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
