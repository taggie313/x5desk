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
8       4     payload length, u32 LE (guess: 0 in every heartbeat; 15 in the one type-04 packet seen)
12      4     check, u32 LE
16      n     payload
```

**Check.** CRC-32 with polynomial `0x04c11db7`, MSB first, over the 12 header bytes followed by 12 more bytes that
never go over the wire, stored little-endian. The init, final XOR and those 12 bytes fold into one constant:
`check = crc_linear(header ‖ 0×12) ^ 0x82356c85`. This was fitted on one heartbeat and then matched all 1961 heartbeats
captured, across every counter value. It does **not** match the single type-04 packet seen, so the check probably also
covers the payload, or that packet's header differs.

## Behaviour

- With nothing sent, bulk IN stays silent.
- Any bulk write starts a heartbeat stream: one type-05 packet a second, its counter restarting at 1 on each new
  connection (the first packet read may be one left over from the previous connection). The X5's 7-byte heartbeat,
  its SYNC and random bytes all start it.
- A host heartbeat with a correct check (type 05, any counter, no payload) gets one type-05 reply about 10 ms later,
  on top of the camera's own once-a-second ticks. Echoing the camera's packets back makes a ping-pong at about
  8 ms per round trip.
- Packets with a wrong check, and non-`UCD2` bytes, get no reply of their own.
- One type-04 packet (31 bytes) came once, after the X5's 7-byte heartbeat, and could not be reproduced; only its
  first 16 bytes were kept: `55 43 44 32 01 0c 04 1d 0f 00 00 00 03 20 02 92`.

## Not known yet

- The packet type and payload that open a session (the X5's sync), and anything after it: requests, responses,
  notifications, stream data.
- How payloads are covered by the check.
- What `0x82` reports.

Guessing packet types blindly is risky (some types could be commands such as format or reset). A capture of
Insta360's own app talking to an X6 is the safe way to learn the session handshake.

## The probe

`tools/x6probe` (standalone, not part of the workspace): `cargo run -- <mode> [secs=n] [raw=<hex>]…` from that
folder, modes `listen`, `x5`, `echo`, `echo-seq`, `hb`; it prints every byte in and out on both IN endpoints.
`cargo test` checks the CRC against packets the camera sent.
