//! Read-only cross-camera exposure check. Run one instance on each USB host.
//! No file names, account details or camera identifiers in the report.
use link::{
    Camera,
    pb::{Media::VideoPhoto, Setting::*, Volume},
};
use std::time::{Duration, Instant};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn check(c: &Camera, model: &str) -> Result<()> {
    let idle = || -> Result<()> {
        if c.capture_status().wait()?.state == 0 {
            Ok(())
        } else {
            Err("camera busy".into())
        }
    };
    idle()?;
    let before = c
        .settings(&[
            Model, Firmware, Lens, VideoMode, PhotoMode, Storage, Battery,
        ])
        .wait()?;
    if before.model != model {
        return Err("wrong model".into());
    }
    let sensor = c.active_sensor().wait()?.device;
    if sensor != before.lens {
        return Err("sensor mismatch".into());
    }
    println!(
        "{} {} lens {:?} video {:?} photo {:?} battery {}",
        model,
        before.firmware,
        before.lens(),
        before.video_mode(),
        before.photo_mode(),
        before
            .battery
            .as_ref()
            .map_or_else(|| "unknown".to_owned(), |b| format!("{}%", b.level))
    );
    idle()?;
    let mut paths = c.files(VideoPhoto, Volume::Camera).wait()?;
    paths.retain(|u| u.to_ascii_lowercase().ends_with(".insv"));
    paths.sort_unstable();
    paths.dedup();
    println!("{} INSV originals", paths.len());
    let mut count = 0;
    if c.is_x6() {
        idle()?;
        let internal = c.files(VideoPhoto, Volume::Internal).wait()?;
        idle()?;
        let sd = c.files(VideoPhoto, Volume::Sd).wait()?;
        paths.retain(|u| internal.contains(u) != sd.contains(u));
    }
    for u in paths.iter().rev().take(30) {
        idle()?;
        let m = media::insv::Meta::parse(&c.file_extra(u, 1).wait()?);
        if m.camera != model || !matches!(m.stream, 3 | 4) || m.frames == 0 || m.frames > 1800 {
            continue;
        }
        let pair = cam::shutter::camera(c, u)?;
        println!(
            "sample {}: {} frames, sensor 0 {:.4} ms, sensor 1 {:.4} ms",
            count + 1,
            m.frames,
            pair[0],
            pair[1]
        );
        count += 1;
        if count == 4 {
            break;
        }
    }
    idle()?;
    let after = c
        .settings(&[
            Model, Firmware, Lens, VideoMode, PhotoMode, Storage, Battery,
        ])
        .wait()?;
    if (
        before.model,
        before.lens,
        before.video_mode,
        before.photo_mode,
        before.storage,
    ) != (
        after.model,
        after.lens,
        after.video_mode,
        after.photo_mode,
        after.storage,
    ) {
        return Err("camera state changed".into());
    }
    println!("idle, mode and storage unchanged");
    if count == 0 {
        return Err("no compatible clips in sample".into());
    }
    Ok(())
}
fn main() -> Result<()> {
    let (model, plug) = match std::env::args().nth(1).as_deref() {
        Some("x5") => ("Insta360 X5", link::Plug::App),
        Some("x6") => ("Insta360 X6", link::Plug::X6App),
        _ => return Err("usage: usb_shutters x5|x6".into()),
    };
    let start = Instant::now();
    let mut last = None;
    loop {
        let actual = link::scan();
        if last != Some(actual) {
            println!("USB {actual:?}");
            last = Some(actual);
        }
        if actual == plug {
            break;
        }
        if start.elapsed() > Duration::from_secs(300) {
            return Err("timed out waiting for Android control mode".into());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    let (c, _rx) = if plug == link::Plug::App {
        Camera::usb()
    } else {
        Camera::x6_usb()
    }
    .wait()?;
    let result = check(&c, model);
    let close = c.close().wait();
    result?;
    Ok(close?)
}
