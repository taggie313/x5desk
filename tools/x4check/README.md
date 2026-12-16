Insta360 X4  /  Windows guide v4  /  Intel or AMD x64, Windows 10 or 11

Tom, you picked the right mode. Windows reported Code 28 on the control
device. This check listens for two minutes and starts reading automatically
when it recognizes an X4 with WinUSB and the right control interface.

BEFORE YOU CONNECT

1. Extract All from X4-v4-Windows.zip. Keep Support next to Start X4 Check.exe.
   Close camera apps and disconnect all Insta360 cameras. Turn the X4 on.
   Leave its USB cable unplugged. Avoid connecting other USB devices.
2. Open Start X4 Check.exe. The guide needs no admin rights and never installs
   a driver. If Windows blocks the guide, stop and tell Josh.
3. Optional preparation for Code 28: use the Official Zadig website button
   (https://zadig.akeo.ie/). Download Zadig from there and verify its digital
   signature is valid and from Akeo Consulting. If you want to install WinUSB,
   open Zadig before the test and leave it ready. It needs administrator
   approval. Do not install anything yet. You can also run the test without it.

CONNECT ONCE

4. Click Start read-only check. Wait for "Connect the X4 now". Connect the X4
   directly with a USB data cable. Tap Control with Android on the camera.
   Keep it connected. If the guide shows WinUSB or starts reading, skip to 7.

ONLY IF THE GUIDE CURRENTLY SHOWS "Missing driver (Code 28)"

5. Installing a Windows driver is optional and persists after the test. Other
   cameras may share the control ID, so this may affect their control software.
   In Zadig, select the newly appeared X4. If hidden, use Options > List All
   Devices. Check ALL of the following before proceeding.

   - Device name identifies the X4. USB ID reads 2E1A 0002.
   - Current driver is NONE. The guide still shows Code 28.
   - Target driver is WinUSB. The button says Install Driver.

   NEVER change 070A 4026, USBSTOR, mass storage, a hub or a composite device.
   Never click Replace Driver. If the name, ID or existing driver is unclear,
   the selection changes, or the X4 disappears, stop and send the report.
6. If all checks match and you agree, click Install Driver once. Let it finish
   even if the guide times out. Keep USB connected during installation.
   If the X4 returns to its USB menu after setup, tap Control with Android once.
   If the timer has finished, unplug after setup and start again from step 4.

FINISH

7. Wait for step 3 of 3 and any installation to finish. Click Review report,
   then Open folder. Reply privately to Josh with X4-v4.txt and your firmware
   version. A partial result helps. If the combined report failed, include
   USB-timeline.txt and the JSONL instead. No photos or video needed.

The guide makes no camera setting changes and uploads nothing. It records
USB IDs, timing, driver services and errors for devices changing during the
test, plus camera settings and file counts if available. Review before sharing.
If the installer reports a problem, stop and include the exact message.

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

For the Windows GUI, install MinGW-w64 with x86_64-w64-mingw32-gcc and
x86_64-w64-mingw32-windres. Add the Rust x86_64-pc-windows-gnu target. From
tools/x4check in the full repository run python3 package.py OUTPUT --windows.
To build just the guide in an extracted source kit, run the following and put
the Rust Windows release binary in Support next to the guide.

    x86_64-w64-mingw32-windres -O coff guide.rc guide.o
    x86_64-w64-mingw32-gcc -std=c11 -mwindows -municode -Os -s guide.c guide.o -o guide.exe -lsetupapi -lcfgmgr32 -lshell32

Required Notice: Copyright 2026 Andreas Monitzer (https://github.com/anlumo/x5desk)
