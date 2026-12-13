//! Read an idle X6's active standard Video, InstaFrame or FreeFrame parameters. Retain unknown fields
//! for offline comparison, without changing modes or opening media.
use link::{
    Camera, code,
    pb::{self, Setting::*},
};
use prost::Message;
use std::{fs::OpenOptions, io::Write, time::Duration};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let path = args.next().ok_or("expected output .bin path")?;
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
        _ => return Err("usage: x6_snapshot OUTPUT.bin [--freeframe|--instaframe]".into()),
    };
    let (camera, _events) = Camera::x6_usb().wait()?;
    let state = || -> link::Result<_> {
        let o = camera
            .settings(&[Model, Firmware, Lens, PhotoMode, VideoMode])
            .wait()?;
        if o.model != "Insta360 X6"
            || o.firmware != "v1.4.165"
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
    let lens = state()?;
    let query = pb::ReadParams {
        profile: profile as i32,
        keys: (1..=115).collect(),
    };
    let bytes = camera
        .raw(
            code::READ_PARAMS,
            query.encode_to_vec(),
            Duration::from_secs(5),
        )
        .wait()?;
    let reply = pb::ReadParamsReply::decode(bytes.as_slice())?;
    let p = reply.params.ok_or("empty parameter response")?;
    if mode == pb::VideoMode::VideoSuper {
        let key = pb::Param::Resolution;
        let check = camera.params(&[key], profile).wait()?;
        if !reply.keys.contains(&(key as i32))
            || !check.keys.contains(&(key as i32))
            || check.params.is_none_or(|v| v.resolution != p.resolution)
        {
            return Err("FreeFrame resolution not confirmed".into());
        }
    }
    if state()? != lens {
        return Err("lens changed".into());
    }
    camera.close().wait()?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?
        .write_all(&bytes)?;
    println!(
        "{lens:?} {label}, resolution {}, field 35 {:?}, bitrate key {}, value {:?}, HDR {:?}",
        p.resolution,
        p.color_mode,
        reply.keys.contains(&(pb::Param::Bitrate as i32)),
        p.bitrate,
        reply
            .keys
            .contains(&(pb::Param::Hdr as i32))
            .then_some(p.hdr)
    );
    Ok(())
}
