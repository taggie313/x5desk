//! Read-only cross-camera exposure check. Run one instance on each USB host.
//! No file names, account details or camera identifiers in the report.
use link::{
    Camera,
    pb::{Media::VideoPhoto, Setting::*, Volume},
};
use std::time::{Duration, Instant};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn check(c: &Camera, model: &str, freeframe: bool) -> Result<()> {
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
    let suffix = if freeframe { ".mp4" } else { ".insv" };
    paths.retain(|u| u.to_ascii_lowercase().ends_with(suffix));
    paths.sort_unstable();
    paths.dedup();
    if freeframe {
        // MP4 names have different prefixes by mode. Sort by the date
        // and time following that prefix before limiting the sample.
        paths.sort_by_key(|u| {
            cam::album::name(u)
                .split_once('_')
                .map(|(_, key)| key.to_owned())
        });
    }
    println!("{} {suffix} originals", paths.len());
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
        let raw = match c.file_extra(u, 1).wait() {
            Ok(bytes) => bytes,
            Err(link::Error::Status(500, _)) if c.is_x5_usb() => continue,
            Err(e) => return Err(e.into()),
        };
        let m = media::insv::Meta::parse(&raw);
        if m.camera != model
            || if freeframe {
                !cam::shutter::freeframe(&m) || !(1000..=60000).contains(&m.duration_ms)
            } else if c.is_x6() {
                !matches!(m.stream, 3 | 4) || m.frames == 0 || m.frames > 1800
            } else {
                m.stream != 4 || !(1000..=60000).contains(&m.duration_ms)
            }
        {
            continue;
        }
        let reading = cam::shutter::camera(c, u)?;
        count += 1;
        println!("sample {count} (ms) {reading:?}");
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
    let freeframe = match std::env::args().skip(2).collect::<Vec<_>>().as_slice() {
        [] => false,
        [arg] if arg == "--freeframe" => true,
        _ => return Err("usage: usb_shutters x5|x6 [--freeframe]".into()),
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
    let result = check(&c, model, freeframe);
    let close = c.close().wait();
    result?;
    Ok(close?)
}
