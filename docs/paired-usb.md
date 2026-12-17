# Paired USB recording and preview

Tested 2026-12-13 on X5 v1.14.21 and X6 v1.4.165. This experiment
runs outside the desktop UI. Each host owns a single USB session.
The coordinator uses pipes and an existing SSH connection. It does
not open a network listener, set camera clocks or modify profiles.

## Run a pair

Build on each host, or copy a compatible executable to the second host.
Use a private directory and verify the binary matches. With both cameras
in Control with Android, close other camera clients. This example assumes
an SSH alias named bluefin, a staged X5 binary in its home directory
and a local X6. Replace the host and paths as appropriate.

```sh
cargo build -p cam --example dual_usb
python3 tools/dual-camera.py check \
  --x5 "ssh -o BatchMode=yes bluefin ./dual_usb x5" \
  --x6 "target/debug/examples/dual_usb x6"
python3 tools/dual-camera.py preview \
  --x5 "ssh -o BatchMode=yes bluefin ./dual_usb x5" \
  --x6 "target/debug/examples/dual_usb x6"
python3 tools/dual-camera.py record \
  --x5 "ssh -o BatchMode=yes bluefin ./dual_usb x5 --measure" \
  --x6 "target/debug/examples/dual_usb x6 --measure"
```

Start with `check`. It opens each USB session, checks the active
profile, idle state, power and storage, reads the album count and
measures the host connection. It sends only pings after READY, then
closes both sessions. Passing this check does not guarantee a specific
action is available. Each action rechecks its own requirements.

The worker checks for a ready card with more than 5 GB free and a
battery level above 30 percent. READY includes the power indicator,
percentage and listing source. On X5 this is the camera's default list.
On X6 both explicit inventories must be readable and the default list
must match the selected volume. Order is irrelevant. The worker reports
the alternate inventory count and number of shared paths. After capture
it rejects a new path shared between volumes before reading metadata
or downloading. If verification fails after a shutter, inspect both
volumes before retrying. No files are moved or removed from the camera.
On 2026-12-13 the X6 SD and default lists matched at 900 files with
zero internal entries. Retrieval from nonempty internal storage remains
untested. The X5 reported 513 entries.

The coordinator allows 30 seconds for both initial handshakes. Both
workers must confirm arming at least 100 ms before the earliest scheduled
command. A stalled worker is closed before go. Once either go may have
been sent, the coordinator waits for the workers to finish because each
owns its camera's stop. Do not automatically retry a partial take.

Preview collects about six seconds of packet statistics. Record schedules
a seven-second start-to-stop interval in the active video modes by default.
Use `record --seconds 12` to request a longer interval. Both workers
must echo the requested number of seconds before either receives go.
An older worker responding with just ARMED cancels an explicit request.
Omit the option to retain the original handshake. The current test tool
accepts whole seconds from 7 to 60. Hardware tests covered 7, 8, 9, 12, 30 and 60 seconds.
The saved clips are shorter because the camera takes time to start.

Tested combinations include X5 360 PureVideo with X6 Front FreeFrame,
two cameras in 360 standard Video and two in single-lens FreeFrame
at 4K25 or 4K30. InstaFrame supports preview statistics only.
Each recording leaves the original and proxy on the camera. Optional
`--measure` downloads the new main file to a temporary directory on its
own host, checks its trailer and video tracks, reports transfer speed,
bitrate and available shutter readings, then removes the temporary copy.
A forced process exit can leave a temporary copy behind.

## Inspect one camera

For a read-only status check or preview with one connected host, use
`--solo` and specify just that worker. This is also useful for collecting
InstaFrame diagnostics before and after a remote action.

```sh
python3 tools/dual-camera.py check --solo --x6 "target/debug/examples/dual_usb x6"
python3 tools/dual-camera.py preview --solo --x6 "target/debug/examples/dual_usb x6"
python3 tools/dual-camera.py preview --solo --x5 "ssh -o BatchMode=yes bluefin ./dual_usb x5"
```

The worker uses the current camera mode. Add `--light` for a brightness
sample. Solo operation cannot send a shutter or recording command.
A missing second host always fails a paired request. In InstaFrame look for
FRAMING, EXTRA83 and RAW83. See [preview telemetry](preview-telemetry.md)
for the unassigned fields and the limits of this check.

## Check preview brightness

Run the earlier preview command with `preview --light` in place of
`preview`. This requires ffmpeg on each worker's PATH. Noninteractive
SSH may have a different PATH. For a Homebrew install in /opt/homebrew
the X5 worker command can look like this:

```sh
--x5 "ssh -o BatchMode=yes bluefin env PATH=/opt/homebrew/bin:/usr/bin:/bin ./dual_usb x5"
```

Both workers must echo the light option before preview starts. Each
host buffers at most 32 MiB and stops preview before decoding in
memory. Only numbers return to the coordinator. At least ten frames
are required. The sample uses 64 × 64 full-range grayscale pixels.
A frame is dark if at least 95% of values are at most 24 out of 255.
A spread of at most one code value counts as flat. A warning appears
when either condition holds on at least 90% of frames. These are
heuristics for inspecting exposure before a take. They do not change
settings or prevent a later recording. Variation alone cannot prove
that an image is usable.

For an unattended take, add `--require-light` to `record`. The coordinator
first runs a separate paired preview and sends its diagnostics to stderr.
Keep stdout separate for replay. A missing result, flat image or dark
image on either host cancels the take. If both report variation, the
coordinator reconnects, compares the reported video profiles and schedules
fresh deadlines. Use `--match-manual` or `--match-wb` to compare those
settings across the two sessions too. Rebuild both workers for manual
preview checks. Lighting and automatic exposure can still change between
preview and capture. Omit the flag for intentionally dark scenes.

In a dim scene with the original automatic profiles restored, the
check flagged 175 of 175 X5 frames and 173 of 173 X6 frames as dark.
The X5 had a small bright region peaking at 165 even though the mean
was 6.19. A peak-only check missed this case.

## Paired 360° photos

Select 360 Single Photo on each camera with PureShot, HDR off and
the camera timer **off**. Use photo resolution 11 on X5 and 25 on X6.
The workers never change these settings. Close other USB clients and run

```sh
python3 tools/dual-camera.py photo \
  --x5 "ssh -o BatchMode=yes bluefin ./dual_usb x5" \
  --x6 "target/debug/examples/dual_usb x6"
```

The pair shares the video scheduling handshake. Each worker sends one
Single shutter and waits for idle and a new INSP for up to 90 seconds.
A timeout never triggers a second shutter. The X5 returned a URI after
about 7.5 seconds. The X6 often acknowledged before the file existed
and supplied no URI. Verify the new album entry and its metadata on
both cameras. A missing or ambiguous result needs a manual album check.

On 2026-12-13 five pairs yielded ten INSPs. Two early diagnostic pairs
used five-second timers. With both timers set to five the measured
timestamp offsets were +0.770 s on X5 and +5.491 s on X6. X5 expects
the client to wait. X6 applies the timer itself. The paired tool rejects
nonzero timers even when they match.

PHOTO_CLOCK compares field 24 with media clock 29 on each camera,
subject to the same 20 ms clock checks as video. Positive means the X5
timestamp was later. This comparison has no independent optical reference.
Two timer-off pairs reported X5 later by 311,504 and 299,306 µs. Trying
`--x5-delay-us=-305000` put X5 99,120 µs earlier. Avoid a fixed correction.

One timer-off pair passed full-resolution desktop panorama and flat
exports, including a mixed batch with GPano tags. X5 exported 11904 × 5952
and X6 exported 15520 × 7760. Mean absolute luma differences from the
camera thumbnails were 13.31 and 16.27 out of 255 after yaw alignment.

## Timing

1. Check firmware, lens, idle state, power and storage. Match host roles.
2. Estimate each monotonic clock offset from the shortest of 20 round trips.
   Reject a minimum over 20 ms. Schedule 2.5 seconds ahead. An optional
   signed `--x5-delay-us` moves both X5 commands by up to one second.
3. Each worker samples media clock 29 and rechecks camera state. Both
   must arm before the coordinator sends go. There is no atomic guarantee
   across hosts. After go each worker schedules its own stop, checks idle
   and verifies the new URI. Check both cameras after any interruption.
4. Read INSV metadata field 24 in microseconds and compare it with the
   media clock sampled before and after capture. Average the two estimates
   and account for the requested delay. Discard results with missing data,
   round trips over 20 ms, clock disagreement over 20 ms or no overlap.
5. Positive `x5_minus_x6_us` means X5 started later. Remove the indicated
   lead from the earlier clip, then use up to `overlap_us` from each.
   The interval uses reported duration and, when measured, the shortest
   video track. Round trims to actual frame boundaries in the editor.

These estimates assume shared time bases within each camera. No common
flash or audio marker established optical alignment. Scheduling accuracy
does not imply frame lock. The X5 started about 491 ms earlier on the
first matched 4K30 run. Delaying it by 490 ms on a repeat placed it
about 992 ms later. Leave compensation at zero unless actively testing.
For the final mixed take the estimate was 240 ms of X6 lead and 5.338 s
of overlap. Use a common visible or audible cue for critical work.

## Choosing the first frame

With `--measure` on both workers, a valid ESTIMATE can also produce
a FRAMES line containing JSON. The cadence check sorts presentation
timestamps, accounts for a single leading media edit and requires
constant spacing and identical video timelines across lens tracks.
A missing or inconsistent cadence suppresses the frame plan. You can
still use a valid ESTIMATE for a time-based trim.

* `start_frame` is zero-based in presentation order. Keep this frame.
  For a two-track original use the same index for both eyes. Do not
  round the track rate to the integer fps in camera metadata.
* `rate_num / rate_den` is the measured rate. `frame_count` counts
  frames per video track. `first_frame_us` is trailer field 24, useful
  for identifying each original within its camera session.
* `residual_x5_minus_x6_us` estimates the remaining offset after snapping
  the earlier clip to its nearest frame. Positive means the first kept
  X5 picture is later. This excludes uncertainty in clock sampling.
  Keep audio edits on the same timeline and verify against a shared cue.

In a twelfth take, X5 PureVideo had two tracks with 161 frames each at
30000/1001 fps. X6 FreeFrame had 140 frames at 25 fps. X5 started an
estimated 37,151 µs later. Keeping X5 frame 0 and X6 frame 1 leaves an
estimated −2,849 µs offset. No original was trimmed or transcoded.

Take 13 used `--seconds 12` with the same modes and no delay. Both
cameras reported idle and kept their modes. X5 stored 310 frames per
eye (10.344 s), X6 stored 266 (10.640 s). Estimated overlap was
10.343 s. X5 started 78,401 µs later. Keeping X5 frame 0 and X6 frame
2 gives a residual estimate of −1,599 µs. The two starts were issued
411 and 1,047 µs late respectively. These are host scheduling errors.

## Pairing frames across the whole take

Use `record --frame-map frames.csv` with the usual X5 and X6 worker
commands. This enables `--measure` on both hosts, so each downloads
its own original to a private temporary folder for analysis. Choose a
new filename. The coordinator checks for an existing file before opening
USB and creates the CSV exclusively after both recordings finish.

Each row gives zero-based X5 and X6 presentation frame numbers, the
slower picture's time relative to the estimated start of the overlap
and signed X5 minus X6 time, both in microseconds. X5 anchors ties
in cadence. The first time can be slightly negative when trimming to
the nearest frame. Use the same index on both video tracks of a
dual-sensor file. The CSV selects pictures without resampling audio.

Starting from the FRAMES trim points, match each slower picture to
the closest faster one using rational frame periods. Skip unmatched
pictures outside either track, beyond the overlap, or more than half
a faster frame away. The CSV can therefore begin after the trim points.
In take 17 the first proposed pair differed by 17,729 µs. The first
accepted match was X5 frame 1 with X6 frame 2 at +11,096 µs. Nine
measured pairs (12–20) yielded 1,891 matches. These use a constant
clock offset and measured frame cadence. They cannot detect optical
delay or compensate for clock drift within a take.

## Checking shared sound

Use downloaded camera originals with continuous common sound. The
optional check needs Python 3, NumPy, FFmpeg and ffprobe. Put X5 first
and X6 second. Replace 78401 with the signed `x5_minus_x6_us` from
ESTIMATE, or omit the option. The value only affects the comparison
printed after the sound has been matched.

```sh
python3 tools/check-pair-audio.py X5.insv X6.mp4 --clock-us 78401
```

The tool reads the first audio track, downmixes to mono at 16 kHz and
examines up to 60 seconds in memory. Both video and audio must start
at zero. It searches within ±2 seconds using band-limited GCC-PHAT
and rejects weak or competing peaks. At least three independent
one-second sections and a majority of complete seconds must support
the same lag within 2 ms. A single clap alone is insufficient for
this check. A positive `audio_x5_minus_x6_us` means the same sound
appears later in the X6 file. Subtract the clock estimate to obtain
`audio_minus_clock_us`. A match describes recorded sound. Microphone
location, processing, audio edits and drift can all affect this result.
Check a shared visual marker for critical picture timing.

Exit 0 reports a match. Exit 2 with JSON status `inconclusive` means
there is no reliable audio estimate. Never assign zero in that case.
None of takes 12–20 had enough common sound to verify the clock
estimates. The follow-up on takes 14–20 verified both original files
per pair by size and field 24 before decoding audio in memory. All 42
cross-take negative controls were also inconclusive. Clock-based edit
suggestions remain unchanged.

For a repeatable control, set `PAIR_AUDIO_SAMPLES` to a directory
containing one subdirectory per distinct take, each with one original
INSV and matching LRV. Use recordings of at least ten seconds with
non-repeating sound. Run `python3 tools/test_pair_audio.py`. On five
X6 pairs, matching soundtracks yielded zero lag. Trimming the decoded
first or second track in memory recovered +78.375 and −375.062 ms
respectively. All 20 ordered mismatches were rejected. These controls
use shared source audio. They do not measure accuracy across microphones.

## Measured behavior

The initial eleven paired takes produced 22 new album paths per camera. Ten pairs
were downloaded and parsed. Eight passed timing checks. The initial take
predated media-clock sampling and two later takes exceeded the clock
round-trip limit. The final read confirmed X5 Both PureVideo, X6 Front
FreeFrame and both idle. The profile experiments below used separate
test runs with restoration checks. The paired CLI keeps the current mode.

| 360 standard 4K30 | X5 video Mbps | X6 video Mbps |
|---|---:|---:|
| Normal, HDR preference off | 42.20 | 62.23 |
| Normal, HDR preference on | 42.22 | 63.00 |
| I-Log | 63.32 | 81.51 |

Each file had two 1920 × 1920 video tracks. Bitrates sum video sample
bytes over each track's duration. X5 I-Log used flag 72 and HDR on.
X6 used color 35 = 2 with HDR off. The HDR flag does not establish
tone mapping or a delivery transfer function. An X5 field 32 request
of 10,485,760 bps returned no value and yielded 42.01 Mbps. Reset to
zero was acknowledged and the profile matched its snapshot. The X6
client rejected this experiment locally. Its paired 62.44 Mbps result
is a baseline. See the earlier [X6 tests](x6-protocol.md) for advisory
writes at 8K50. No manual bitrate control is claimed.

X5 field 61 values 1 and 2 both selected Adaptive and produced two
shutter records at about 30 ms each. Value 0 with Full Auto produced
one. PureVideo showed about 19.99 and 9.99 ms. X6 standard Auto showed
16.66 and 8.33 ms. Independent manual values remain unverified.
X5 without guards reported field 68 = 0. X6 with premium guards reported
5. Interpret codes per recorded model. Neither camera reported a remote.
Single-connection USB downloads measured 17.50–18.11 MB/s on X5 and
15.99–17.48 MB/s on X6. Camera files were retained.

## InstaFrame

The final ordinary previews delivered 2656 × 1328 on X5 and 1280 × 720
on X6 at about 30 packets/s. Time to first packet was 137 and 359 ms
respectively. Display latency was not measured. InstaFrame delivered
1664 × 832 and 1920 × 960 at about 30 packets/s and added kind 0x83.
Its 72-byte payload begins with a little-endian u64 matching the outer
timestamp in milliseconds. The next two little-endian u32 words were
(0, 0) on X5 and (6, 0) on X6. Keep their semantics open. In the final
check 170 of 170 X5 and 165 of 180 X6 timestamps matched video packets.
Join by timestamp, never by arrival order. No verified subject-selection
command or lock indicator emerged. A controlled lock and release with a
moving subject is still needed.

The FRAMING line reports the angle read before arming, the number of
distinct 0x83 timestamps also present in video, and a histogram of the
observed angles for those pictures. Unrecognized float pairs and headers
count as unresolved. Malformed packets appear separately under EXTRA83.
Only the measured pairs in [live preview telemetry](preview-telemetry.md)
are recognized, within 0.0001 of each stored float. No interpolation.

A second paired run matched 135° on all 170 X5 pictures and 110° on all
164 X6 pictures with telemetry. One additional X6 packet had no matching
picture. A matching angle confirms the preview metadata only.

## Offline tests

```sh
python3 tools/test_dual_camera.py
cargo test -p link --lib telemetry
cargo test -p cam --example dual_usb
```

## Highlight timing

On 2026-12-13 the Capture worker offered Highlight on X5 v1.14.21
360 PureVideo 8K30 (167) and X6 v1.4.165 Front FreeFrame 6K25 (418).
Two 12-second takes verified method 60 with the standard highlight tag.
For each, USB method 11 record 10 and the downloaded original returned
the same two kind-1 marks. Subtract field 24 to get µs from picture 0.

| Take | Dispatch after start request | Mark.ms values | X5 saved µs | X6 saved µs |
|---|---|---|---|---|
| 14 | 4.5 s, 8.5 s | 4500, 8500 | 2099979, 6099939 | 2711297, 6711309 |
| 15 | 5 s, 9 s | 1500, 2500 | 2566641, 6566601 | 3151360, 7151314 |

On take 15 the requests named times one second apart. Both files still
separated the marks by four seconds. Relative to media-clock estimates
the X5 marked about 0.71–0.74 s early and the X6 about 0.11–0.13 s
early. Treat highlights as bookmarks. Using them to align two timelines
would introduce a large systematic error. Read back each actual position.

Use `record --seconds 8 --highlight-at 5` with the worker commands
above to request one bookmark on each camera. This option requires
the profiles above or Front or Rear FreeFrame 4K25 (48) or 4K30 (24) on either body. Specify whole seconds from each
scheduled start command, at least four seconds after start and three
before stop. An X5 delay shifts that camera's entire schedule.
Both hosts must echo the same interval and highlight time before go.

The worker checks for recording at three seconds, sends the mark at
the requested time and collects its reply after stopping. A missing
or failed mark still permits the stop and file checks. Inspect
`HIGHLIGHT offset_us` for the position relative to each first frame.
With `--measure`, `verified_in_file=true` confirms that the downloaded
trailer matches USB. A failure can leave a valid unmarked clip.

| Take | Interval | Request | X5 offset µs | X6 offset µs |
|---|---:|---:|---:|---:|
| 16 | 7 s | 4 s | 1566651 | 2231320 |
| 17 | 8 s | 5 s | 2599974 | 3231295 |

Both cameras returned to idle and kept their original modes in all
four takes. All twelve marks matched between USB and file.

### Shared bookmark locations

Takes 21 and 22 added Front and Rear FreeFrame 4K30 on both bodies.
A test harness applied ISO 640, 1/60 s, 5000 K, MegaView and horizon on.
Both original trailers confirmed about 16.667 ms in the first second.
All four marks matched USB. The harness restored each camera and
a fresh connection confirmed the starting modes.

| Lens | X5 offset µs | X6 offset µs | Estimated X5 lead µs | X5 mark on shared timeline µs | X6 mark on shared timeline µs |
|---|---:|---:|---:|---:|---:|
| Front | 3499965 | 3379407 | 770229 | 2729736 | 3379407 |
| Rear | 3566631 | 3412824 | 822369 | 2744262 | 3412824 |

With matching settings already selected, use
`record --seconds 9 --match-wb --highlight-at 5 --frame-map take.csv`
and both worker commands with `--measure`. When a frame plan is
available the coordinator prints `BOOKMARKS`, a JSON array ordered by
time. Each verified mark is independent. Subtract the source trim
from its clip offset to obtain `shared_us`. For example, the Front
X5 mark lands near X5 frame 105 and X6 frame 82. The Front X6 mark
lands near frames 124 and 101. The difference of 649671 µs between
those two marks would make a poor clock correction.

`row` counts from zero after the frame CSV header. `rounding_us`
is the selected slower picture's timestamp minus the shared mark time.
`x5_minus_x6_us` compares the two pictures. Omit marks outside the
overlap or farther than half a slower frame from the nearest row
(allowing half a microsecond of integer rounding). An empty array
means there are no verified marks with a usable match. Keep original
offsets for editing and verify synchronization against a shared cue.

## Matching FreeFrame exposure

On 2026-12-13 both cameras recorded Front FreeFrame 4K30 landscape,
MegaView, horizon on, manual ISO 400 and 1/200 s. A separate test
harness applied and restored the settings around a nine-second pair.
The downloaded MP4s measured first-second medians of 5 ms on both.
ISO was confirmed by settings readback. The clips have different sensor
dimensions despite identical menu resolution.

| Body | Sensor | Frames at 30000/1001 | Duration | Video Mbps |
|---|---|---:|---:|---:|
| X5 | 4608 × 4608 | 252 | 8.4084 s | 104.99 |
| X6 | 3840 × 3840 | 231 | 7.7077 s | 74.30 |

The media clocks put X5 803,776 µs earlier. Trimming 24 X5 frames
left an estimated 2,976 µs lead. This is specific to this pair.

A second nine-second pair used Rear, ISO 200 and 1/50 s. Both saved
MP4s measured 20 ms over the first second. X5 had 250 frames and X6
234, both at 30000/1001. X5 led by 641,235 µs. Trimming 19 X5 frames
left an estimated 7,268 µs lead. Neither estimate establishes optical
synchronization. Both cameras returned to their original settings.

### Require the same manual ISO and shutter

Use the current worker on both hosts. Set each camera to FreeFrame
4K25 or 4K30 landscape, MegaView, horizon on and Manual (Pro on X6). Select
the same [supported ISO and shutter](camera-api.md#manual-iso-and-shutter-choices)
on both. Lens choice can differ.
Append the flag to the coordinator command, outside both worker strings.

```sh
python3 tools/dual-camera.py record --match-manual --seconds 9 \
  --x5 "ssh -o BatchMode=yes bluefin ./dual_usb x5 --measure" \
  --x6 "target/debug/examples/dual_usb x6 --measure"
```

Use `check --match-manual` without seconds for a read-only check.
The coordinator passes the flag to each worker. Each must return
the same `manual=ISO/shutter_microseconds` in READY. Both workers
must append `fps=25` for 4K25. The original 4K30 format has no
frame rate token. Mixed rates cancel even with identical exposure.
At 25 fps, 1/25 s is valid. Shorten it before changing to 30 fps.
Before ARMED
the worker re-reads the profile, checks that the settings remain
valid and echoes the same value. A mismatch cancels before go.
The check never writes a setting. It ran on the Rear pair above and
rejected the restored X5 PureVideo and X6 Full Auto profiles. It
does not compare white balance, scene brightness or color rendering.

Use `--match-wb` instead of `--match-manual` to require the same fixed
white balance as well. Automatic white balance is rejected. Both READY
and ARMED must also echo `wb=KELVIN`. The shutter token uses whole
microseconds rounded from the menu fraction. For instance both cameras
report `manual=640/16667 wb=5000` at ISO 640, 1/60 s and 5000 K.
A shared setting cannot compensate for differences in scene lighting.

A third nine-second Front pair verified these settings in READY and
ARMED on both hosts. Capture had set 1/240 s, ISO 125, then 1/60 s,
ISO 640 and 5000 K. X6 retained the rounded shutter when changing ISO.
Both originals measured a first-second median of 16.667 ms at
30000/1001 fps. X5 led by an estimated 754,326 µs. Trimming 23 X5
frames gave an estimated 13,107 µs residual. All settings restored.


### Verify the shutter in both recordings

On 2026-12-13 both cameras confirmed Manual, ISO 200, 5000 K and the
requested shutter in FreeFrame 4K25. Both MP4 tracks ran at 25 fps.
All eight highlights matched USB. Time estimates come from independent
camera clocks. Neither take establishes frame lock.

| Take | Lens | Requested | X5 recorded | X6 recorded | Estimated X5 lead | Trim X5 frames | Residual X5 minus X6 |
|---|---|---|---|---|---|---|---|
| 23 | Front | 1/25 s | 39.960 ms | 33.333 ms | 887.569 ms | 22 | −7.569 ms |
| 24 | Rear | 1/50 s | 20 ms | 20 ms | 878.528 ms | 22 | +1.472 ms |
| 25 | Front | 1/50 s | 20 ms | 20 ms | 796.599 ms | 20 | +3.401 ms |
| 26 | Rear | 1/25 s | 39.960 ms | 33.333 ms | 827.809 ms | 21 | +12.191 ms |

We checked the saved exposure records again over USB. All 188 X6
samples in take 23 agreed on 33.333 ms. The difference persists past
startup. Swapping shutters between lenses reproduced the same pattern.
Prefer 1/50 when matching these bodies at 4K25. The table uses the
first second of each recording. The cause remains open.

Use `--match-manual` or `--match-wb` and put `--measure` on both
workers. `SHUTTER first_second_ns` is the rounded median from the
first complete second of each FreeFrame file. `SHUTTER_CHECK` compares
each value to the armed shutter and to the other camera within 1% of
the request. The comparison to the command allows another 500 ns for
rounding to microseconds. This is a reporting tolerance. It does
not quantify sensor accuracy. Missing evidence yields `unverified`
unless an available measurement already indicates `mismatch`.
A warning preserves useful clips, time estimates and frame maps.
The check covers shutter metadata only. It cannot verify recorded ISO
or white balance, or measure true integration time.

## Measuring start delay on matched 4K25

Takes 23–26 had no scheduled delay. The X5 led by an estimated
796599–887569 µs. For the next two takes we rounded the median
(853168.5 µs) and used `--x5-delay-us 853169`. This shifts the X5
start, bookmark request and stop together. Both used 9 seconds,
ISO 200, 1/50, 5000 K, landscape MegaView and horizon on.
Both originals in each pair reported 20 ms. All four marks were verified.

| Take | Lens | Estimated X5 minus X6 | Nearest start frames X5 / X6 | Residual | Overlap |
|---|---|---|---|---|---|
| 27 | Front | +55.868 ms | 0 / 1 | +15.868 ms | 7.624132 s |
| 28 | Rear | −7.831 ms | 0 / 0 | −7.831 ms | 7.640000 s |

The second result is inside one 40 ms frame. The first is outside it.
Keep zero as the default. Repeat calibration for a different camera
pair, profile, host or firmware. A new trial's implied delay is the
scheduled X5 delay **minus** the measured X5 minus X6 offset.

## Recover a frame map from a log

Save standard output from one `record` run with `--measure` on each
worker. Keep logs separate. The following command reads that log
offline, prints JSON and writes a new CSV. No camera is opened.

```sh
python3 tools/dual-camera.py replay take.log --frame-map recovered.csv
```

Omit `--frame-map` for JSON only. The version 1 report contains
`x5_delay_us`, `estimate`, `frames` and `bookmarks`, plus `pairs`
when a CSV is created. It recomputes from worker measurements, ignoring
printed edit suggestions. Only highlights with explicit file verification
appear. Legacy MARKS diagnostic lines lack that flag and are omitted.
An incomplete take, poor clock, mixed runs or inconsistent track lengths
prevent CSV creation. An existing destination is never replaced.

To check the source files before creating a CSV, add the two local
originals in camera order to either `replay` or `cue`:

```sh
python3 tools/dual-camera.py replay take.log --originals X5.insv X6.mp4 --frame-map verified.csv
```

Build the current dual_usb example first or specify its local path with
`--inspector`. Its `inspect` command opens no USB session. It compares
camera model, video tracks, dimensions, frame counts, timing and field
24 against the log. It also checks file size when logged and any verified
bookmark offsets. A match checks metadata only. It cannot establish
byte identity, an optical sync point or picture quality. Keep paths out
of shared logs. The JSON includes `original_metadata_matched` only after
both files pass.

On takes 12 and 13 all four local originals matched. Substituting the
X6 original from take 12 into take 13 prevented frame map creation.

The private kit includes the timing lines from take 29 in
`Minute-example.txt`. Using that file in the extracted directory with
`python3 dual-camera.py replay Minute-example.txt` should return a
−12420 µs estimate. Replaying takes 12–30 reproduced 5656 frame pairs.

## Align by a shared event offline

Capture standard output from a single paired record command in a
fresh log file. Pass `--measure` on both workers. Find the same
visible event in the two originals, such as the first frame where a
slate closes. Use zero-based presentation order. For example, if the
event appears on X5 frame 60 and X6 frame 42, run

```sh
python3 tools/dual-camera.py cue take.log --frames 60 42 --frame-map cue.csv
```

This reads the two measured constant frame intervals and counts.
It requires both saves and idle responses. No USB, network, media
clock estimate or original download is needed during this step.
The offset is the X6 event time minus the X5 event time, using
each original's own cadence. It already includes any scheduling delay.
The new CSV contains the chosen pair with zero residual by construction.
This does not prove the two exposures were simultaneous. Inspect
another shared event later in the recordings to check for drift.

For a second visual check, add `--check-frames X5_INDEX X6_INDEX`
to the same command. Pick the first frame showing each event on
each camera. Both second indices must be later and inside their
respective tracks. The command compares the time between events on
X5 with the time between events on X6 using exact frame periods.
For two first-visible observations on one camera, the difference in
frame rounding can span one period. The comparison therefore allows
one period per camera, about 73 ms for 30 and 25 fps. A larger gap
stops CSV creation. A smaller one cannot rule out sub-frame drift.
The command leaves both playback speeds unchanged.

Repeat `--check-frames` in chronological order to check more events.
The CSV stays aligned at the original `--frames` pair. Each CUE_CHECK
compares a later event with that first pair. With three or more events,
CUE_SERIES reports the full range of the observed offsets in microseconds.
The largest and smallest offsets must also agree within the sum of the
two frame periods. Two later events can each pass against the first
and still contradict each other. Repeated or reversed frame indices
on either camera stop the operation.

Four-event tests on all 19 measured pairs used frame indices selected
from each map to check arithmetic and file handling. Repeated indices
were rejected on all 19. No known shared visual cue was
available on the bench. Never substitute camera bookmark times.

## Verify the numerical report offline

In an extracted camera reference kit, run `python3 verify-paired.py`.
In the repository run `python3 tools/verify-paired.py /path/to/report`.
It checks the paired rows, recomputes available photo offsets, checks
the edit trims against the measurements and rebuilds the frame and
bookmark mappings. It also checks each frame difference against the
faster track's half-frame bound. The tool needs Python 3 and the
report files only. It cannot check the actual scene or camera clocks.
Use the kit checksums separately for file integrity.

## Paired 360° timelapse

Select 360 Timelapse, 8K30 (167) and two-second spacing on both.
Leave duration, speed and output zero. Use the current worker on
each host. Run the following for a 30-second command interval.

```sh
python3 tools/dual-camera.py timelapse --seconds 30 \
  --x5 "ssh -o BatchMode=yes bluefin ./dual_usb x5" \
  --x6 "target/debug/examples/dual_usb x6"
```

For five-second spacing on both select `--seconds 60`. The coordinator
requires the same interval and duration from both workers before go.
It adds `--measure` to download each new original temporarily on its
own host. Keep USB and both workers connected through the desktop stop.
There is no device-side stop timer. Each host keeps its own deadline.
The tool leaves settings alone and keeps media on the cameras.

After stop the X5 sometimes returns an empty path. Allow up to five
extra seconds for the album and require exactly one new INSV. A
nonempty conflicting reply fails. Verify group kind 2, stream 4,
3840 × 3840 sensor size, first timestamp, lens and profile.
Count the actual frames of each eye because X5 metadata field 40
can be zero. Compare the two frame counts against each other and
against record 4 timestamps starting at field 24. `regular` requires
one sample per output frame, the first within 100 µs of field 24,
and gaps within 20 ms of the configured interval.

| Desktop interval | Spacing | X5 exposure | X5 frames per eye | X6 frames per eye |
|---|---|---|---:|---:|
| 30 s | 2 s | Full Auto | 8 | 14 |
| 60 s | 5 s | Full Auto | 9 | 11 |
| 30 s | 2 s | Manual ISO 6400, 1/100 | 14 | 12 |

These trials used X5 v1.14.21 and X6 v1.4.165 on 2026-12-13.
The first X5 original was inspected after reconnecting. The next
two runs resolved the saved files automatically. The second X5 stop
returned an empty path, the third returned the original. All restored
the original shooting profiles, intervals and exposure.

The X5 Full Auto shutter was about 1 s in a dark scene. Its
exposure records were spaced 1.6 s apart at both interval settings.
In Manual the record contained 300 samples at about 100 ms spacing
for 14 encoded frames. On X6 the samples matched the encoded count
but the gap between samples four and five spanned two intervals in
all three trials. The evidence cannot establish which pictures match.
`TIMELAPSE_CLOCK` compares first timestamps only. Do not apply a
normal video frame map to accelerated playback or infer one-to-one
alignment from equal spacing settings.

### Native 360 interval photos

Use the same worker commands with `interval` for one 30 s run.
Set both cameras to 360 Interval Photo, PureShot, HDR off, timer
off and matching 5 or 10 s spacing. Use X5 resolution 11 or 12 and X6 25 or 27.
The worker checks these settings without changing them. This action
does not accept a staggered start. Each worker uses lapse kind
Interval, checks capture state 3, stops locally and verifies idle.
Wait for the file list to stabilize and inspect **every** new INSP.
The X5 stop reply named the first image and the X6 named the last
in both automatic 5 s trials. Neither reply describes the entire take.

| Trial on 2026-12-13 | Camera | Saved pixels | Field 24 times from scheduled start (s) |
|---|---|---|---|
| High | X5 | 11904 × 5952 | 1.121, 13.729, 26.488 |
| High | X6 | 15520 × 7760 | 0.203, 12.402, 24.422 |
| Low | X5 | 5888 × 2944 | 1.036, 11.158, 21.207 |
| Low | X6 | 7776 × 3888 | 0.687, 8.749, 16.621, 24.858 |

The table above uses automatic exposure at 5 s spacing. Further
30 s runs yielded the following timestamp estimates.

| Spacing and setup | X5 (s) | X6 (s) |
|---|---|---|
| 5 s high, manual ISO 200 at 1/100 s | 0.563, 14.407, 26.340 | 0.166, 11.278, 21.540 |
| 10 s low, auto | 0.940, 15.899, 31.057 | 0.378, 12.506, 24.100 |
| 10 s high, auto | 1.053, 18.764 | 0.375, 16.847 |

At 10 s low the X5 stop went out at 30.005 s. The reply arrived at
35.290 s with no matching URI. Its third image timestamp fell between
those events. Retain late files and flag timestamps outside the window.
The 2.5 s pairing cutoff stays fixed at both spacings. The offline
report checker recomputes these matches from Paired-intervals.csv
and checks paced offsets in Paired-series.csv when present.

Dimensions come from saved metadata. X5 resolution 12 is named
5952 × 2976 in the enum. Both cameras accepted a reversible low
resolution write with the other queried photo parameters unchanged.
The test fixture restored the 3 s spacing, original timers and high
resolutions, then restored Pure on X5 and FreeFrame on X6.

`INTERVAL` JSON gives two sorted timestamp arrays in microseconds.
Indices start at zero. A candidate pair must be uniquely nearest in
both directions and less than 2.5 s apart. Review the signed X5
minus X6 difference before using a pair. Even the high resolution
take drifted from 0.918 to 2.066 s apart. Only two low resolution
pairs passed this loose filter. Invalid clock samples suppress the
comparison. A shared command deadline cannot guarantee simultaneous
exposures or six images in this scene.

### Computer-paced single photos

Use `series` with the same two worker commands as `photo`. Select
high resolution 360 Single Photo, PureShot, HDR off and timer off.
The coordinator requests **three** separate exposures at offsets 0,
20 and 40 seconds. Both workers stay connected. Each round rechecks
the camera, inventory and host clocks, and requires fresh ARMED and
go messages. The next round needs two verified originals and usable
clock readings. A missed deadline cancels remaining rounds. Check
both cameras before retrying since earlier photos remain saved.

On 2026-12-13 an initial run stopped after two saved pairs when the
best X5 clock query took 20.071 ms. Series workers now allow up to
40 clock samples and reject poor initial timing before arming. The
20 ms cutoff still applies. These complete runs used the same room
and high resolution profiles as above. Each entry is X5 minus X6
in ms, using field 24 and the mean of the two media clock estimates.

| Requested exposure | X5 command offset (µs) | Pair 1 | Pair 2 | Pair 3 |
|---|---:|---:|---:|---:|
| X5 Full Auto, X6 Auto | 0 | −385.099 | −174.061 | −124.510 |
| Manual ISO 200, 1/100 s | 0 | +560.033 | +479.438 | +476.175 |
| Manual ISO 200, 1/100 s | −479438 | +21.010 | +10.007 | −30.342 |

The third run used `--x5-delay-us=-479438`, advancing X5 by the
median difference from the second run. The sign reversed with
automatic exposure. Calibrate separately for the scene and profile.
No compensation is automatic. These are metadata estimates without
a common optical reference. The test fixture verified manual settings
by readback and restored exposure, timers and video modes. The public
command leaves setup to the operator.

### Check still exposure in the originals

Build `cargo build -p cam --example usb_photo_exposure` on each host.
Close any existing USB worker first. From the corresponding host's
PHOTO or SHOT lines, pass one or more **first_us** numbers to the
worker on that host. For example, with two X5 values in shell variables:

```sh
target/debug/examples/usb_photo_exposure x5 "$first" "$second"
```

Select originals only from the last 36 INSP paths in lexical order.
Use the same camera session's files. The timestamps use a boot-relative
clock and cannot serve as permanent IDs. A duplicate or missing timestamp
in this sample aborts selection. The reader fetches the complete selected
JPEGs one at a time into memory. It checks EXIF dimensions against the
trailer, prints only numerical measurements, then checks for idle and
unchanged mode and storage. It does not save the images.

Cross-checked all 57 originals from the five interval runs and five
computer-paced runs (including the partial series) against ExifTool
on 2026-12-13. Dimensions, ISO, exposure program and shutter agreed in
every case. The 24 manual files all report ISO 200 and EXIF program 1.
The twelve X5 shutters were 9,999,000 ns and the twelve X6 shutters were
10,000,000 ns. For the 33 automatic files, X5 reported EXIF program 0
and X6 program 2. These EXIF numbers differ from the USB program enum.
The observed time range was 199.993–249.994 ms on X5 and 33.32–200 ms
on X6. EXIF describes the saved image and cannot establish the timing
of every exposure used in computational processing.

### Matching manual still settings

For high resolution 360 Single Photo, use `--match-manual` with
`check`, `photo` or `series`. Set the same manual ISO and shutter
(1/30 s or faster from the supported list) before starting. Use
`--match-wb` to require matching fixed white balance as well.
The workers read these values before arming and after saving. Any
change between rounds cancels the remaining series even if both
cameras were adjusted together. Each committed shutter can still save.

With 5000 K selected and confirmed, ISO 200, 1/100 s and the same
−479438 µs X5 offset, the three differences were −2.194, −7.650 and
−31.072 ms. The six originals showed EXIF WhiteBalance 1 (manual).
This tag cannot establish the Kelvin value. The camera settings read
back 5000 K. Both cameras returned to automatic white balance, their
original exposure settings, five-second single timers and original
video profiles. Photo-exposures.csv uses zero-based indices. Match it
to Paired-series.csv by model and first_us, or subtract one from shot.

## Validate the whole primary exposure record

For normal video with `--measure`, the worker prints PRIMARY for record
4 of the saved original. Require one exact field 24 anchor, then take
one sample per encoded presentation frame. Reject an incomplete run,
non-increasing timestamps, invalid shutter durations or deviations
of half a frame or more from the track cadence. The leading and trailing
counts identify samples excluded from the comparison. The last and
maximum absolute errors compare exposure timestamps with the encoded
timeline on the **same** camera. They do not measure cross-camera sync.

With `--match-manual`, inspect both `first_second_ns` and `full_clip`
in SHUTTER_CHECK. The latter checks the whole primary shutter range
against the request and across cameras. Missing evidence leaves the
whole-clip check unverified. The report makes no claim about sensor
two, image brightness or the presence of a shared event.

Replayed 10,713 encoded frames in takes 12–29. X5 PureVideo included
27 extra samples before the first frame and four after the last. X5
FreeFrame had 8 and 2 at 4K30, 7 and 1 at 4K25. X6 had none. Both
1/25 s trials at 4K25 retained the 39.960 ms X5 and 33.333 ms X6
reported shutter throughout. The tests below ran on 2026-12-13.

* Take 29 ran for 60 s with X5 360 PureVideo 8K30 and X6 Front
  FreeFrame 6K25. The originals had 1,750 frames per X5 eye and
  1,463 on X6. Estimated overlap was 58.378580 s. The X5 timestamp
  led by 12.420 ms. Bookmarks sent after 30 s landed 674.073 ms
  apart on the estimated shared timeline. At the last exposure,
  deviations from each file's own cadence were −856 and +246 µs.
* Take 30 ran for 30 s on Front FreeFrame 4K25, manual ISO 200,
  1/50 s and 5000 K, with X5 delayed 853169 µs. The estimated
  difference was +69.888 ms. All 733 X5 and 720 X6 samples reported
  20 ms. Treat this as a **timing-only trial**. The X6 HEVC stream
  measured 134786 bits/s. All frames decoded, but each was black
  at 128 × 128. In the same setup, X6 ISO 200 preview was uniform.
  Raising ISO to 3200 or 6400 restored some variation. Both cameras
  returned to the original settings and the saved clips remain on card.

## Recovering a bad clock estimate from audio

With both originals provided, replay first tries the usual media clock estimate.
If that cannot yield a frame plan, it verifies both files against the worker log
before looking for shared sound. Use a measured, complete log from one take.

```sh
python3 tools/dual-camera.py replay take.log --originals X5.insv X6.insv --frame-map recovered.csv
```

The optional audio path needs NumPy, FFmpeg and ffprobe. The JSON field
`audio_fallback` contains the lag and votes from check-pair-audio.py.
The file lag already includes trigger compensation. Applying the requested
delay a second time would shift the edit. Silence, ambiguous sound and
insufficient evidence leave the pair unaligned. A plausible clock estimate
still takes priority, even if the audio disagrees. Verify critical picture
timing with a visible cue. The live command never retries a shutter on a
timing error. See [Multicam](multicam.md) for offline editing.
