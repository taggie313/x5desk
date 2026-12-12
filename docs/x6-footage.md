# Insta360 X6 footage: what x5desk makes of it

Measured on 2026-12-11 with one X6 (firmware v1.3.59): a 16.5 s 360 video with the premium lens guards on and the
camera's guard setting on, a 20 s video with both off, and one photo with both off. USB and protocol notes are in
`x6-protocol.md`.

## Files

| | Video (`.insv`) | Proxy (`.lrv`) | Photo (`.insp`) |
|---|---|---|---|
| Content | H.265, 50 fps, two 3840 × 3840 fisheye tracks (#131 `stream` 4) | H.265, 2048 × 1024, 25 fps | JPEG, 15520 × 7760 side by side |
| Trailer | 15 records: 1, 2, 3, 4, 7, 9, 10, 11, 12, 22, 27, 28, 29, 52, 54 | the same 15 | 6 records: 1, 2, 3, 9, 27, 28 |
| Crop window (#27) | 7680 | 7680 | 7760 (larger than the 7744 calibration side) |

`media::insv` reads all of it unchanged: metadata, IMU (record 3, ~1 kHz, raw 20-byte items, accelerometer range
**32 g** from #65 where the X5 default is 8), exposure (records 4 and 12, one item per frame). Rolling shutter (#25)
is 15.36 ms for video, 37.5 ms for the photo.

## Calibration

The best string (#111) is **v6** (27 values a lens, last token 394240) on a **15488 × 7744** calibration frame, lens
type **193**. #112 holds the same string. #136 (`calib_version`) is absent.

- `stitch::Calib::parse` refused it only because it accepted lens type 113 (X5) alone; it now also accepts 193
  (v1 strings excepted: they rely on the X5's polynomial).
- Field of view: projecting rays with the X6's own calibration, the 7680 crop circle holds 200° of each lens (199.8°
  to 200.8° around the rim), the value the parser already used for the X5. The full 7744 side reaches about 203°.

## Lens guards

The calibration strings (#111 and #112) are identical with the premium guards on and off. The camera does not change
the calibration; it flags the guard in other metadata fields:

| Field | Guards on (video) | Guards off (video) | Guards off (photo) |
|---|---|---|---|
| #68 | 5 | 0 | 0 |
| #18 | 1 | 0 | 1 |
| #104 | 2 | 3 | – |
| #164 | 4 | 3 | – |

#68 tracks the guard in all three files (*guess*: the guard type, 5 = premium). #18 does not (it is 1 in the guards-off
photo). #104 and #164 may be settings that changed between the two takes. x5desk has no guard correction; Insta360's
own software presumably applies one from #68.

## In the app

With lens type 193 accepted, both videos open, play and stitch in the Viewer (equirect, Horizon stabilisation, flow
seams). At screenshot resolution (about 2400 px across the sphere) the far-field seams are continuous in both clips,
guards on and off; objects a few centimetres from the lens break at the seam, as on any dual-lens camera. Not checked:
the seams at full resolution with flow seams off, where a missing guard correction would show.

The photo opens as unstitched dual fisheye: the app does not stitch photos from any camera yet.

## Repeat the X6 checks

Set `X6_SAMPLES` to a folder containing the original 8K50 `.insv` files and their 25 fps `.lrv` companions.
Use clips with detail for feature matching. The album check also accepts the sample `.insp` photo.

```sh
cargo test -p cam x6_album
cargo test -p app x6_ -- --nocapture
cargo test -p link usb_modes
```

The player test compares horizon-locked panoramas at 0.4 s (main frame 20 and proxy frame 10, counting from zero).
On macOS the two pairs above differed by 0.101° and 0.093° in fitted rotation. This checks proxy alignment at one
instant, not absolute calibration or guard correction.
