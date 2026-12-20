# X-series camera control evidence

Last checked 2026-12-20. This is the development branch's hardware record.
A cell describes the specific test and firmware. It does not promise the same
controls in upstream releases, on other firmware or on a different transport.

| Capability | [X4](x4-usb.md) | [X5](x5-11421.md) | [X6](x6-protocol.md) |
|---|---|---|---|
| Tested body | v1.9.21, /CONF 46 | v1.14.21, /CONF 71 | v1.4.165, /CONF 37 |
| USB control | Windows 11, WinUSB, legacy V1 | macOS, legacy V1 | macOS, UCD2 |
| Identity and capture state | Read in native Windows worker | Read in camera worker | Read on upstream b08addd, including physical reconnect |
| 360 preview | H.264 decoded at 2880×1440 | 2656×1328 in the lens selection run | HEVC decoded at 1920×960, 223 distinct frames in 8 s |
| 360 capture | Single, HDR, Burst, Interval and Starlapse plus seven video modes | Four photo and eight video modes, with decoded originals | Eleven advertised modes switched and fired |
| Single lens | Front and rear Single, Video, Loop and FreeFrame tested | Front and rear Video and Photo, plus mode-specific checks | Front, Rear and Both checked with method 66 and setting 82 |
| Switching during recording | Disabled. No visible cut in the decoded tests | Visible cuts in PureVideo, Loop and FreeFrame at landscape 4K30 | Visible cuts in Video, PureVideo and Loop at 4K30 |
| Media | Windows worker downloaded an original and thumbnail | Paused for preview, resumed and matched an independent read | Current-volume listing and single-connection download, including an 87,814,558-byte original |
| Lens guard field 68 | Bare body reported 6 | Bare body reported 0 | Bare body reported 0, premium guards reported 5 |
| Wireless | Windows BLE authorization, Wi-Fi recording state and 45 decoded preview frames on wall power | BLE advertisement observed, connection unverified | BLE identity and repeat authorization verified. Wi-Fi identity and idle status verified, preview rejected and recording untested |

## How to interpret the evidence

- Use the product string and vendor interface, then confirm model and
  firmware through method 8. All three can enumerate as 2e1a:0002. A missing
  capture reply cannot establish idle. The [USB API guide](camera-api.md)
  covers sync, packet IDs, method numbers and readback rules.
- [X4 capture evidence](x4-usb.md#capture-evidence) counts 17 local lens/mode
  entries, including single lens. The X5 and X6 totals above count 360 modes
  alone. Do not compare those totals as coverage percentages.
- [X4 HDR](x4-usb.md#extended-checks-on-2026-12-14-v1921-configuration-46)
  with PureShot RAW once stayed in state 5 after cancellation. Require
  confirmed PureShot before firing HDR. Bluetooth wake from complete
  shutdown remains unverified in the [Windows tests](x4-usb.md#x4-power-controls-2026-12-18).
- [X5 mode restrictions](x5-11421.md#two-controls-withheld-on-the-x5-in-360-mode)
  include manual Starlapse EV and the InstaFrame panoramic resolution field.
  Check saved dimensions and lens cuts even after a successful reply.
- [X6 HDR and bitrate](x6-protocol.md#hdr-and-recording-bitrate) are separate.
  HDR preference read back, but tone mapping was not established. Requested
  bitrates did not reliably control the recorded rate. Desktop tracking and
  InstaFrame framing do not demonstrate a native subject lock.
- [X6 USB imports](x6-protocol.md#usb-imports) use the current volume. Avoid
  inferring that the same URI addresses a different card. The control API
  and the HTTP tunnel share one sequence counter.
- [X6 optics](seam-benchmark.md) were measured on one camera. Keep field
  presence distinct from zero. The moving nadir taper remains experimental.
  Live preview does not supply the recorded guard tag.

## Repeatable checks

1. Run the [offline API checks](camera-api.md#offline-checks) before a session.
2. Use one USB client. Close other camera tools, choose Control with Android,
   and follow the linked model guide. On Windows, run USB checks natively.
3. For the [X6 preview check](x6-protocol.md#local-usb-preview-check), compare
   the announcement with decoded dimensions. Verify status again after stop.
4. Record the transport, firmware, configuration, lens, mode, starting settings
   and final readback. For captures distinguish a command reply, a state
   transition, a new path, a successful decode and visible image content.
   Preserve existing media and keep actual captures out of public fixtures.
