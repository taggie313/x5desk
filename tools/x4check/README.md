# Tom’s Insta360 X4 compatibility check

The first run tests whether X5Desk can talk to your camera over USB. The X4 has
not yet been verified on hardware. A report from a failed connection is useful.

## Windows 10/11 on Intel or AMD x64

1. Use Extract All to unpack the whole ZIP into a writable folder.
   Close camera apps. Connect one idle X4 with a USB data cable.
   Choose Control with Android if available. Wait for Windows to detect it.
2. Double-click Run X4 Check.cmd. Read the sharing notice. Press R for
   the read-only run. Allow up to a few minutes. Keep the camera connected.
3. Review the new USB-*.json and X4-report-*.jsonl files in Reports in
   Notepad. Send both to Josh privately along with the camera firmware
   and exact USB menu wording. A partial report or just one file helps.
   If nothing appears, tell Josh the error and what the camera displayed.
4. Optional after a successful read, run again with P for preview or F
   followed by Y for a single photo as described below. To share a sample,
   copy just the new original from the card separately after the run.
   A 360 photo may show everyone around you and embed device, time or GPS data.

The Windows launcher adds a separate USB report using Windows PowerShell.
It includes matching devices' names, driver service, status and instance IDs
which may include serial numbers. D collects just that report. No automatic
uploads. If the app cannot open the camera, its control interface may lack
WinUSB. No driver changes or administrator access are requested. This is an
unsigned test build. If Windows blocks it, stop and tell Josh the message.

## Apple silicon Mac

1. Unzip the whole kit into a writable folder. Keep the launcher and x4check together.
   This is a local test build for M-series Macs, ad-hoc signed and not notarized.
   If macOS blocks it, stop and tell Josh the message. No admin access is required.
2. Close X5Desk, Insta360 Studio and any app using the camera. Leave the X4 idle.
   Double-click **Run X4 Check.command** and press Return for the read-only test.
3. Turn on the X4 and connect it directly with a USB data cable. Choose
   **Control with Android** or the USB Android control option if offered.
   If you only see webcam or storage options, tell Josh which ones you see.
4. Wait for the completion message. The USB scan lasts up to 45 seconds, then the
   connection and checks can take another couple of minutes. Keep the camera
   connected until the check ends.
5. Open **Reports** next to the launcher. Review the newest **X4-report-….jsonl**
   in a text editor and send it to Josh, even if the checks were incomplete.
   Include the camera firmware and USB menu wording if the model check failed.
   No photos or video files are needed.

## Optional follow-up runs

- **P** starts and stops a brief preview. It counts video and gyro packets.
  No images are saved. A packet count does not confirm a decodable picture.
- **PHOTO** on Mac or **F** then **Y** on Windows requests one real photo. Only do this if you want a new file.
  Select 360° Single Photo, PureShot, no timer and HDR off before connecting.
  Have a charged battery and over 1 GB free. Point the camera at something
  nonprivate. The test skips capture if it cannot confirm the prerequisites.
  If the result is uncertain, check the card before repeating. The photo stays on it.

The tool never requests a mode change, recording, deletion, format, clock sync
or firmware update. It makes no upload. Reports contain USB IDs, system type,
firmware, camera modes, numeric settings, file counts and test outcomes.
The JSONL report omits serial numbers, Wi-Fi details, file paths, media and raw configuration.
A failed check may reflect a cable, USB mode, driver or protocol difference.

## Source build

Use a current Rust compiler with edition 2024 support. In the source kit open
a terminal in tools/x4check. Run each command separately.

```sh
cargo test --locked --release
cargo run --locked --release -- --read
```

Use --preview or --photo instead of --read only for the optional runs above.
Use --scan-only for an immediate USB inventory without opening a camera.
The command-line version writes reports in its working directory. Dependencies
may need an internet connection during compilation. Other platforms and drivers
are unverified. The tool uses the existing X5 USB framing as a compatibility test.

Required Notice: Copyright 2026 Andreas Monitzer (https://github.com/anlumo/x5desk)
