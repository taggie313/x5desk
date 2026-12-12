//! Offline comparison of a saved X6 /CONF against the desktop and USB protocol.
use cam::conf::{self, Conf};

fn audit(data: &[u8]) -> Result<String, String> {
    use std::fmt::Write;
    let cf = Conf::parse(0, data)?;
    let sphere = cf
        .blocks
        .iter()
        .find(|b| b.name == "Sphere01F")
        .ok_or("missing X6 Sphere01F block")?;
    if sphere.photo.is_empty() && sphere.video.is_empty() {
        return Err("no advertised 360 modes".into());
    }
    let mut lines = String::new();
    for b in std::iter::once(sphere).chain(cf.blocks.iter().filter(|b| b.name == "Fisheyes01F")) {
        let both = b.name == "Sphere01F";
        for name in b.photo.iter().chain(&b.video) {
            let m = name.as_str();
            let status = if b.mode(m).is_none() {
                "missing mode configuration"
            } else if let Some(mode) = conf::sub(m) {
                match (mode.supported_on_x6(), conf::x6_lens(both, m).is_some()) {
                    (true, true) if m == "PHOTO_SINGLE" => "verified switch and PureShot shutter",
                    (true, true) => "verified switch and shutter",
                    (false, false) => "protocol name matches, USB write blocked",
                    (true, false) => "unsupported for this lens",
                    _ => return Err(format!("{m}: desktop and USB permissions disagree")),
                }
            } else {
                "no matching protocol name"
            };
            let controls = b
                .mode(m)
                .map(|md| {
                    md.keys
                        .iter()
                        .filter(|k| conf::x6_control(both, m, &k.name) && !k.all().is_empty())
                        .map(|k| k.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            let suffix = if controls.is_empty() {
                String::new()
            } else {
                format!(" | {controls}")
            };
            writeln!(lines, "{} {m:24} {status}{suffix}", b.name).unwrap();
        }
    }
    Ok(lines)
}

fn main() -> Result<(), String> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("expected a saved X6 /CONF JSON path")?;
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    print!("{}", audit(&bytes)?);
    Ok(())
}

#[test]
fn x6_360_modes() {
    // Only mode names from v37. No camera files or per-device configuration.
    let data=br#"{"Sphere01F":{
        "photo_sub_mode":["PHOTO_SINGLE","PHOTO_INTERVAL","PHOTO_STARLAPSE"],
        "video_sub_mode":["VIDEO_NORMAL","VIDEO_TIMELAPSE","VIDEO_TIMESHIFT","VIDEO_PURE","VIDEO_BULLETTIME","VIDEO_DASHCAM","VIDEO_LOOPRECORDING","VIDEO_SLOW_MOTION"],
        "PHOTO_SINGLE":{},"PHOTO_INTERVAL":{},"PHOTO_STARLAPSE":{},
        "VIDEO_NORMAL":{},"VIDEO_TIMELAPSE":{},"VIDEO_TIMESHIFT":{},"VIDEO_PURE":{},
        "VIDEO_BULLETTIME":{},"VIDEO_DASHCAM":{},"VIDEO_LOOPRECORDING":{},"VIDEO_SLOW_MOTION":{}
    }}"#;
    let report = audit(data).unwrap();
    assert_eq!(report.lines().count(), 11);
    assert_eq!(report.matches("verified switch and").count(), 11);
    assert_eq!(report.matches("switch only").count(), 0);
    assert_eq!(report.matches("USB write blocked").count(), 0);
    let slow = link::pb::Settings {
        video_mode: link::pb::VideoMode::VideoSlowmo as i32,
        ..Default::default()
    };
    assert_eq!(
        conf::current_for(&slow, true).as_deref(),
        Some("VIDEO_SLOW_MOTION")
    );
    assert_eq!(
        conf::current_for(&slow, false).as_deref(),
        Some("VIDEO_SLOWMO")
    );
    assert_eq!(
        conf::shot("VIDEO_SLOW_MOTION"),
        conf::Shot::Rec(link::pb::RecordMode::Normal)
    );
    assert!(audit(br#"{"Sphere06C":{}}"#).is_err());
}

#[test]
fn single_lens_modes() {
    let data=br#"{"Sphere01F":{"photo_sub_mode":["PHOTO_SINGLE"],"PHOTO_SINGLE":{}},
    "Fisheyes01F":{"photo_sub_mode":["PHOTO_SINGLE"],"video_sub_mode":["VIDEO_NORMAL","VIDEO_SUPER","VIDEO_PURE","VIDEO_LOOPRECORDING","VIDEO_GIMBAL"],
    "PHOTO_SINGLE":{},"VIDEO_NORMAL":{},"VIDEO_SUPER":{},"VIDEO_PURE":{},"VIDEO_LOOPRECORDING":{},"VIDEO_GIMBAL":{}}}"#;
    let report = audit(data).unwrap();
    assert_eq!(
        report
            .lines()
            .filter(|l| l.starts_with("Fisheyes01F") && l.contains("verified switch and"))
            .count(),
        6
    );
}
