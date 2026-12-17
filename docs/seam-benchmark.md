# Multi-frame X6 seam benchmark

Run locally with original dual-track X6 INSVs, FFmpeg and ffprobe, Python 3,
NumPy and OpenCV. The helper accepts only layouts covered by the premium
guard correction. Pass the same files in the same order for both passes.
Output files must be new. Keep measurements and footage on the private network.

```sh
cargo build --locked -p export --example seam_maps
python3 tools/benchmark-seam.py --samples 16 --output frames.csv "$guarded" "$bare"
python3 tools/benchmark-seam.py --blend-only --output geometry.csv "$guarded" "$bare"
python3 tools/summarize-seam.py frames.csv
```

Use --binary to select a helper built under a custom Cargo target directory.
Clips are numbered from one in input order. Each output row omits paths and
serial numbers. The program writes no decoded images. Run it in a private
terminal because decoder diagnostics may include paths.

## Comparison

For each original, parse the raw calibration and call the production
recorded_calibration function. Verify the selected mask against the recorded
guard code. Also evaluate a forced premium correction by changing only the
in-memory metadata. This gives a negative control for bare clips.

Seek to evenly spaced times from 5% to 95% of each video track's duration.
The CSV records requested times, not frame numbers. FFmpeg pairs lens frames
by presentation timestamp and decodes 8-bit grayscale at native resolution.
Compare the same two images under both projections without refitting.

The CPU helper uses Calib::project, the lens rotations, crop and shift. It
samples 3,600 directions around the camera seam and 151 across it at 0.1°
spacing. Bilinear sampling uses the pixel-centre convention. Score the central
±3° on the intersection of both fully weighted lens masks under both fits.
The bottom subset is within about 10° of the camera nadir, before stabilization.

- MAE is mean absolute gray-level disagreement between the two lenses on a
  0–255 scale. The summary shows the median frame MAE per clip.
- Detail is mean absolute disagreement after subtracting a Gaussian blur
  with sigma 0.3° from the difference. This attenuates broad exposure shifts
  but remains sensitive to noise, resampling and scene texture.
- Wins count timestamps with a strictly lower error under the forced fit.
  Bottom wins use MAE. Ties do not count. These are paired observations
  within clips, not independent scenes.

## Mask geometry

The second pass models the default 3° half-width expanding to 7.5° near the
nadir as in stitch.wgsl, plus alternative half-widths of 6°, 5° and 4.5°.
It uses the static projection mask and treats out-of-image coordinates as
unavailable. For nominal lens zero share t and masks a,b, the total weight
is t*a + (1-t)*b. A hole means zero total weight. The reported bottom loss in
frames.csv is the largest reduction before normalization, not a brightness loss.

geometry.csv reports the largest absolute deviation of normalized lens zero
share from t in percentage points, the fraction of bottom samples changing by
more than 0.1 percentage points, and the maximum step in normalized share
between adjacent 0.1° samples across the seam. These are geometry diagnostics.
A narrower blend can trade less mask interference for a more abrupt transition.

These measurements isolate static projection before color matching, rolling
shutter correction, optical flow and final blending. They do not estimate
angular ground truth or guarantee the appearance of a rendered panorama.
Use a rendered comparison before changing the production blend.

## Automatic inspection

Add `--diagnostics` to the frame pass, then run
`python3 tools/seam-report.py frames.csv report.html`. Open the HTML locally.
On Pinky the packaged inspect-seams.command also accepts files as arguments
or uses a file chooser. Keep the resulting input-order.txt private alongside
the measurements. Its binary expects supported X6 dual-track layouts only.

At each degree around the selected projection, compare a 21×21 sample patch
from the first eye with the second using normalized correlation. Search ±3.5°
across and ±0.6° along the seam. Reject incomplete masks, texture standard
deviation below 5, boundary peaks, scores below 0.78 and competing peaks
within 0.06 outside ±0.4° across. Require 30 matches to estimate a baseline.
Flag at least three consecutive degrees whose shifts depart from the frame
median by at least 0.8° in the same direction. Sectors wrap at the zenith.

These are inspection heuristics, uncalibrated against known distances. A
foreground filling most of the seam can become the baseline. A very close
object can exceed the search range. Do not exclude frames from calibration
based only on flags. Check timestamps against the original and compare a
static scene with distant texture before drawing conclusions.
Run `python3 tools/test_seam_diagnostics.py` for detector checks.

## Held-frame check

Build the seam_maps example as above. Use an original dual-lens clip with
premium guards on X6, or add the explicit control flag for a bare X5.

```sh
python3 tools/seam_temporal.py X6.insv > premium.csv
python3 tools/seam_temporal.py X5.insv --x5-control > bare.csv
```

Each of 12 nonoverlapping bursts estimates displacement on frame zero only.
The remaining frames test that same field one frame and approximately 0.2,
0.5 and 1 second later. Use frame > 0 for evaluation and group by start.
Nearby samples are correlated. Change is mean absolute left-eye brightness
change, which includes exposure variation and does not isolate motion.

Lower detail residual is better. Compare base (recorded calibration including
eligible corrections) with direct (warp coordinates before reading pixels)
and opposite (reverse that same displacement). Trial and reverse resample
the projected image a second time and may smooth detail. Raw is the unadjusted
X6 projection. Both control map slots use the bare X5 calibration. No X6
correction is applied to X5. The bottom region is a subset of the belt.

These are camera-space overlap measurements. They cannot establish perceived
quality, temporal flicker, subject distance or final rendered seam quality.

Run `python3 tools/summarize_temporal.py premium.csv bare.csv` for per-clip
medians and counts. The exploratory 1% gate leaves the original projection
alone unless the direct correction improves anchor detail error by at least
1%. Skipped bursts count as unchanged. Keep independent takes separate.
