# Tom’s Insta360 X4 compatibility check

The first run tests whether X5Desk can talk to your camera over USB. The X4 has
not yet been verified on hardware. A report from a failed connection is useful.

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
- **PHOTO** requests one real photo. Only do this if you want a new file.
  Select 360° Single Photo, PureShot, no timer and HDR off before connecting.
  Have a charged battery and over 1 GB free. Point the camera at something
  nonprivate. The test skips capture if it cannot confirm the prerequisites.
  If the result is uncertain, check the card before repeating. The photo stays on it.

The tool never requests a mode change, recording, deletion, format, clock sync
or firmware update. It makes no upload. Reports contain USB IDs, system type,
firmware, camera modes, numeric settings, file counts and test outcomes.
The tool omits serial numbers, Wi-Fi details, file paths, media and raw configuration.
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
