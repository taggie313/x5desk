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
photo). #104 and #164 may be settings that changed between the two takes. The original measurements used uncorrected calibration.
See the later still-photo validation below for the limited correction now applied.

## In the app

With lens type 193 accepted, both videos open, play and stitch in the Viewer (equirect, Horizon stabilisation, flow
seams). At screenshot resolution (about 2400 px across the sphere) the far-field seams are continuous in both clips,
guards on and off; objects a few centimetres from the lens break at the seam, as on any dual-lens camera. Not checked:
the seams at full resolution with flow seams off, where a missing guard correction would show.

The category 2 photo now opens as a 15,520 × 7,760 panorama. The template stitch samples
the JPEG's decoded RGB directly, with lens 0 on the left, color matching and two-band seam
blending. The 7,760 crop extends eight pixels beyond each edge of the 7,744 calibration square.
The mean acceleration, mapped through `stab::AXES`, supplies the vertical when within 0.1 g of
gravity. The starting heading follows the video viewer's lens convention.

On the original X6 sample the 2,048 × 1,024 GPano export differed from the camera's embedded
2,560 × 1,280 preview by 8.34/255 mean absolute luma after a 32° longitude adjustment.
This tests the overall orientation and lens order. Nearby objects may still show parallax at
the seam. The test also decoded a full-size GPano export and a 960 × 540 flat view.

## Repeat the X6 checks

Set `X6_SAMPLES` to a folder containing the original 4K30, 8K30 or 8K50 `.insv` files and their `.lrv` companions.
Use clips with detail for feature matching. The album check also accepts the sample `.insp` photo.

```sh
X5DESK_INSP=/path/to/original.insp cargo test -p app --bin x5desk real_insp -- --nocapture
cargo test -p cam x6_album
cargo test -p app x6_ -- --nocapture
cargo test -p link usb_modes
```

The player test compares horizon-locked panoramas at 0.4 s (frames 20 and 10 for 50/25 fps, both frame 12 for 30 fps, counting from zero).
On macOS the two pairs above differed by 0.101° and 0.093° in fitted rotation. This checks proxy alignment at one
instant, not absolute calibration or guard correction.

## Guard metadata follow-up, 2026-12-13

On v1.4.165 with premium guards installed, 12 dual-stream originals and
one InstaFrame MP4 reported #68 = 5. The Library displays this recorded
setting for X6 originals, with explicit 0 as off and unknown codes retained.
A missing field leaves the row hidden. The field does not establish what
is mounted now. These video observations predate the still-photo correction below.

### Guard codes before download

On 2026-12-13, the X6 returned model (2) and guard code (68) in the
metadata for 338 of 400 SD entries. Grouping the 754 media paths produced
396 Library items. Of these, 332 showed Premium, two Off and 62 had no
X6-specific label. Use the recording's model even when an X6 hosts the
card. Codes 3, 4 and 6 appeared outside the model-confirmed X6 subset.

The normal Library details and search details share the guard and measured
bitrate rows. Bitrate requires a local original. The guard row also works
directly from USB album metadata or an original on a mounted card.

## Premium guards on still photos

On 2026-12-13 the viewer and panorama exporter gained a correction for
dual-fisheye stills with all of the following metadata. Require X6 model,
firmware v1.4.165, category 2, guard field 68 equal to 5, lens type 193
and v6 calibration with a 7744-pixel side. Leave in-camera panoramas and files without guard tags unchanged.
Video has separate eligibility checks below.

The camera thumbnails have different initial headings even on one camera.
Align longitude separately for each image. Do not bake a constant heading
offset into the stitch. After aligning features on the sphere, the bare
X6 sample had median angular disagreement of 0.19°. Guarded photos had
1.06° to 1.21°. Median radial error rose from about 0.1° near the optical
axis to 2.6° near the seam on the fitting sample.

For one full-size guarded still, match SIFT features in the desktop
panorama and the camera NV12 thumbnail. Fit a rigid rotation robustly on
unit rays, then compare angles to the nearer lens axis. Estimate the two
projection changes from the radial differences in 10° bands. The rounded
fit scales both focal lengths by 1.018 and adds 0.056 to the first radial
coefficient of each lens. The 192° mask limits the projected image circle
to roughly its original radius. This mask is an implementation detail.
The fit is empirical and has been checked on one camera body.

### Still photo checks

Using the existing real_insp test, the mean absolute luma differences
below compare a 2048 × 1024 desktop GPano export against the embedded
2560 × 1280 thumbnail, with the best longitude shift for each file.
Values are on a 0–255 scale. All corrected exports passed the same
thresholds, including the sample that failed previously.

| Sample | Before | After |
|---|---:|---:|
| Guarded X6, fitting image | 14.11 | 5.69 |
| Guarded X6, separate tilted scene | 20.70 | 17.06 |
| Guarded X6, 7776 × 3888 | 14.74 | 6.21 |
| Guarded X6, interval photo | 14.39 | 5.99 |
| Guarded X6, timed sequence | 16.59 | 9.78 |
| Guarded X6, paired shutter | 16.27 | 9.63 |
| Bare X6, v1.3.59 | 8.34 | 8.34 |
| Bare X5, v1.14.21 | 13.31 | 13.31 |

The two bare-camera comparisons were byte-identical before and after
at this resolution. Guarded median feature disagreement fell to
0.14°–0.20°. These are comparisons to the camera's rendering. The
thumbnail is not an optical reference. Several photos share a scene.
Guard fit, near-field parallax and results across bodies need more
testing. Keep guard metadata accurate at capture time.

To check an original locally, set `X5DESK_INSP` to its path and run
`cargo test -p app --bin x5desk export::tests::real_insp -- --nocapture`.
Check for the viewer dimensions and comparison line in the output.
The same test verifies full-resolution export and a 960 × 540 view.

## Premium guards on recorded video

On 2026-12-13 the same still-photo coefficients were tested without
refitting on five X6 videos. The player, effects and export read the
original's metadata through `export::recorded_calibration`. This also
covers playback from an LRV paired with its original. Live USB preview
continues to use the camera calibration directly.

The video path requires X6, category 2, stream 4, crop 7680, guard code
5, v6 lens type 193, side 7744 and two 13-coefficient Omni models.
The table records the tested modes. Other firmware, resolutions and frame
rates use the same correction when the optical criteria above match.
Still photos keep the separate layout checks described above.
4K and 8K store 1920 and 3840 square pixels per eye respectively.

Median angular error of matched features against the embedded panorama
after fitting a rigid rotation, in degrees. Compare at frame 149 for
the older clips with 3000 ms trim and at frame 0 for the newer clips.

| Firmware | Mode | Guards | Original | Forced correction | Enabled |
|---|---|---|---:|---:|---|
| v1.3.59 | 8K50 | Premium | 0.941 | 0.292 | Yes |
| v1.3.59 | 8K50 | Bare | 0.277 | 1.000 | No |
| v1.4.165 | 4K30 | Premium | 1.091 | 0.295 | Yes |
| v1.4.165 | 8K30 | Premium | 1.081 | 0.300 | Yes |
| v1.4.165 | 8K50 | Premium | 1.096 | 0.298 | Yes |

Playback matched the four corrected reference renders and the unchanged
bare render byte for byte at 2048 × 1024. Fitted rotation between player
and JPEG panorama grab was 0.087–0.090°. At 0.4 s, main and proxy differed
by 0.045–0.101° across these five clips. These checks cover one camera
and selected frames. They cannot establish absolute optical accuracy or
predict seam quality with nearby moving subjects.
