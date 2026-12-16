//! Real X5 USB captures require explicit opt-in. Start idle in 360 PureVideo.
//! Files remain on the camera. Check their image content separately.
use super::*;

#[test]
fn single_lens_permissions() {
    use pb::Lens::*;
    let config = br#"{"Fisheyes06C":{"video_sub_mode":["VIDEO_NORMAL"],"VIDEO_NORMAL":{
      "record_resolution":{"list":{"default":[
        "3840_2160_24","3840_2160_25","3840_2160_30","3840_2160_50","3840_2160_60",
        "2160_3840_24","2160_3840_25","2160_3840_30","2160_3840_50","2160_3840_60",
        "2720_1530_24","2720_1530_25","2720_1530_30","2720_1530_50","2720_1530_60",
        "1530_2720_24","1530_2720_25","1530_2720_30","1530_2720_50","1530_2720_60",
        "1920_1080_24","1920_1080_25","1920_1080_30","1920_1080_50","1920_1080_60",
        "1080_1920_24","1080_1920_25","1080_1920_30","1080_1920_50","1080_1920_60",
        "1920_1080_100","1920_1080_120","1080_1920_100","1080_1920_120","2720_1530_120"
      ]}},
      "recording_switch_lens":{"list":{"default":["true"]}}
    }}}"#;
    let mut s = St {
        mode: Some("VIDEO_NORMAL".into()),
        vals: Some("VIDEO_NORMAL".into()),
        cap: pb::CaptureState::Recording as i32,
        conf: Some(Arc::new(Conf::parse(71, config).unwrap())),
        ..Default::default()
    };
    s.o.lens = Rear as i32;
    s.o.video_mode = pb::VideoMode::VideoNormal as i32;
    s.o.photo_mode = pb::PhotoMode::PhotoNone as i32;
    s.po.resolution = 24;
    assert!(!s.can_select_sensor());
    s.x5_usb = true;
    assert!(s.can_select_sensor());
    s.param_keys.push(pb::Param::Resolution as i32);
    s.since = Some(Instant::now());
    assert_eq!(s.recording_lens(), None);
    s.since = Some(Instant::now() - Duration::from_secs(4));
    assert_eq!(s.recording_lens(), Some(Front));
    s.o.lens = Front as i32;
    assert_eq!(s.recording_lens(), Some(Rear));
    for id in [
        49, 48, 24, 92, 23, 126, 125, 124, 123, 122, 51, 50, 39, 100, 38, 136, 135, 134, 133, 132,
        53, 52, 29, 81, 40, 85, 71, 64, 82, 68, 150, 28, 151, 88,
    ] {
        s.po.resolution = id;
        assert_eq!(s.recording_lens(), Some(Rear), "wire rate {id}");
    }
    s.o.photo_mode = pb::PhotoMode::PhotoSingle as i32;
    assert_eq!(s.recording_lens(), None);
    s.o.photo_mode = pb::PhotoMode::PhotoNone as i32;
    s.po.resolution = 217;
    assert_eq!(s.recording_lens(), None);
    s.po.resolution = 24;
    s.param_keys.clear();
    assert_eq!(s.recording_lens(), None);
    s.param_keys.push(pb::Param::Resolution as i32);
    s.x5_usb = false;
    assert_eq!(s.recording_lens(), None);
}

#[test]
fn x5_automatic_axes() {
    use pb::params::{Exposure, exposure::Program::*};
    for (program, iso, shutter) in [
        (Manual, 400, 0.02),
        (IsoPriority, 400, 0.),
        (ShutterPriority, 0, 0.02),
        (Auto, 0, 0.),
        (FullAuto, 400, 0.02),
    ] {
        let mut e = Exposure {
            program: program as i32,
            iso: 400,
            shutter: 0.02,
        };
        single_lens_program(&mut e);
        assert_eq!((e.iso, e.shutter), (iso, shutter));
    }
    let mut e = Exposure {
        program: Manual as i32,
        ..Default::default()
    };
    single_lens_program(&mut e);
    assert_eq!((e.iso, e.shutter), (200, 0.01));
}

#[test]
fn x5_loop_requires_matching_sensor_and_profile() {
    use pb::{Lens::*, Param as P};
    let mut s = St {
        x5_usb:true,
        both:true,
        mode:Some("VIDEO_LOOPRECORDING".into()),
        vals:Some("VIDEO_LOOPRECORDING".into()),
        conf:Some(Arc::new(Conf::parse(71, br#"{"Sphere06C":{"video_sub_mode":["VIDEO_LOOPRECORDING"],"VIDEO_LOOPRECORDING":{}}}"#).unwrap())),
        param_keys:vec![P::Resolution as i32,P::Duration as i32],
        ..Default::default()
    };
    s.o.lens = Both as i32;
    s.o.photo_mode = pb::PhotoMode::PhotoNone as i32;
    s.o.video_mode = pb::VideoMode::VideoLooprecording as i32;
    s.po.resolution = 10;
    assert!(s.loop_duration_available());
    s.po.resolution = 167;
    assert!(!s.loop_duration_available());
    s.po.resolution = 24;
    assert!(!s.loop_duration_available());
    s.o.lens = Front as i32;
    s.both = false;
    assert!(s.loop_duration_available());
    s.cap = pb::CaptureState::LoopRecording as i32;
    assert!(!s.loop_duration_available());
    s.cap = 0;
    s.param_keys.pop();
    assert!(!s.loop_duration_available());
}

fn session() -> (Camera, W, Receiver<link::Event>) {
    let (c, events) = Camera::usb().wait().unwrap();
    let (up, _rx) = mpsc::channel();
    let mut w = W {
        tees: Default::default(),
        cam: None,
        sid: 0,
        st: St::default(),
        up,
        wake: Box::new(|| {}),
        bad: false,
        retry: None,
    };
    w.cmd(Cmd::Cam(1, Some(c.clone())));
    assert!(w.st.x5_usb && w.st.both && w.st.cap == 0);
    assert_eq!(w.st.mode.as_deref(), Some("VIDEO_PURE"));
    assert!(w.st.o.battery.as_ref().is_some_and(|b| b.level >= 35));
    assert!(
        w.st.o
            .storage
            .as_ref()
            .is_some_and(|s| s.free > 15_000_000_000 && s.card == 0)
    );
    (c, w, events)
}

fn sent(w: &mut W, cmd: Cmd) -> bool {
    let out = w.act(cmd);
    if !matches!(out, Out::Sent(_)) {
        eprintln!("command failed {out:?}");
        return false;
    }
    true
}

fn restore(w: &mut W, c: &Camera) -> bool {
    use pb::Lens::*;
    if w.st.live {
        sent(w, Cmd::Live(false));
    }
    for _ in 0..12 {
        if c.capture_status().wait().is_ok_and(|s| s.state == 0) {
            break;
        }
        thread::sleep(Duration::from_secs(1));
    }
    w.load();
    if w.st.cap != 0 {
        return false;
    }
    if w.st.mode.as_deref() != Some("VIDEO_NORMAL") && !sent(w, Cmd::Mode("VIDEO_NORMAL".into())) {
        return false;
    }
    if !w.st.both && (!sent(w, Cmd::Lens(1, Rear)) || !sent(w, Cmd::Lens(1, Both))) {
        return false;
    }
    if !sent(w, Cmd::Mode("VIDEO_PURE".into())) {
        return false;
    }
    w.load();
    w.st.x5_usb && w.st.both && w.st.cap == 0 && w.st.mode.as_deref() == Some("VIDEO_PURE")
}

#[test]
fn real_x5_live_cut() {
    let Ok(value) = std::env::var("X5_LIVE_CUT") else {
        return;
    };
    let (mode, expected) = match value.as_str() {
        "1" => ("VIDEO_NORMAL", pb::CaptureState::Recording),
        "pure" => ("VIDEO_PURE", pb::CaptureState::PureRecording),
        "loop" => ("VIDEO_LOOPRECORDING", pb::CaptureState::LoopRecording),
        "super" => ("VIDEO_SUPER", pb::CaptureState::SuperRecording),
        _ => panic!("unknown X5_LIVE_CUT mode"),
    };
    use pb::Lens::*;
    let (c, mut w, events) = session();
    let mut attempted = false;
    let mut ok = (|| {
        if !sent(&mut w, Cmd::Mode("VIDEO_NORMAL".into()))
            || !sent(&mut w, Cmd::Lens(1, Rear))
            || mode != "VIDEO_NORMAL" && !sent(&mut w, Cmd::Mode(mode.into()))
            || w.st.po.resolution != 24
        {
            return false;
        }
        if !sent(&mut w, Cmd::Live(true)) {
            return false;
        }
        thread::sleep(Duration::from_secs(2));
        attempted = true;
        if !sent(&mut w, Cmd::Start) {
            return false;
        }
        for l in [Front, Rear] {
            thread::sleep(Duration::from_secs(8));
            w.status();
            let state = w.st.cap;
            eprintln!(
                "recording state {state}, lens {:?}, target {:?}",
                w.st.o.lens(),
                w.st.recording_lens()
            );
            if !sent(&mut w, Cmd::RecordingLens(1, state, l)) || w.st.o.lens() != l {
                return false;
            }
            let frames = events
                .try_iter()
                .filter(|e| matches!(e,link::Event::Frame(f) if f.kind==link::stream::VIDEO))
                .count();
            eprintln!("preview packets {frames}");
            if frames == 0 || !w.st.live {
                return false;
            }
        }
        thread::sleep(Duration::from_secs(5));
        true
    })();
    if attempted
        && c.capture_status()
            .wait()
            .is_ok_and(|s| s.state == expected as i32)
    {
        if let Out::Sent(Some(uri)) = w.act(Cmd::Stop) {
            eprintln!("clip worker {uri}");
        } else {
            ok = false
        }
    } else {
        ok = false
    }
    assert!(restore(&mut w, &c), "check camera mode");
    c.close().wait().unwrap();
    assert!(ok);
}

// Each check saves the original value, writes only supported values and
// verifies restoration before the next mode or sensor is selected.
fn change(w: &mut W, k: &str, v: &str) -> bool {
    let ok = sent(w, Cmd::Set(k.into(), v.into()));
    w.load();
    let s = &w.st;
    let actual = s
        .conf
        .as_ref()
        .and_then(|cf| s.cur(cf.block(s.both)?.mode(s.mode.as_deref()?)?, k));
    eprintln!(
        "{:?} {:?} {k} requested {v}, read {actual:?}",
        s.o.lens(),
        s.mode
    );
    ok && actual.as_deref() == Some(v)
}

fn exposure(w: &mut W, c: &Camera) -> bool {
    let initial = w.st.po;
    let Some(exp) = initial.video_exposure else {
        return false;
    };
    if exp.program != 5
        || initial.resolution != 24
        || initial.white_balance != 0
        || initial.hdr
        || initial.fov != 14
        || exp.iso != 200
        || exp.shutter != 0.01
    {
        return false;
    }
    let mut ok = true;
    for v in ["ULTRAWIDE", "DEWARP", "LINEAR", "MEGA_VIEW"] {
        if !change(w, "fov_type", v) {
            change(w, "fov_type", "MEGA_VIEW");
            return false;
        }
    }
    let Some(saved) = w.st.preset() else {
        return false;
    };
    let profile = Values::from([
        ("exposure_program".into(), "MANUAL".into()),
        ("exposure_iso".into(), "200".into()),
        ("exposure_shutter_speed".into(), "1/100".into()),
        ("white_balance".into(), "5200".into()),
        ("fov_type".into(), "LINEAR".into()),
    ]);
    let applied = sent(w, Cmd::Preset(1, saved.clone(), profile.clone()));
    w.load();
    let restored = if let Some(now) = w.st.preset() {
        let exact = now.values == profile;
        sent(w, Cmd::Preset(1, now, saved.values.clone())) && exact
    } else {
        false
    };
    w.load();
    ok &= applied && restored && w.st.preset() == Some(saved);
    eprintln!("preset {:?} applied {applied} restored {ok}", w.st.o.lens());
    for (k, v) in [
        ("exposure_program", "MANUAL"),
        ("exposure_iso", "400"),
        ("exposure_shutter_speed", "1/100"),
        ("white_balance", "5200"),
        ("exposure_iso", "200"),
        ("exposure_program", "ISO_PRIORITY"),
        ("exposure_program", "SHUTTER_PRIORITY"),
        ("exposure_program", "AUTO"),
        ("exposure_program", "MANUAL"),
        ("exposure_program", "FULL_AUTO"),
    ] {
        if !change(w, k, v) {
            ok = false;
            break;
        }
    }
    if !c.capture_status().wait().is_ok_and(|s| s.state == 0)
        || !c
            .active_sensor()
            .wait()
            .is_ok_and(|a| a.device == w.st.o.lens)
    {
        return false;
    }
    let params = pb::Params {
        video_exposure: Some(exp),
        white_balance: initial.white_balance,
        ..Default::default()
    };
    // Full Auto retains the last manual values. Restore them first.
    let mut manual = exp;
    manual.program = 3;
    let reset_manual = c
        .set_params(
            &[pb::Param::VideoExposure],
            pb::Params {
                video_exposure: Some(manual),
                ..Default::default()
            },
            pb::Profile::VideoNormal,
        )
        .wait();
    thread::sleep(Duration::from_millis(500));
    let reset = c
        .set_params(
            &[pb::Param::VideoExposure, pb::Param::WhiteBalance],
            params,
            pb::Profile::VideoNormal,
        )
        .wait();
    thread::sleep(Duration::from_millis(800));
    w.load();
    if w.st.po.fov != initial.fov {
        change(w, "fov_type", "MEGA_VIEW");
    }
    let same = w.st.po.fov == initial.fov
        && w.st.po.video_exposure == Some(exp)
        && w.st.po.white_balance == initial.white_balance
        && w.st.po.resolution == initial.resolution;
    eprintln!(
        "restored exposure {same}, {:?}, wb {}",
        w.st.po.video_exposure, w.st.po.white_balance
    );
    ok && reset_manual.is_ok() && reset.is_ok() && same
}

fn loop_check(w: &mut W) -> bool {
    if !sent(w, Cmd::Mode("VIDEO_LOOPRECORDING".into())) {
        return false;
    }
    w.load();
    let k = "record_duration";
    let old = w.st.po.duration.to_string();
    let values = w.st.allowed(k);
    eprintln!(
        "loop {:?} rate {} original {old} allowed {values:?}",
        w.st.o.lens(),
        w.st.po.resolution
    );
    if !w.st.loop_duration_available() || !values.contains(&old) {
        return false;
    }
    let ok = values
        .iter()
        .filter(|v| **v != old)
        .all(|v| change(w, k, v));
    change(w, k, &old) && ok
}

fn lapse_check(w: &mut W, m: &str) -> bool {
    if !sent(w, Cmd::Mode(m.into())) {
        return false;
    }
    w.load();
    let choices = w.st.spacing();
    eprintln!(
        "{m} res {} options {:?} choices {choices:?}",
        w.st.po.resolution, w.st.lapse
    );
    let Shot::Lapse(kind) = conf::shot(m) else {
        return false;
    };
    let Some(initial) = w.st.lapse else {
        return false;
    };
    let mut values = choices.clone();
    values.retain(|&v| v != initial.interval_ms);
    if values.is_empty() {
        return false;
    }
    values.push(initial.interval_ms);
    for ms in values {
        let Some(current) = w.st.lapse else {
            return false;
        };
        let ok = sent(w, Cmd::LapseSpacing(1, kind, current.interval_ms, ms));
        eprintln!("spacing {ms} {:?}", w.st.lapse);
        if !ok {
            if let Some(q) = w.st.lapse
                && q.interval_ms != initial.interval_ms
            {
                sent(
                    w,
                    Cmd::LapseSpacing(1, kind, q.interval_ms, initial.interval_ms),
                );
            }
            return false;
        }
    }
    w.st.lapse == Some(initial)
}

#[test]
fn real_x5_profiles() {
    let Ok(kind) = std::env::var("X5_PROFILE") else {
        return;
    };
    use pb::Lens::*;
    let (c, mut w, _events) = session();
    let mut ok = true;
    if kind == "lapse" {
        for m in ["VIDEO_TIMELAPSE", "PHOTO_INTERVAL"] {
            ok &= lapse_check(&mut w, m);
        }
    } else {
        assert!(matches!(kind.as_str(), "exposure" | "loop"));
        let lenses: &[_] = if kind == "loop" {
            &[Rear, Front, Both]
        } else {
            &[Rear, Front]
        };
        for &l in lenses {
            if !sent(&mut w, Cmd::Mode("VIDEO_NORMAL".into())) || !sent(&mut w, Cmd::Lens(1, l)) {
                ok = false;
                break;
            }
            ok = if kind == "loop" {
                loop_check(&mut w)
            } else {
                exposure(&mut w, &c)
            };
            if !ok {
                break;
            }
        }
    }
    assert!(restore(&mut w, &c), "check camera mode");
    c.close().wait().unwrap();
    assert!(ok)
}

/// Start from 360 PureVideo. This saves three RAW pairs on the card.
#[test]
fn real_x5_raw_pairs() {
    if std::env::var("X5_RAW_PAIRS").as_deref() != Ok("1") {
        return;
    }
    use pb::Lens::*;
    use std::collections::BTreeSet;
    let (c, mut w, _events) = session();
    let list = || -> link::Result<BTreeSet<String>> {
        let mut paths = BTreeSet::new();
        for kind in [pb::Media::VideoPhoto, pb::Media::Raw] {
            paths.extend(c.files(kind, pb::Volume::Camera).wait()?);
        }
        Ok(paths)
    };
    let mut ok = true;
    for lens in [Rear, Front, Both] {
        if !sent(&mut w, Cmd::Mode("VIDEO_NORMAL".into()))
            || !sent(&mut w, Cmd::Lens(1, lens))
            || !sent(&mut w, Cmd::Mode("PHOTO_SINGLE".into()))
        {
            ok = false;
            break;
        }
        w.load();
        let p = w.st.po;
        if p.format != 3
            || p.photo_hdr != 0
            || (lens != Both && p.timer != 0)
            || w.st.o.lens() != lens
        {
            ok = false;
            break;
        }
        let result = (|| -> link::Result<bool> {
            let before = list()?;
            if !change(&mut w, "raw_capture_type", "PURESHOT_RAW") || !sent(&mut w, Cmd::Shoot) {
                return Ok(false);
            }
            for _ in 0..24 {
                thread::sleep(Duration::from_millis(1200));
                if c.capture_status().wait()?.state != 0 {
                    continue;
                }
                let after = list()?;
                if !before.is_subset(&after) {
                    return Ok(false);
                }
                let new = after
                    .difference(&before)
                    .map(std::path::Path::new)
                    .collect::<Vec<_>>();
                if new.len() != 2 {
                    continue;
                }
                let has = |ext: &str| {
                    new.iter()
                        .any(|p| p.extension().is_some_and(|s| s.eq_ignore_ascii_case(ext)))
                };
                if has("dng")
                    && has(if lens == Both { "insp" } else { "jpg" })
                    && new[0].file_stem() == new[1].file_stem()
                {
                    return Ok(true);
                }
            }
            Ok(false)
        })();
        w.load();
        let restored = w.st.cap == 0
            && w.st.o.lens() == lens
            && (w.st.po.format == p.format || change(&mut w, "raw_capture_type", "PURESHOT"))
            && w.st.po.format == p.format
            && w.st.po.photo_hdr == p.photo_hdr
            && w.st.po.timer == p.timer
            && w.st.po.aspect == p.aspect;
        eprintln!("RAW pair {lens:?} {result:?}, restored {restored}");
        if !matches!(result, Ok(true)) || !restored {
            ok = false;
            break;
        }
    }
    assert!(restore(&mut w, &c), "check mode");
    c.close().wait().unwrap();
    assert!(ok);
}

#[test]
fn video_photo_requires_recording_and_capability() {
    let mut s=St{
        mode:Some("VIDEO_NORMAL".into()),vals:Some("VIDEO_NORMAL".into()),
        cap:pb::CaptureState::Recording as i32,
        since:Some(Instant::now()-Duration::from_secs(5)),
        x5_usb:true,param_keys:vec![pb::Param::Resolution as i32],
        conf:Some(Arc::new(Conf::parse(71,br#"{"Fisheyes06C":{"video_sub_mode":["VIDEO_NORMAL"],"VIDEO_NORMAL":{
            "record_resolution":{"list":{"default":["3840_2160_30","3840_2160_60","1080_1920_24","1530_2720_25","2160_3840_30","1920_1080_25"]}},
            "shoot_on_video":{"depend_on":["record_resolution"],"list":{"3840_2160_30":["true"],"3840_2160_60":["true"],"1080_1920_24":["true"],"1530_2720_25":["true"],"2160_3840_30":["true"],"default":["false"]}}
        }}}"#).unwrap())),..Default::default()};
    s.o.lens = pb::Lens::Rear as i32;
    s.o.photo_mode = pb::PhotoMode::PhotoNone as i32;
    s.o.battery = Some(pb::Battery {
        level: 90,
        ..Default::default()
    });
    s.o.storage = Some(pb::Storage {
        free: 10000000000,
        ..Default::default()
    });
    s.po.resolution = 24;
    assert!(s.video_photo().is_some());
    s.cap = 0;
    assert!(s.video_photo().is_none());
    s.cap = pb::CaptureState::Recording as i32;
    for r in [85, 135, 124] {
        s.po.resolution = r;
        assert!(s.video_photo().is_some());
    }
    // No explicit capability for 1080p25, no live check at 4K60.
    s.po.resolution = 52;
    assert!(s.video_photo().is_none());
    s.po.resolution = 23;
    assert!(s.video_photo().is_none());
    s.po.resolution = 24;
    s.x5_usb = false;
    assert!(s.video_photo().is_none());
    s.x5_usb = true;
    s.since = Some(Instant::now());
    assert!(s.video_photo().is_none());
}

#[test]
fn real_x5_video_photos() {
    use pb::CaptureState as C;
    let (mode, expected) = match std::env::var("X5_VIDEO_PHOTOS").as_deref() {
        Ok("1") => ("VIDEO_NORMAL", C::Recording),
        Ok("loop") => ("VIDEO_LOOPRECORDING", C::LoopRecording),
        Ok("super") => ("VIDEO_SUPER", C::SuperRecording),
        _ => return,
    };
    use pb::Lens::*;
    let (c, mut w, events) = session();
    let list = || c.files(pb::Media::VideoPhoto, pb::Volume::Camera).wait();
    let before = list().unwrap();
    let mut started = false;
    let mut ok = (|| {
        if !sent(&mut w, Cmd::Mode("VIDEO_NORMAL".into()))
            || !sent(&mut w, Cmd::Lens(1, Rear))
            || mode != "VIDEO_NORMAL" && !sent(&mut w, Cmd::Mode(mode.into()))
            || w.st.po.resolution != 24
            || !sent(&mut w, Cmd::Live(true))
        {
            return false;
        }
        thread::sleep(Duration::from_secs(2));
        started = true;
        if !sent(&mut w, Cmd::Start) {
            return false;
        }
        for lens in [Rear, Front] {
            thread::sleep(Duration::from_secs(7));
            w.status();
            if lens == Front {
                let state = w.st.cap;
                if !sent(&mut w, Cmd::RecordingLens(1, state, Front)) {
                    return false;
                }
                thread::sleep(Duration::from_secs(3));
                w.status();
            }
            let Some((l, t)) = w.st.video_photo() else {
                eprintln!("snapshot unavailable {:?}", w.st.note);
                return false;
            };
            if l != lens || !sent(&mut w, Cmd::VideoPhoto(1, l, t)) {
                return false;
            }
            let frames = events
                .try_iter()
                .filter(|e| matches!(e,link::Event::Frame(f) if f.kind==link::stream::VIDEO))
                .count();
            eprintln!("photo {l:?} preview {frames} {:?}", w.st.note);
            if frames == 0 || !w.st.live {
                return false;
            }
        }
        thread::sleep(Duration::from_secs(6));
        true
    })();
    if started
        && c.capture_status()
            .wait()
            .is_ok_and(|s| s.state == expected as i32)
    {
        let stop = w.act(Cmd::Stop);
        eprintln!("stop {stop:?}");
        ok &= matches!(stop, Out::Sent(_));
    } else {
        ok = false
    }
    assert!(restore(&mut w, &c), "check camera mode");
    let after = list().unwrap();
    let added = after
        .iter()
        .filter(|u| !before.contains(u))
        .collect::<Vec<_>>();
    for f in &added {
        eprintln!("new {f}");
    }
    c.close().wait().unwrap();
    let missing = before
        .iter()
        .filter(|path| !after.contains(path))
        .collect::<Vec<_>>();
    eprintln!("recording checks {ok}, missing {missing:?}");
    assert!(ok && missing.is_empty());
    let still = if mode == "VIDEO_SUPER" {
        ".insp"
    } else {
        ".jpg"
    };
    assert_eq!(added.iter().filter(|f| f.ends_with(still)).count(), 2);
    assert_eq!(added.iter().filter(|f| f.ends_with(".mp4")).count(), 1);
}

#[test]
fn extra_cuts_require_tested_rate_and_respect_explicit_denial() {
    use pb::{CaptureState as C, Lens::*, VideoMode as V};
    for (m, v, cap) in [
        ("VIDEO_PURE", V::VideoPure, C::PureRecording),
        ("VIDEO_SUPER", V::VideoSuper, C::SuperRecording),
        (
            "VIDEO_LOOPRECORDING",
            V::VideoLooprecording,
            C::LoopRecording,
        ),
    ] {
        let config = r#"{"Fisheyes06C":{"video_sub_mode":["MODE"],"MODE":{
            "record_resolution":{"list":{"default":["3840_2160_30","3840_2160_25"]}}FLAG
        }}}"#
            .replace("MODE", m);
        let cfg = |flag: &str| {
            Some(Arc::new(
                Conf::parse(71, config.replace("FLAG", flag).as_bytes()).unwrap(),
            ))
        };
        let mut s = St {
            mode: Some(m.into()),
            vals: Some(m.into()),
            x5_usb: true,
            cap: cap as i32,
            param_keys: vec![pb::Param::Resolution as i32],
            since: Some(Instant::now() - Duration::from_secs(5)),
            conf: cfg(""),
            ..Default::default()
        };
        s.o.lens = Rear as i32;
        s.o.video_mode = v as i32;
        s.o.photo_mode = pb::PhotoMode::PhotoNone as i32;
        s.po.resolution = 24;
        assert_eq!(s.recording_lens(), Some(Front), "{m}");
        s.po.resolution = 48;
        assert_eq!(s.recording_lens(), Some(Front));
        s.po.resolution = 23;
        assert_eq!(s.recording_lens(), None); // absent in this configuration
        assert_eq!(
            s.single_rate(m, "3840_2160_60", true),
            m == "VIDEO_LOOPRECORDING"
        );
        assert!(!s.single_rate(m, "3840_2160_100", true));
        s.po.resolution = 24;
        s.conf = cfg(r#","shoot_on_video":{"list":{"default":["true"]}}"#);
        s.o.battery = Some(pb::Battery {
            level: 90,
            ..Default::default()
        });
        s.o.storage = Some(pb::Storage {
            free: 10000000000,
            ..Default::default()
        });
        assert_eq!(s.video_photo().is_some(), m != "VIDEO_PURE");
        if m == "VIDEO_SUPER" {
            s.freeframe_still = Some(Instant::now());
            assert!(s.video_photo().is_none());
            assert!(s.recording_lens().is_none());
            s.freeframe_still = Some(Instant::now() - Duration::from_secs(6));
            assert!(s.video_photo().is_some());
            assert_eq!(s.recording_lens(), Some(Front));
        }
        s.cap = C::Recording as i32;
        assert!(s.video_photo().is_none());
        s.cap = cap as i32;
        s.conf = cfg(r#","recording_switch_lens":{"list":{"default":["false"]}}"#);
        assert_eq!(s.recording_lens(), None);
        s.x5_usb = false;
        s.x6 = true;
        s.conf = cfg("");
        assert_eq!(s.recording_lens(), None);
    }
}

#[test]
fn x5_zero_resolution_must_be_explicit() {
    let cf = Conf::parse(
        71,
        br#"{"Sphere06C":{"video_sub_mode":["VIDEO_NORMAL"],"VIDEO_NORMAL":{
        "record_resolution":{"list":{"default":["3840_1920_30","7680_3840_30"]}}
    }}}"#,
    )
    .unwrap();
    let m = cf.block(true).unwrap().mode("VIDEO_NORMAL").unwrap();
    let mut s = St {
        x5_usb: true,
        both: true,
        mode: Some("VIDEO_NORMAL".into()),
        ..Default::default()
    };
    assert!(s.cur(m, "record_resolution").is_none());
    s.param_keys.push(pb::Param::Resolution as i32);
    assert_eq!(
        s.cur(m, "record_resolution").as_deref(),
        Some("3840_1920_30")
    );
}

/// Select every 360° standard Video profile without recording.
/// Start from 8K30 with AdaptiveTone in standard Video, then enter PureVideo.
#[test]
fn real_x5_panorama_rates() {
    if std::env::var("X5_PANORAMA_RATES").as_deref() != Ok("1") {
        return;
    }
    let (c, mut w, _events) = session();
    let ok = (|| {
        if !sent(&mut w, Cmd::Mode("VIDEO_NORMAL".into())) {
            return false;
        }
        w.load();
        let start = w.st.po;
        let key = "record_resolution";
        let rates = w.st.allowed(key);
        if start.resolution != 167 || start.p3 != 1 || !start.hdr || start.log || rates.len() != 20
        {
            return false;
        }
        let mut good = true;
        let mut pairs = 0;
        for v in &rates {
            if !change(&mut w, key, v) {
                good = false;
                break;
            }
            if !w.st.allowed("hdr_switch").is_empty() {
                let original = w.st.po.hdr;
                let off = change(&mut w, "hdr_switch", &(!original).to_string());
                let back = change(&mut w, "hdr_switch", &original.to_string());
                if !off || !back {
                    good = false;
                    break;
                }
                pairs += 1;
            }
            eprintln!(
                "resolution {}, AdaptiveTone {} program {:?}",
                w.st.po.resolution,
                w.st.po.p3,
                w.st.po.video_exposure.map(|e| e.program())
            );
        }
        let back = change(&mut w, key, "7680_3840_30");
        let end = w.st.po;
        let restored = back
            && start.resolution == end.resolution
            && (
                start.p3,
                start.hdr,
                start.log,
                start.video_exposure,
                start.lens_exposure,
                start.white_balance,
            ) == (
                end.p3,
                end.hdr,
                end.log,
                end.video_exposure,
                end.lens_exposure,
                end.white_balance,
            );
        eprintln!("panorama profile restored {restored}, HDR pairs {pairs}");
        good && restored && pairs == 12
    })();
    assert!(restore(&mut w, &c), "check camera mode");
    c.close().wait().unwrap();
    assert!(ok);
}

#[test]
fn x5_panorama_hdr_requires_a_reported_supported_rate() {
    let cf = Conf::parse(
        71,
        br#"{"Sphere06C":{"video_sub_mode":["VIDEO_NORMAL"],"VIDEO_NORMAL":{
        "record_resolution":{"list":{"default":["3840_1920_30","7680_3840_30"]}},
        "hdr_support":{"list":{"default":["3840_1920_30"]}},
        "hdr_switch":{"list":{"default":["true","false"]}}
    }}}"#,
    )
    .unwrap();
    let mut s = St {
        x5_usb: true,
        both: true,
        conf: Some(Arc::new(cf)),
        mode: Some("VIDEO_NORMAL".into()),
        ..Default::default()
    };
    s.po.hdr = true;
    let k = "hdr_switch";
    assert!(s.allowed(k).is_empty());
    s.param_keys.push(pb::Param::Resolution as i32);
    assert!(s.allowed(k).is_empty());
    s.param_keys.push(pb::Param::Hdr as i32);
    assert_eq!(s.allowed(k), ["true", "false"]);
    s.po.resolution = 167;
    assert!(s.allowed(k).is_empty());
    s.x5_usb = false;
    assert_eq!(s.allowed(k), ["true", "false"]);
}

#[test]
fn x5_supported_recording_profiles() {
    let s = St {
        x5_usb: true,
        ..Default::default()
    };
    let video = [
        49, 48, 24, 92, 23, 126, 125, 124, 123, 122, 51, 50, 39, 100, 38, 136, 135, 134, 133, 132,
        53, 52, 29, 81, 40, 150, 28, 85, 71, 64, 82, 68, 151, 88,
    ];
    let pure = [
        49, 48, 24, 126, 125, 124, 51, 50, 39, 136, 135, 134, 53, 52, 29, 85, 71, 64,
    ];
    let freeframe = [
        49, 48, 24, 126, 125, 124, 51, 50, 39, 100, 38, 136, 135, 134, 133, 132, 53, 52, 29, 81,
        40, 85, 71, 64, 82, 68, 31, 54, 55, 311, 312, 313, 215, 216, 67, 294, 65, 296, 297, 278,
        279, 280, 41, 56, 57, 308, 309, 62, 218, 42, 58, 59, 167, 166, 165, 291, 292, 293, 288,
        289, 299, 300, 302, 303, 304,
    ];
    for (mode, rates) in [
        ("VIDEO_NORMAL", video.as_slice()),
        ("VIDEO_LOOPRECORDING", &video),
        ("VIDEO_PURE", &pure),
        ("VIDEO_SUPER", &freeframe),
    ] {
        for &id in rates {
            let name = pb::Resolution::try_from(id)
                .unwrap()
                .as_str_name()
                .strip_prefix("RESOLUTION_")
                .unwrap();
            assert!(s.single_rate(mode, name, true), "{mode} {name}");
            assert_eq!(conf::val(conf::Slot::Res, name), Some(f64::from(id)));
            let still = match mode {
                "VIDEO_PURE" => false,
                "VIDEO_SUPER" => true,
                _ => pure.contains(&id),
            };
            assert_eq!(s.still_rate(mode, name), still, "{mode} {name}");
        }
    }
    assert!(s.single_rate("VIDEO_LOOPRECORDING", "1080_1920_120", true));
    assert!(!s.single_rate("VIDEO_PURE", "1920_1080_60", true));
    assert!(!s.single_rate("VIDEO_LOOPRECORDING", "2720_1530_120", true));
    assert!(!s.single_rate("VIDEO_SELFIE", "3840_2160_30", true));
}
