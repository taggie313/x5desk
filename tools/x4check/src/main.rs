//! Standalone hardware checks. No camera discovery or mode changes in the main app.
use link::{Camera, Event, code, pb};
use nusb::{DeviceInfo, MaybeFuture};
use serde_json::{Value, json};
use std::{
    fs::OpenOptions,
    io::{self, Write},
    sync::mpsc::Receiver,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
type Result<T> = std::result::Result<T, String>;
const T: Duration = Duration::from_secs(8);
#[derive(Clone, Copy, PartialEq, Debug)]
enum Run {
    Read,
    Preview,
    Photo,
}
fn error(e: link::Error) -> String {
    use link::Error::*;
    match e {
        NoDevice => "USB device unavailable".into(),
        Busy => "camera busy".into(),
        Timeout => "timeout".into(),
        Silent(n) => format!("no sync marker in {n} bytes"),
        Status(n, _) => format!("camera status {n}"),
        Io(e) => format!("USB I/O {:?}", e.kind()),
        Decode(_) => "unexpected reply".into(),
        Desync => "unexpected framing".into(),
        Closed => "connection closed".into(),
        _ => "transport error".into(),
    }
}
#[cfg(any(target_os = "windows", test))]
fn windows_ready(
    vid: u16,
    pid: u16,
    driver: Option<&str>,
    x4: bool,
    interfaces: &[[u8; 3]],
) -> bool {
    x4 && (vid, pid) == (0x2e1a, 0x0002)
        && driver.is_some_and(|s| s.eq_ignore_ascii_case("WinUSB"))
        && interfaces.iter().any(|i| i[0] == 0 && i[1] == 255)
}

// Driver assignment can precede the Windows device actually starting.
#[cfg(windows)]
fn windows_started(d: &DeviceInfo) -> bool {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "cfgmgr32")]
    unsafe extern "system" {
        fn CM_Locate_DevNodeW(node: *mut u32, id: *mut u16, flags: u32) -> u32;
        fn CM_Get_DevNode_Status(status: *mut u32, problem: *mut u32, node: u32, flags: u32)
        -> u32;
    }
    let mut id: Vec<_> = d.instance_id().encode_wide().chain([0]).collect();
    let (mut node, mut status, mut problem) = (0, 0, 0);
    const DN_STARTED: u32 = 0x8;
    // SAFETY: owned, terminated UTF-16 buffer and local output fields live for
    // both synchronous calls. The node is used only after successful lookup.
    unsafe {
        CM_Locate_DevNodeW(&mut node, id.as_mut_ptr(), 0) == 0
            && CM_Get_DevNode_Status(&mut status, &mut problem, node, 0) == 0
            && problem == 0
            && status & DN_STARTED != 0
    }
}

fn detect(wait: Duration, report: &mut dyn FnMut(Value)) -> Result<DeviceInfo> {
    let start = Instant::now();
    let mut last = Value::Null;
    loop {
        let mut devices = vec![];
        let mut candidates = vec![];
        for d in nusb::list_devices()
            .wait()
            .map_err(|_| "USB enumeration failed")?
        {
            if !matches!(d.vendor_id(), 0x2e1a | 0x4255)
                && !(d.vendor_id() == 0x070a
                    && d.product_string()
                        .is_some_and(|n| n.starts_with("Insta360")))
            {
                continue;
            }
            let x4 = matches!(d.product_string(), Some("Insta360 X4" | "X4"));
            let interfaces: Vec<_> = d
                .interfaces()
                .map(|i| [i.interface_number(), i.class(), i.subclass()])
                .collect();
            #[cfg(target_os = "windows")]
            let ready = windows_ready(d.vendor_id(), d.product_id(), d.driver(), x4, &interfaces)
                && windows_started(&d);
            #[cfg(not(target_os = "windows"))]
            let ready = true;
            let app = ready
                && matches!(d.vendor_id(), 0x2e1a | 0x4255)
                && d.product_id() != 0x100a
                && (interfaces.iter().any(|i| i[0] == 0 && i[1] == 255)
                    || (cfg!(target_os = "macos") && interfaces.is_empty()));
            devices.push(json!({"vid":d.vendor_id(),"pid":d.product_id(),"version":d.device_version(),"interfaces":interfaces,"x4":x4,"app":app}));
            if x4 && app {
                candidates.push(d)
            }
        }
        let current = json!(devices);
        if last != current {
            report(json!({"usb":current}));
            last = current;
        }
        if candidates.len() > 1 {
            return Err("connect only one X4".into());
        }
        if let Some(d) = candidates.pop() {
            return Ok(d);
        }
        if start.elapsed() >= wait {
            return Err("no matching X4 in USB control mode".into());
        }
        thread::sleep(Duration::from_millis(100));
    }
}
// Export only shooting-mode identifiers and numeric choices. Never export raw config.
fn capabilities(data: &[u8]) -> Result<Value> {
    let conf: Value =
        serde_json::from_slice(data).map_err(|_| "configuration JSON not recognized")?;
    let mut modes = vec![];
    for (block, b) in conf.as_object().ok_or("missing blocks")? {
        let lens = if block.starts_with("Sphere") {
            "sphere"
        } else if block.starts_with("Fisheyes") {
            "single"
        } else {
            continue;
        };
        for k in ["video_sub_mode", "photo_sub_mode", "live_sub_mode"] {
            for m in b[k]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if !["PHOTO_", "VIDEO_", "LIVE_"]
                    .iter()
                    .any(|p| m.starts_with(p))
                    || m.len() > 60
                    || !m
                        .bytes()
                        .all(|c| c.is_ascii_uppercase() || c == b'_' || c.is_ascii_digit())
                {
                    continue;
                }
                let mut entry = json!({"lens":lens,"mode":m});
                for key in [
                    "record_resolution",
                    "photo_resolution",
                    "white_balance",
                    "lapse_time",
                    "record_duration",
                    "photography_self_timer",
                ] {
                    let vals: Vec<_> = b[m][key]["list"]["default"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .filter(|v| {
                            v.len() < 30
                                && v.bytes()
                                    .all(|c| c.is_ascii_digit() || matches!(c, b'_' | b'.'))
                        })
                        .take(128)
                        .collect();
                    if !vals.is_empty() {
                        entry[key] = json!(vals);
                    }
                }
                modes.push(entry)
            }
        }
    }
    if modes.is_empty() {
        return Err("no recognized shooting modes".into());
    }
    Ok(json!(modes))
}
fn idle(c: &Camera) -> Result<()> {
    if c.capture_status().wait().map_err(error)?.state == 0 {
        Ok(())
    } else {
        Err("camera is busy, no further checks".into())
    }
}
fn settings(c: &Camera) -> Result<pb::ReadSettingsReply> {
    use pb::Setting::*;
    let keys = [
        Model, Firmware, PhotoMode, VideoMode, Lens, Battery, Storage,
    ]
    .map(|k| k as i32)
    .to_vec();
    let r: pb::ReadSettingsReply = c
        .call(code::READ_SETTINGS, &pb::ReadSettings { keys }, T)
        .wait()
        .map_err(error)?;
    if !matches!(
        r.settings.as_ref().map(|o| o.model.as_str()),
        Some("Insta360 X4" | "X4")
    ) {
        return Err("camera did not identify as X4".into());
    }
    Ok(r)
}
fn inventory(c: &Camera) -> Result<u32> {
    let q = pb::ListFiles {
        media: pb::Media::VideoPhoto as i32,
        offset: 0,
        limit: 1,
        volume: 0,
    };
    let r: pb::ListFilesReply = c.call(code::LIST_FILES, &q, T).wait().map_err(error)?;
    Ok(r.total)
}
fn preview(c: &Camera, rx: &Receiver<Event>, report: &mut dyn FnMut(Value)) -> Result<()> {
    idle(c)?;
    let sent = c.live_start().wait();
    let mut video = 0;
    let mut gyro = 0;
    if sent.is_ok() {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(5) {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(Event::Frame(f)) if !f.data.is_empty() => match f.kind {
                    link::stream::VIDEO => video += 1,
                    link::stream::GYRO => gyro += 1,
                    _ => {}
                },
                Ok(Event::Closed(_)) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    break;
                }
                _ => {}
            }
        }
    }
    if matches!(sent, Ok(_) | Err(link::Error::Timeout)) {
        c.live_stop().wait().map_err(error)?;
    }
    report(json!({"preview_video_packets":video,"gyro_packets":gyro}));
    sent.map_err(error)?;
    if video == 0 {
        return Err("no video packets".into());
    }
    idle(c)
}
fn photo(c: &Camera, report: &mut dyn FnMut(Value)) -> Result<()> {
    use pb::{Param as P, Setting as S};
    let count = inventory(c)?;
    let r = settings(c)?;
    let s = r.settings.unwrap();
    if ![S::PhotoMode, S::VideoMode, S::Lens]
        .iter()
        .all(|k| r.keys.contains(&(*k as i32)))
        || (s.photo_mode, s.video_mode, s.lens) != (0, 100, pb::Lens::Both as i32)
        || !s
            .storage
            .is_some_and(|v| v.card == 0 && v.free > 1_000_000_000)
        || !s
            .battery
            .is_some_and(|b| b.scale > 0 && b.level as u64 * 5 >= b.scale as u64)
    {
        return Err("photo requires confirmed 360 Single Photo, storage and battery".into());
    }
    let p = c
        .params(
            &[P::Format, P::Timer, P::PhotoHdr],
            pb::Profile::PhotoSingle,
        )
        .wait()
        .map_err(error)?;
    if ![P::Format, P::Timer, P::PhotoHdr]
        .iter()
        .all(|k| p.keys.contains(&(*k as i32)))
        || !p
            .params
            .is_some_and(|v| v.format == 3 && v.timer == 0 && v.photo_hdr == 0)
    {
        return Err("photo requires confirmed PureShot, timer off and HDR off".into());
    }
    idle(c)?;
    report(json!({"one_photo_requested":true}));
    let reply = c.take_photo(pb::TakePhoto { kind: 0, format: 3 }).wait();
    report(match reply {
        Ok(r) => json!({"photo_reply":r.photo.is_some()}),
        Err(e) => json!({"photo_error":error(e)}),
    });
    for _ in 0..15 {
        thread::sleep(Duration::from_secs(1));
        if idle(c).is_ok() && inventory(c)? > count {
            return Ok(());
        }
    }
    Err("photo not confirmed, check card before repeating".into())
}
fn check(c: &Camera, rx: &Receiver<Event>, run: Run, report: &mut dyn FnMut(Value)) -> Result<()> {
    let r = settings(c)?;
    let o = r.settings.unwrap();
    let fw = &o.firmware;
    let safe = fw.len() <= 40
        && fw
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'v' | b'V' | b'-' | b'_'));
    report(
        json!({"model":"X4","firmware":if safe{fw.as_str()}else{"unrecognized"},"keys":r.keys,"photo":o.photo_mode,"video":o.video_mode,"lens":o.lens,"storage_state":o.storage.map(|s|s.card)}),
    );
    idle(c)?;
    let mut partial = false;
    let mut record = |test: &str, result: Result<Value>| {
        partial |= result.is_err();
        report(match result {
            Ok(v) => json!({"check":test,"result":v}),
            Err(s) => json!({"check":test,"error":s}),
        });
    };
    record("file_count", inventory(c).map(|n| json!(n)));
    record(
        "configuration",
        (|| {
            let r: pb::LocateFileReply = c
                .call(code::LOCATE_FILE, &pb::LocateFile { kind: 3 }, T)
                .wait()
                .map_err(error)?;
            if r.uri != "/CONF" {
                return Err("unexpected configuration location".into());
            }
            let data = c.get("/CONF").wait().map_err(error)?;
            Ok(json!({"version":r.version,"modes":capabilities(&data)?}))
        })(),
    );
    use pb::{Param as P, Profile as F};
    for (name, f) in [
        ("single", F::PhotoSingle),
        ("video", F::VideoNormal),
        ("interval", F::PhotoInterval),
        ("timelapse", F::VideoTimelapse),
        ("loop", F::VideoLooprecording),
    ] {
        let rr = c
            .params(
                &[
                    P::Resolution,
                    P::PhotoResolution,
                    P::WhiteBalance,
                    P::Ev,
                    P::Format,
                    P::Fov,
                    P::Timer,
                ],
                f,
            )
            .wait()
            .map_err(error);
        record(name,rr.and_then(|q|{
 let v=q.params.ok_or("empty profile")?;
 if q.keys.is_empty(){return Err("no confirmed profile fields".into())}
 Ok(json!({"keys":q.keys,"resolution":v.resolution,"photo_resolution":v.photo_resolution,"white_balance":v.white_balance,"ev":v.ev,"format":v.format,"fov":v.fov,"timer":v.timer}))
 }));
    }
    match run {
        Run::Preview => preview(c, rx, report)?,
        Run::Photo => photo(c, report)?,
        Run::Read => {}
    }
    idle(c)?;
    if partial {
        Err("one or more reads unsupported or incomplete".into())
    } else {
        Ok(())
    }
}
fn main() -> io::Result<()> {
    let (run, wait) = match std::env::args().nth(1).as_deref() {
        None | Some("--read") => (Run::Read, if cfg!(windows) { 120 } else { 45 }),
        Some("--preview") => (Run::Preview, 45),
        Some("--photo") => (Run::Photo, 45),
        Some("--scan-only") => (Run::Read, 0),
        _ => {
            eprintln!("Expected --read, --preview, --photo or --scan-only");
            std::process::exit(2)
        }
    };
    let name = format!(
        "X4-report-{}.jsonl",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
    );
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&name)?;
    println!("Saving {name}. Connect the X4 and select USB control mode.");
    let clock = Instant::now();
    let mut report = |mut v: Value| {
        v["elapsed_ms"] = json!(clock.elapsed().as_millis());
        println!("{v}");
        writeln!(f, "{v}").expect("report write failed");
    };
    report(
        json!({"suite":4,"system":std::env::consts::OS,"arch":std::env::consts::ARCH,"run":format!("{run:?}")}),
    );
    let result = (|| -> Result<()> {
        let d = detect(Duration::from_secs(wait), &mut report)?;
        if wait == 0 {
            return Ok(());
        }
        report(json!({"stage":"USB sync"}));
        let (c, rx) = Camera::x4_check(d).wait().map_err(error)?;
        let checks = check(&c, &rx, run, &mut report);
        let close = c.close().wait().map_err(error);
        report(json!({"closed":close.is_ok()}));
        checks.and(close)
    })();
    report(json!({"complete":result.is_ok(),"reason":result.as_ref().err()}));
    if result.is_err() {
        std::process::exit(1)
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost::Message;
    use std::sync::{Arc, Mutex};
    const CONF:&[u8]=br#"{"Sphere04":{"video_sub_mode":["VIDEO_NORMAL"],"VIDEO_NORMAL":{"record_resolution":{"list":{"default":["3840_2160_30","private"]}}},"serial":"private"},"wifi":"private"}"#;
    fn session(model: &'static str, state: i32, run: Run) -> (Result<()>, Vec<u16>, String) {
        let seen = Arc::new(Mutex::new(vec![]));
        let commands = seen.clone();
        let mut shots = 0;
        let (camera, rx, _sim) = Camera::sim(
            move |id, q| {
                commands.lock().unwrap().push(id);
                let bytes = match id {
                    code::READ_SETTINGS => {
                        let keys = pb::ReadSettings::decode(q).unwrap().keys;
                        assert!(!keys.contains(&15) && !keys.contains(&36));
                        pb::ReadSettingsReply {
                            keys,
                            settings: Some(pb::Settings {
                                model: model.into(),
                                serial: "private".into(),
                                firmware: "v1.0".into(),
                                video_mode: 100,
                                lens: 3,
                                battery: Some(pb::Battery {
                                    level: 80,
                                    scale: 100,
                                    ..Default::default()
                                }),
                                storage: Some(pb::Storage {
                                    free: 5_000_000_000,
                                    ..Default::default()
                                }),
                                ..Default::default()
                            }),
                        }
                        .encode_to_vec()
                    }
                    code::CAPTURE_STATUS => pb::CaptureStatus { state, elapsed: 0 }.encode_to_vec(),
                    code::READ_PARAMS => pb::ReadParamsReply {
                        keys: pb::ReadParams::decode(q).unwrap().keys,
                        params: Some(pb::Params {
                            format: 3,
                            ..Default::default()
                        }),
                    }
                    .encode_to_vec(),
                    code::LIST_FILES => pb::ListFilesReply {
                        uris: vec!["private".into()],
                        total: 20 + shots,
                    }
                    .encode_to_vec(),
                    code::LOCATE_FILE => pb::LocateFileReply {
                        uri: "/CONF".into(),
                        version: 42,
                        ..Default::default()
                    }
                    .encode_to_vec(),
                    code::TAKE_PHOTO => {
                        shots += 1;
                        pb::TakePhotoReply::default().encode_to_vec()
                    }
                    _ => return (400, vec![]),
                };
                (200, bytes)
            },
            |uri| (uri == "/CONF").then(|| Arc::new(CONF.to_vec())),
            10_000_000,
        )
        .unwrap();
        let mut text = String::new();
        let r = check(&camera, &rx, run, &mut |v| text.push_str(&v.to_string()));
        camera.close().wait().unwrap();
        let methods = seen.lock().unwrap().clone();
        (r, methods, text)
    }
    #[test]
    fn read_only() {
        let (r, ids, report) = session("Insta360 X4", 0, Run::Read);
        assert!(r.is_ok(), "{r:?} {report}");
        assert!(ids.iter().all(|id| matches!(
            *id,
            code::READ_SETTINGS
                | code::CAPTURE_STATUS
                | code::READ_PARAMS
                | code::LIST_FILES
                | code::LOCATE_FILE
        )));
        assert!(!report.contains("private") && report.contains("3840_2160_30"));
    }
    #[test]
    fn refuse_other_model() {
        let (r, ids, _) = session("Insta360 X6", 0, Run::Photo);
        assert!(r.is_err());
        // A clean link close makes one final read to drain the pipe.
        assert_eq!(ids, [code::READ_SETTINGS, code::CAPTURE_STATUS]);
    }
    #[test]
    fn refuse_busy() {
        let (r, ids, _) = session("Insta360 X4", 1, Run::Photo);
        assert!(r.is_err());
        assert_eq!(
            ids,
            [
                code::READ_SETTINGS,
                code::CAPTURE_STATUS,
                code::CAPTURE_STATUS
            ]
        );
    }
    #[test]
    fn one_shot() {
        let (r, ids, report) = session("Insta360 X4", 0, Run::Photo);
        assert!(r.is_ok(), "{report}");
        assert_eq!(ids.iter().filter(|&&id| id == code::TAKE_PHOTO).count(), 1);
        assert!(!ids.contains(&code::DELETE_FILES));
    }
    #[test]
    fn preview_stops_without_frames() {
        let methods = Arc::new(Mutex::new(vec![]));
        let trace = methods.clone();
        let (camera, rx, _) = Camera::sim(
            move |id, _| {
                trace.lock().unwrap().push(id);
                (200, vec![])
            },
            |_| None,
            1000000,
        )
        .unwrap();
        assert!(preview(&camera, &rx, &mut |_| {}).is_err());
        camera.close().wait().unwrap();
        let calls = methods.lock().unwrap();
        assert!(calls.contains(&code::START_PREVIEW) && calls.contains(&code::STOP_PREVIEW));
        assert!(!calls.contains(&code::START_RECORDING));
    }
    #[test]
    fn malformed() {
        assert!(capabilities(b"{}").is_err());
        assert!(capabilities(b"bad data").is_err());
    }
}

#[test]
fn winusb_only_after_x4_identity_and_control_interface() {
    let vendor = [[0, 255, 0]];
    assert!(windows_ready(0x2e1a, 2, Some("winusb"), true, &vendor));
    for driver in [None, Some("USBSTOR"), Some("usbccgp"), Some("")] {
        assert!(!windows_ready(0x2e1a, 2, driver, true, &vendor));
    }
    assert!(!windows_ready(0x2e1a, 2, Some("WinUSB"), false, &vendor));
    assert!(!windows_ready(
        0x070a,
        0x4026,
        Some("WinUSB"),
        true,
        &vendor
    ));
    assert!(!windows_ready(
        0x2e1a,
        2,
        Some("WinUSB"),
        true,
        &[[0, 8, 6]]
    ));
    assert!(!windows_ready(0x2e1a, 2, Some("WinUSB"), true, &[]));
}
