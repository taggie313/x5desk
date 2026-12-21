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

## Render a moving seam comparison

Build seam_maps again after updating. Choose nonoverlapping windows within
one recording. Use a fresh output directory for each run.

```sh
python3 tools/seam_movie.py "$guarded" strong --start 1 9 18 26
python3 tools/seam_movie.py "$guarded" gated --motion-gate --start 1 9 18 26
python3 tools/seam_movie.py "$bare_x5" control --x5-control --motion-gate --start 1 5 9 13
python3 tools/seam_movie_report.py strong gated control
```

The silent MP4 shows the calibrated baseline above the candidate. Columns
follow the two side seams with the nadir in the middle. Each is a perspective
view sampled from a camera-space great-circle panorama. The harness scales
each eye to 1920 square, uses an SDR conversion, and samples at 0.2°.
This is an offline comparison without gyro stabilization, optical flow or
the production GPU export path. Do not infer native 8K visual quality.

The bottom blend preserves the low-frequency ramp and narrows its high
frequencies from ±7.5° to ±1.5° at the pole. Motion gating applies at most
45% of that change, with immediate release and 150 ms recovery. The right
eye uses a bounded horizontal displacement field with a 160 ms time constant,
0.6° maximum shift and 2°/s slew cap. The instantaneous control has the same
amplitude cap but no additional spatial or temporal smoothing.

The CSV includes pre-encode measurements. Mismatch measures high-frequency
eye disagreement. Edge compares output detail to the dominant eye, so a
narrower blend can score better without actually fixing alignment. Warp
change compares old and new fields on the same decoded frame, isolating
correction instability. Slope is the largest field change per degree, before
tapering. Neither measures all perceived bending. The report also decodes
the MP4 to measure temporal brightness changes and centre-line contrast.
Motion, texture, resampling and compression can affect these metrics.
First-frame temporal differences are excluded at every window boundary.

## Native 8K gyro comparison

**Correction for stream 4.** The file stores lens 1 first. Use the second
video track for calibration slot 0, consistent with the exporter's native
track handling. Discard earlier overlap and experimental movie scores
computed with the opposite order. Rebuild monitor_map before regenerating
non-master proxies. Native master preparation already selected the right tracks.

```sh
cargo build --locked -p export --example seam_maps --example monitor_map
python3 tools/build_gyro_trial.py
python3 tools/gyro_trial.py "$guarded" test-8k --start 9
python3 tools/gyro_compare.py test-8k
```

Use a new directory for each window. Add --x5-control for bare X5. The
instrumented build uses a throwaway source copy and its own Cargo target.
It requires a GPU and hardware capable of 8K Main 10. The test uses
7680×3840 HEVC at a target 240 Mbps, source frame rate, horizon lock with
0.35 s smoothing, rolling shutter correction and the native two-band
template. It does not enable RAFT. Baseline and candidate share the same
instrumented binary. Only the candidate reads a smoothed per-frame
displacement for lens 1 in body coordinates before native lens projection.
The field uses the original square tracks and is indexed by source frame.
Use constant-rate synchronized recordings starting at zero. The native
detail ramp is already narrower than the offline trial, so this test
isolates the displacement and omits the offline detail gain.

The comparison checks matched poses, frame counts and format. It decodes
10-bit luma and samples three 480-pixel views fixed to the middle frame's
seam orientation. The seam can move within these views. The silent review
MP4 is grayscale, baseline above and candidate below, with the nadir in
the middle. Stats report mean absolute luma differences and relative
changes in mean frame-to-frame variation in each view. Scene motion and
HEVC compression affect both measures. They do not establish perceived
quality. Keep source files, intermediate fields, pose logs and outputs private.

Run `python3 tools/gyro_belt.py test-8k` for a second pass that follows the
seam using the exact pose at each frame. The output belt.json compares
the join with ±10° controls and records the brightness step across ±0.05°.
The active subset requires at least 0.1° displacement. Angle fields are
stored in tenths of a degree. The previous movie trial mistakenly supplied
degrees to a filter expecting tenths. Regenerate fields and movies before
using the results. Discard old motion results along with the old track order.

### Nadir experiment (2026-12-19)

Add `--motion-gate --protect-center --start 1 9 18 26` to seam_movie.py.
This eases the displacement to zero at the bottom, retains equal weight at
the join where both lenses cover it and introduces detail over six pixels.
On 200 frames of one guarded X6 courtyard video the bottom centre step
changed from +5.16% with motion gating alone to −0.85% with protection
(each versus recorded calibration). Bottom temporal change went from +2.50%
to +0.75%. Bottom mismatch lost its 0.89% improvement. Side mismatch
decreased 9.60% but the side centre step still increased 5.40%.
Natural edges and motion contribute to these measures. This local experiment
does not change the shipping shader. Check other scenes and bodies first.

### Side protection (2026-12-19)

Repeat the preceding experiment with `--protect-sides` instead of
`--protect-center` to extend equal weighting across the side joins too.
On the same 200 frames this reduced the side centre step increase from
5.40% to 3.20% and temporal change from +1.28% to +1.15%. Side mismatch
remained −9.60% but the side edge reduction weakened from 9.12% to 3.67%.
The bottom centre step was −0.80%. Keep this optional until another scene
can separate real scene edges from visible seams.

### Native nadir taper trial

Use only a guarded X6 original with a recorded 200° lens mask and the measured
192° premium fit. These commands need a new output folder, a GPU with 8K
Main 10 encoding, FFmpeg, NumPy and OpenCV.

```sh
python3 tools/build_nadir_trial.py
python3 tools/nadir_trial.py "$guarded" test-nadir --start 9
```

The isolated renderer reconstructs the recorded lens parameters by undoing
the focal scale and radial delta. The candidate uses those coordinates and
masks within 10° of the camera bottom, the premium fit beyond 25°, and a
smooth transition in between. Both passes use the same gyro poses and rolling
shutter correction. Neither uses an adaptive displacement field.

The original 8K exports are base.mp4 (premium) and adaptive.mp4 (taper).
In compare.mp4 the top row shows the premium fit, the bottom row shows the
taper and the middle column follows the approximate bottom region. The
belt.json measurements use the exact moving seam. Compare step_base with
step_trial in the nadir, transition and side regions. A lower brightness
step alone does not establish better alignment or sharpness.

In seven paired windows (331 frames per variant, four guarded X6 originals),
the nadir brightness step rose in four windows and fell in three. The two
largest decreases occurred with under 0.05° of camera rotation. Two moving
courtyard windows worsened by over 23%. This does not establish a reliable
motion threshold. The taper remains an offline experiment.

### Motion sensitivity, 2026-12-20

Run `python3 tools/nadir_motion.py WINDOW... > motion.csv` on matched native
trial directories. For each adjacent pair of pose matrices the script measures
the relative rotation angle in degrees and multiplies by the source frame rate.
This measures movement of the applied stabilization transform. Translation,
scene motion and parallax can all change the seam without changing that angle.
Each row uses the later frame's mean absolute luma jump across ±0.05° within
10° of the nadir. The first frame of each window has no incoming interval.

| Applied rotation per second | Frame intervals | Smaller jump with taper | Change in mean jump |
|---|---:|---:|---:|
| Below 1° | 85 | 82 | −23.04% |
| 1° to below 10° | 58 | 19 | +6.13% |
| 10° to below 50° | 123 | 36 | +16.41% |
| 50° and above | 58 | 27 | +0.78% |

Across 324 intervals the mean jump rose 5.81%. Two near-static recordings
accounted for 79 of the 85 intervals below 1°/s. Excluding both left six
intervals from two other windows, with three improvements and a 4.05%
increase in mean jump. These correlated samples do not support switching
by speed. Keep the taper offline. A stronger comparison would repeat a
single scene at several rotation speeds and subject distances, with matched
lighting and camera height, then check a second scene held out from tuning.

### Matched nadir captures and strength sweep, 2026-12-21

Use a slim vertical support with the X6 upright 1.5–2 m above patterned
pavement. Aim a side seam across a long grout line. Include distant verticals
and keep moving people, nearby obstructions and hard shadows out of the
first set. Use steady daylight, standard 360° 8K30 and consistent exposure
and white balance. Mark the support position and starting heading.

Record separate takes with Premium guards, then without them. At each
configuration hold still for 10 s, rotate 90° about the vertical camera axis
over 10 s, then do the same turn over 3 s. Leave a couple of seconds still
at either end of moving takes. Keep the lens centre in place and return to
the mark before each take. Label originals by site, guard state, height,
motion and frame rate. Retain both tracks, telemetry and trailers in the
original INSV. Repeat at a second site for validation without retuning. A
matched 8K50 set would connect the new test to the older courtyard sample.

Run the ordinary benchmark above on both guard states. For guarded originals
only, use the same seam_maps binary and dependencies for the offline sweep.

```sh
python3 tools/nadir_sweep.py --output site1.csv "$guarded_static" "$guarded_slow" "$guarded_fast"
python3 tools/nadir_sweep.py site1.csv site2.csv
```

Clips and batches here start at zero. Each clip has 12 samples from 5% to
95% of its duration. For each sample compare recorded coordinates (−1)
with 0, 25, 50, 75 and 100% correction at the bottom, rising smoothly to
full strength between 10° and 25° off the nadir. Report per-clip median
paired percentage changes from recorded coordinates. Lower is better.
The first three scores measure high-pass lens disagreement. The last
measures the blended luma step between −0.1° and +0.1° across the seam.
This uses the CPU projection before stabilization and a common valid mask.
The native motion experiment above uses a different sampling distance.

On five existing originals, every nonzero strength increased median bottom
detail disagreement on every clip. Full correction increased it by 7.71%
to 31.92%. At 50%, the bottom luma step fell on four clips, but bottom
detail disagreement rose 0.92% to 9.56%. With 0%, bottom scores match
recorded by construction, and belt detail improved relative to full on
all five, yet three still scored worse than recorded. The 12 samples per
clip are separate from the 60-frame courtyard benchmark. Keep this
experimental pending matched stabilized renders and visual checks.

### One-command local review

From the checkout run the following with a new output directory. Substitute
any number of individual originals, in the order you want to review.

```sh
python3 tools/seam_lab.py --out target/site-one "$guarded" "$bare"
```

Open target/site-one/index.html locally. The tool builds seam_maps unless
given --binary, decodes 12 samples per clip (--samples changes this), and
writes frames.csv and local image pairs. Each image covers ±20° along
the seam and ±7.5° across it at the nadir. The ramp is normalized by the
two lens weights. Compare straight lines across the horizontal centre.
A positive detail change means more disagreement. Check the parallax flags
and inconclusive frames before drawing conclusions. These camera-relative
crops do not exercise stabilization or the final GPU pipeline.
The output directory contains private imagery. An interrupted run leaves
partial results without an index. Use a fresh directory for the next run.
