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

The X5's version-1 framing (`syNceNdinS` sync) gets no session. The X6 frames everything as:

```
offset  size  field
0       4     magic "UCD2"
4       1     version, 1
5       1     header length, 0x0c (12)
6       1     type
7       1     counter, wraps at 256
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
- A host heartbeat with a correct check (type 05, any counter, no payload) gets one type-05 reply about 10 ms later,
  on top of the camera's own once-a-second ticks. Echoing the camera's packets back makes a ping-pong at about
  8 ms per round trip.
- Packets with a wrong check, and non-`UCD2` bytes, get no reply of their own.
- On one connection, passive listening followed by heartbeat writes produced interrupt status but no bulk replies
  across four runs. Reconnecting and sending a heartbeat immediately worked. The cause is unknown. The probe's
  `hb` mode now sends immediately, then once per second.

## Read-only control session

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

The Camera screen polls every three seconds through `link::x6::Session`. This handle deliberately exposes only
reads. It bypasses X5 clock sync and capture setup. Import still uses U-disk. To repeat the live checks, close any
other client and select Control with Android on the camera. Run these one at a time from the workspace root.

```sh
X6_USB=1 cargo test -p link --lib x6::real_x6 -- --nocapture
X6_USB=1 cargo test -p app --bin x5desk camera::x6_status::live_monitor
```

## Not known yet

- Behaviour on other firmware, startup timing on a cold plug, and the meaning of interrupt endpoint `0x82`.
- Live stream and file tunnel framing, capture commands and settings writes. A capture of the official app
  performing the intended operation would help verify these before enabling them.

## The probe

`tools/x6probe` (standalone, not part of the workspace): `cargo run -- <mode> [secs=n] [raw=<hex>]…` from that
folder, modes `listen`, `x5`, `echo`, `echo-seq`, `hb`; it prints interrupts, outgoing packets and up to 512 bytes per bulk read.
`cargo test` checks captured heartbeats and the notification layout.
