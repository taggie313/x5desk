//! Exercise the desktop worker through native USB, without GUI or clock sync.
//! Requires an idle X4 v1.9.21 in 360 HDR Photo. See docs/x4-usb.md.
use cam::capture::{Cmd, Out, St, Worker};
use link::{Camera, pb};
use std::time::Duration;
fn ask(w: &Worker, n: u64, cmd: Cmd) -> Result<St, String> {
    w.tx.send(Cmd::Ask {
        n,
        c: Box::new(cmd),
        seen: None,
    })
    .map_err(|_| "worker stopped")?;
    loop {
        let (_, s) =
            w.rx.recv_timeout(Duration::from_secs(45))
                .map_err(|_| "no report")?;
        if let Some((id, out)) = &s.out
            && *id == n
        {
            println!(
                "{n} {:?} lens {} status {} mode values {:?} X4 {} live {}",
                s.mode, s.o.lens, s.cap, s.vals, s.x4_usb, s.live
            );
            match out {
                Out::Sent(_) => return Ok(s),
                Out::No(e) | Out::Failed(e) => return Err(e.clone()),
            }
        }
    }
}
fn limit(c: &Camera, profile: pb::Profile) -> Result<u32, String> {
    let r = c
        .params(&[pb::Param::IsoMax], profile)
        .wait()
        .map_err(|e| e.to_string())?;
    if !r.keys.contains(&(pb::Param::IsoMax as i32)) {
        return Err("missing ISO limit".into());
    }
    Ok(r.params.ok_or("no parameters")?.iso_max)
}

fn test(c: &Camera, action: &str) -> Result<(), String> {
    let w = Worker::spawn(|| {});
    w.tx.send(Cmd::Cam(1, Some(c.clone())))
        .map_err(|_| "worker stopped")?;
    let (_, s) =
        w.rx.recv_timeout(Duration::from_secs(25))
            .map_err(|_| "no initial state")?;
    println!(
        "Initial mode {:?}, X4 {}, profile {:?}, configuration {:?}",
        s.mode,
        s.x4_usb,
        s.vals,
        s.conf.as_ref().map(|c| c.version)
    );
    if !s.o.battery.as_ref().is_some_and(|b| b.level > 20)
        || !s
            .o
            .storage
            .as_ref()
            .is_some_and(|v| v.card == 0 && v.free > 5_000_000_000)
        || !s.x4_usb
        || s.cap != 0
        || !s.x4_shutter("PHOTO_HDR")
    {
        return Err("requires idle 360 X4 HDR Photo".into());
    }
    if action == "--accessories" || action == "--freeframe-rates" {
        use pb::Setting::*;
        let o = c
            .settings(&[
                Battery,
                Storage,
                Wifi,
                Clock,
                RemoteVersion,
                RemoteType,
                X4Status103,
                X4Status150,
            ])
            .wait()
            .map_err(|e| e.to_string())?;
        println!(
            "Status 103 {:?}, 150 {:?}, remote {:?}, firmware reported {}",
            o.x4_status_103,
            o.x4_status_150,
            o.remote_type,
            o.remote_version.is_some()
        );
        if o.battery.is_none() || o.storage.is_none() {
            return Err("regular settings missing".into());
        }
        if action == "--accessories" {
            return Ok(());
        }
    }
    if action == "--recent-shutters" {
        let mut names = c
            .files(pb::Media::VideoPhoto, pb::Volume::Camera)
            .wait()
            .map_err(|e| e.to_string())?;
        names.sort_by(|a, b| b.rsplit('/').next().cmp(&a.rsplit('/').next()));
        for name in names
            .iter()
            .filter(|n| n.to_lowercase().ends_with(".insv"))
            .take(3)
        {
            let m =
                media::insv::Meta::parse(&c.file_extra(name, 1).wait().map_err(|e| e.to_string())?);
            println!(
                "Frame {} {:?} {} fps {} ms shutter {:?}",
                m.first_frame,
                m.dimension,
                m.fps,
                m.duration_ms,
                cam::shutter::camera(c, name)
            );
        }
        return Ok(());
    }
    // Rate and mode changes can reset ISO limits even on inactive profiles.
    let limits = [
        pb::Profile::PhotoSingle,
        pb::Profile::VideoNormal,
        pb::Profile::PhotoHdr,
    ]
    .into_iter()
    .map(|f| limit(c, f).map(|v| (f, v)))
    .collect::<Result<Vec<_>, _>>()?;
    let mut started = false;
    let freeframe = action == "--freeframe-still";
    let looping = action == "--loop-still";
    let video_still = action == "--video-still" || freeframe || looping;
    let mut restore_rate = false;
    let mut original_format = None;
    let mut needed_recovery = false;
    let profile = if freeframe {
        pb::Profile::VideoSuper
    } else if looping {
        pb::Profile::VideoLooprecording
    } else {
        pb::Profile::VideoNormal
    };
    let format = || -> Result<i32, String> {
        let r = c
            .params(&[pb::Param::Format], profile)
            .wait()
            .map_err(|e| e.to_string())?;
        if !r.keys.contains(&(pb::Param::Format as i32)) {
            return Err("format unavailable".into());
        }
        Ok(r.params.ok_or("missing format")?.format)
    };
    let result = (|| -> Result<(), String> {
        if action == "--freeframe-rates" {
            ask(&w, 70, Cmd::Mode("VIDEO_NORMAL".into()))?;
            for (i, sensor) in [pb::Lens::Front, pb::Lens::Rear].into_iter().enumerate() {
                let n = 80 + 10 * i as u64;
                ask(&w, n, Cmd::Lens(1, sensor))?;
                let frame = ask(&w, n + 1, Cmd::Mode("VIDEO_SUPER".into()))?;
                let rates = frame.allowed("record_resolution");
                println!("{sensor:?} FreeFrame choices {}", rates.len());
                let key = "record_resolution".to_string();
                if rates.len() != 65 || frame.po.resolution != 24 {
                    return Err("expected 65 choices and 4K30".into());
                }
                let changes = (|| -> Result<(), String> {
                    for (j, (name, id)) in [
                        ("3840_3840_30", 167),
                        ("2160_3840_30", 124),
                        ("2720_1530_60", 38),
                        ("4000_3000_30", 31),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let v = ask(&w, n + 2 + j as u64, Cmd::Set(key.clone(), name.into()))?;
                        if v.po.resolution != id || v.o.lens != sensor as i32 {
                            return Err(format!("readback mismatch {name}"));
                        }
                    }
                    Ok(())
                })();
                let initial = ask(&w, n + 6, Cmd::Set(key, "3840_2160_30".into()))?;
                if initial.po.resolution != 24 {
                    return Err("4K30 restoration failed".into());
                }
                ask(&w, n + 7, Cmd::Mode("VIDEO_NORMAL".into()))?;
                changes?;
            }
            return Ok(());
        }
        if action == "--controls" {
            for (i, (m, key, required)) in [
                ("PHOTO_SINGLE", "raw_capture_type", "PURESHOT_RAW"),
                ("PHOTO_BURST", "burst_capture_params", "5/1"),
                ("PHOTO_INTERVAL", "photo_resolution", "5952_2976"),
                ("VIDEO_TIMESHIFT", "accelerate_frequency", "10"),
                ("VIDEO_LOOPRECORDING", "record_duration", "60"),
                ("VIDEO_TIMELAPSE", "lapse_time", "5"),
            ]
            .into_iter()
            .enumerate()
            {
                let s = ask(&w, 40 + i as u64, Cmd::Mode(m.into()))?;
                let options = s.allowed(key);
                println!("{m} {key} {options:?}, spacing {:?}", s.spacing());
                if !options.iter().any(|v| v == required)
                    || matches!(m, "PHOTO_INTERVAL" | "VIDEO_TIMELAPSE")
                        && !s.spacing().contains(&5000)
                {
                    return Err(format!("missing option for {m}"));
                }
            }
            return Ok(());
        }
        if video_still {
            let list = || {
                c.files(pb::Media::VideoPhoto, pb::Volume::Camera)
                    .wait()
                    .map_err(|e| e.to_string())
            };
            let before = list()?;
            ask(&w, 50, Cmd::Mode("VIDEO_NORMAL".into()))?;
            let flat = ask(&w, 51, Cmd::Lens(1, pb::Lens::Rear))?;
            if flat.po.resolution != 24 {
                return Err("requires single-lens 4K30".into());
            }
            if freeframe {
                let s = ask(&w, 58, Cmd::Mode("VIDEO_SUPER".into()))?;
                if s.po.resolution != 24 {
                    return Err("requires FreeFrame 4K30".into());
                }
            }
            if looping {
                let s = ask(&w, 58, Cmd::Mode("VIDEO_LOOPRECORDING".into()))?;
                if s.po.resolution != 24 || !s.allowed("record_duration").contains(&"60".into()) {
                    return Err("requires Loop 4K30 and duration control".into());
                }
            }
            original_format = Some(format()?);
            if freeframe {
                restore_rate = true;
                ask(
                    &w,
                    59,
                    Cmd::Set("record_resolution".into(), "1920_1080_30".into()),
                )?;
            }
            println!(
                "Video format before {:?}, after mode setup {}",
                original_format,
                format()?
            );
            ask(&w, 52, Cmd::Live(true))?;
            started = true;
            ask(&w, 53, Cmd::Start)?;
            let deadline = std::time::Instant::now() + Duration::from_secs(15);
            let (l, t) = loop {
                let (_, s) = w
                    .rx
                    .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                    .map_err(|_| "still unavailable")?;
                if let Some(pair) = s.video_photo() {
                    break pair;
                }
                if std::time::Instant::now() >= deadline {
                    return Err("still timeout".into());
                }
            };
            if l != pb::Lens::Rear {
                return Err("sensor changed".into());
            }
            let shot = ask(&w, 54, Cmd::VideoPhoto(1, l, t));
            std::thread::sleep(Duration::from_secs(5));
            ask(&w, 55, Cmd::Stop)?;
            started = false;
            ask(&w, 56, Cmd::Live(false))?;
            shot?;
            std::thread::sleep(Duration::from_secs(2));
            let after = list()?;
            let added = |ext: &str| {
                after
                    .iter()
                    .any(|n| !before.contains(n) && n.to_lowercase().ends_with(ext))
            };
            if !added(".mp4")
                || !added(if freeframe { ".insp" } else { ".jpg" })
                || !before.iter().all(|n| after.contains(n))
            {
                return Err("missing video or still, or earlier file missing".into());
            }
            println!(
                "Confirmed new MP4 and still, inventory {} -> {}",
                before.len(),
                after.len()
            );
            return Ok(());
        }
        if action == "--capture" {
            let before = c
                .files(pb::Media::VideoPhoto, pb::Volume::Camera)
                .wait()
                .map_err(|e| e.to_string())?;
            let manual = ask(&w, 20, Cmd::Mode("PHOTO_SINGLE".into()))?;
            println!(
                "Photo capacity {}, timer {:?}, sizes {:?}",
                manual.po.time_left,
                manual.photo_delays("PHOTO_SINGLE"),
                manual.allowed("photo_resolution")
            );
            if manual.po.format != 3 || manual.po.timer > 5 {
                return Err("unexpected photo configuration".into());
            }
            ask(&w, 21, Cmd::Shoot)?;
            for _ in 0..24 {
                std::thread::sleep(Duration::from_millis(500));
                if c.capture_status().wait().is_ok_and(|s| s.state == 0) {
                    break;
                }
            }
            let after = c
                .files(pb::Media::VideoPhoto, pb::Volume::Camera)
                .wait()
                .map_err(|e| e.to_string())?;
            if after.len() <= before.len() || !before.iter().all(|f| after.contains(f)) {
                return Err("photo inventory".into());
            }
            let v = ask(&w, 22, Cmd::Mode("VIDEO_NORMAL".into()))?;
            println!(
                "Video capacity {}, rate {}, manual options {:?}",
                v.po.time_left,
                v.po.resolution,
                v.allowed("exposure_program")
            );
            started = true;
            ask(&w, 23, Cmd::Start)?;
            std::thread::sleep(Duration::from_secs(3));
            let during = c.capture_status().wait();
            let stop = ask(&w, 24, Cmd::Stop);
            stop?;
            started = false;
            if !during.is_ok_and(|s| s.state == 1) {
                return Err("recording status".into());
            }
            std::thread::sleep(Duration::from_secs(2));
            let end = c
                .files(pb::Media::VideoPhoto, pb::Volume::Camera)
                .wait()
                .map_err(|e| e.to_string())?;
            println!(
                "Inventory {} -> {} -> {}",
                before.len(),
                after.len(),
                end.len()
            );
            if end.len() <= after.len() || !after.iter().all(|f| end.contains(f)) {
                return Err("video inventory".into());
            }
            return Ok(());
        }

        let s = ask(&w, 1, Cmd::Mode("VIDEO_NORMAL".into()))?;
        let preset = s.preset().ok_or("no preset")?;
        println!(
            "Settings {:?}, resolutions {:?}",
            preset.values,
            s.allowed("record_resolution")
        );
        let key = "white_balance";
        let old = preset.values.get(key).ok_or("no wb")?;
        if old != "0" || !s.allowed(key).contains(&"5000".to_string()) {
            return Err("unexpected WB".into());
        }
        let changed = ask(&w, 2, Cmd::Set(key.into(), "5000".into()));
        let restored = match changed.as_ref().ok().and_then(|s| s.preset()) {
            Some(p) => ask(&w, 3, Cmd::Preset(1, p, preset.values.clone())),
            None => Err("no updated preset".into()),
        };
        if !restored
            .as_ref()
            .is_ok_and(|s| s.preset() == Some(preset.clone()))
        {
            ask(&w, 4, Cmd::Set(key.into(), old.clone()))?;
            changed?;
            return Err("preset restore not verified".into());
        }
        let live = ask(&w, 5, Cmd::Live(true));
        std::thread::sleep(Duration::from_secs(2));
        ask(&w, 6, Cmd::Live(false))?;
        live?;
        for (i, lens) in [pb::Lens::Front, pb::Lens::Rear, pb::Lens::Both]
            .into_iter()
            .enumerate()
        {
            let s = ask(&w, 7 + i as u64, Cmd::Lens(1, lens))?;
            if s.o.lens != lens as i32 {
                return Err("lens readback".into());
            }
        }
        Ok(())
    })();
    if started
        && c.capture_status().wait().is_ok_and(|s| {
            s.state
                == if freeframe {
                    17
                } else if looping {
                    18
                } else {
                    1
                }
        })
    {
        ask(&w, 30, Cmd::Stop)?;
    }
    if video_still && result.is_err() {
        let _ = ask(&w, 57, Cmd::Live(false));
    }
    if let Some(old) = original_format {
        if c.capture_status().wait().map_err(|e| e.to_string())?.state != 0
            || c.active_sensor().wait().map_err(|e| e.to_string())?.device != 2
        {
            return Err("check rear lens before restoration".into());
        }
        println!("Video format after capture {}", format()?);
        if restore_rate {
            ask(
                &w,
                60,
                Cmd::Set("record_resolution".into(), "3840_2160_30".into()),
            )?;
        }
        let now = format()?;
        println!("Video format after rate restoration {now}");
        if old == 5 && now == 3 {
            needed_recovery = true;
            c.set_params(
                &[pb::Param::Format],
                pb::Params {
                    format: old,
                    ..Default::default()
                },
                profile,
            )
            .wait()
            .map_err(|e| e.to_string())?;
            std::thread::sleep(Duration::from_millis(800));
        }
        if format()? != old {
            return Err("video format not restored".into());
        }
    }
    let current = c.active_sensor().wait().map_err(|e| e.to_string())?.device;
    if current != 3 {
        if freeframe || looping || action == "--freeframe-rates" && result.is_err() {
            ask(&w, 61, Cmd::Mode("VIDEO_NORMAL".into()))?;
        }
        ask(&w, 11, Cmd::Lens(1, pb::Lens::Both))?;
    }
    let end = ask(&w, 12, Cmd::Mode("PHOTO_HDR".into()))?;
    if !end.x4_shutter("PHOTO_HDR") || end.cap != 0 {
        return Err("mode not restored".into());
    }
    for &(profile, iso_max) in &limits {
        if limit(c, profile)? != iso_max {
            if c.capture_status().wait().map_err(|e| e.to_string())?.state != 0 {
                return Err("camera busy during restoration".into());
            }
            c.set_params(
                &[pb::Param::IsoMax],
                pb::Params {
                    iso_max,
                    ..Default::default()
                },
                profile,
            )
            .wait()
            .map_err(|e| e.to_string())?;
            std::thread::sleep(Duration::from_millis(600));
        }
    }
    for (profile, old) in limits {
        if limit(c, profile)? != old {
            return Err(format!("{profile:?} ISO limit not restored"));
        }
    }
    println!("Verified idle HDR Photo and original ISO limits");
    result?;
    if needed_recovery {
        return Err("Diagnostic restored format because Stop did not restore it".into());
    }
    Ok(())
}
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let action = match args.as_slice() {
        [a] if a == "--recent-shutters" || a == "--accessories" || a == "--verify-x4-writes" => a,
        [a, b]
            if a == "--verify-x4-writes"
                && matches!(
                    b.as_str(),
                    "--capture"
                        | "--controls"
                        | "--freeframe-rates"
                        | "--video-still"
                        | "--freeframe-still"
                        | "--loop-still"
                ) =>
        {
            b
        }
        _ => return Err("read docs/x4-usb.md before running".into()),
    };
    let (c, _rx) = Camera::usb().wait().map_err(|e| e.to_string())?;
    let res = test(&c, action);
    c.close().wait().map_err(|e| e.to_string())?;
    res
}
