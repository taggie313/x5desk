//! Read active video parameters on X6 or X5 (--x5). Retain unknown fields
//! for offline comparison, without changing modes or opening media.
use link::{
    Camera, code,
    pb::{self, Setting::*},
};
use prost::Message;
use std::{fs::OpenOptions, io::Write, time::Duration};

fn query_keys(x5: bool) -> Vec<i32> {
    if !x5 {
        return (1..=115).collect();
    }
    // Keep the X5 request identical to the paired Video preflight.
    // A large X6 key sweep timed out and the X5 disconnected.
    use pb::Param::*;
    [
        Resolution,
        ColorMode,
        Hdr,
        Bitrate,
        LensExposure,
        MeteringEnable,
        Log,
        VideoExposure,
    ]
    .map(|key| key as i32)
    .to_vec()
}

#[test]
fn x5_has_a_separate_read_list() {
    assert_eq!(query_keys(true), [31, 35, 63, 32, 61, 46, 72, 21]);
    assert_eq!(query_keys(false), (1..=115).collect::<Vec<_>>());
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let path = args.next().ok_or("expected output .bin path")?;
    let mut args = args.peekable();
    let x5 = args.next_if(|v| v == "--x5").is_some();
    let (mode, profile, label) = match args.next() {
        None => (
            pb::VideoMode::VideoNormal,
            pb::Profile::VideoNormal,
            "standard Video",
        ),
        Some(arg) if arg == "--freeframe" && args.next().is_none() => (
            pb::VideoMode::VideoSuper,
            pb::Profile::VideoSuper,
            "FreeFrame",
        ),
        Some(arg) if arg == "--instaframe" && args.next().is_none() => (
            pb::VideoMode::VideoGimbal,
            pb::Profile::VideoGimbal,
            "InstaFrame",
        ),
        Some(arg) if arg == "--pure" && args.next().is_none() => (
            pb::VideoMode::VideoPure,
            pb::Profile::VideoPure,
            "PureVideo",
        ),
        _ => {
            return Err(
                "usage: x6_snapshot OUTPUT.bin [--x5] [--freeframe|--instaframe|--pure]".into(),
            );
        }
    };
    if std::path::Path::new(&path).try_exists()? {
        return Err("choose an unused output path".into());
    }
    let (camera, _events) = if x5 { Camera::usb() } else { Camera::x6_usb() }.wait()?;
    let (model, firmware) = if x5 {
        ("Insta360 X5", "v1.14.21")
    } else {
        ("Insta360 X6", "v1.4.165")
    };
    let result = (|| -> Result<_, Box<dyn std::error::Error>> {
        let state = || -> link::Result<_> {
            let o = camera
                .settings(&[Model, Firmware, Lens, PhotoMode, VideoMode])
                .wait()?;
            if o.model != model
                || o.firmware != firmware
                || o.video_mode != mode as i32
                || o.photo_mode != pb::PhotoMode::PhotoNone as i32
                || !matches!(o.lens(), pb::Lens::Both | pb::Lens::Front | pb::Lens::Rear)
                || mode == pb::VideoMode::VideoSuper && o.lens() == pb::Lens::Both
                || mode == pb::VideoMode::VideoGimbal && o.lens() != pb::Lens::Front
                || camera.capture_status().wait()?.state != 0
                || camera.active_sensor().wait()?.device != o.lens
            {
                return Err(link::Error::Busy);
            }
            Ok(o.lens())
        };
        let lens = state().map_err(|e| format!("initial camera state: {e}"))?;
        let query = pb::ReadParams {
            profile: profile as i32,
            keys: query_keys(x5),
        };
        let bytes = camera
            .raw(
                code::READ_PARAMS,
                query.encode_to_vec(),
                Duration::from_secs(5),
            )
            .wait()
            .map_err(|e| format!("parameter read: {e}"))?;
        let reply = pb::ReadParamsReply::decode(bytes.as_slice())?;
        let p = reply.params.ok_or("empty parameter response")?;
        {
            let key = pb::Param::Resolution;
            let check = camera
                .params(&[key], profile)
                .wait()
                .map_err(|e| format!("resolution check: {e}"))?;
            if !reply.keys.contains(&(key as i32))
                || !check.keys.contains(&(key as i32))
                || check.params.is_none_or(|v| v.resolution != p.resolution)
            {
                return Err("video resolution not confirmed".into());
            }
        }
        if state().map_err(|e| format!("final camera state: {e}"))? != lens {
            return Err("lens changed".into());
        }
        Ok((bytes, lens, reply.keys, p))
    })();
    let close = camera.close().wait();
    let (bytes, lens, keys, p) = result?;
    close?;
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .write(true)
        .create_new(true)
        .open(path)?
        .write_all(&bytes)?;
    println!(
        "{model} {firmware} {lens:?} {label}, profile {}, resolution {}, field 35 {:?}, bitrate key {}, value {:?}, HDR {:?}, metering {:?}",
        profile as i32,
        p.resolution,
        p.color_mode,
        keys.contains(&(pb::Param::Bitrate as i32)),
        p.bitrate,
        keys.contains(&(pb::Param::Hdr as i32)).then_some(p.hdr),
        p.metering_enable
            .filter(|_| keys.contains(&(pb::Param::MeteringEnable as i32)))
    );
    Ok(())
}
