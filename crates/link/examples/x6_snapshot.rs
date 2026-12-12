//! Read an idle X6's active standard Video parameters. Retain unknown fields
//! for offline comparison, without changing modes or opening media.
use link::{
    Camera, code,
    pb::{self, Setting::*},
};
use prost::Message;
use std::{fs::OpenOptions, io::Write, time::Duration};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("expected output .bin path")?;
    let (camera, _events) = Camera::x6_usb().wait()?;
    let state = || -> link::Result<_> {
        let o = camera
            .settings(&[Model, Firmware, Lens, PhotoMode, VideoMode])
            .wait()?;
        if o.model != "Insta360 X6"
            || o.firmware != "v1.4.165"
            || o.video_mode != pb::VideoMode::VideoNormal as i32
            || o.photo_mode != pb::PhotoMode::PhotoNone as i32
            || !matches!(o.lens(), pb::Lens::Both | pb::Lens::Front | pb::Lens::Rear)
            || camera.capture_status().wait()?.state != 0
            || camera.active_sensor().wait()?.device != o.lens
        {
            return Err(link::Error::Busy);
        }
        Ok(o.lens())
    };
    let lens = state()?;
    let query = pb::ReadParams {
        profile: pb::Profile::VideoNormal as i32,
        keys: (1..=115).collect(),
    };
    let bytes = camera
        .raw(
            code::READ_PARAMS,
            query.encode_to_vec(),
            Duration::from_secs(5),
        )
        .wait()?;
    let p = pb::ReadParamsReply::decode(bytes.as_slice())?
        .params
        .ok_or("empty parameter response")?;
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
        "{lens:?} standard Video, resolution {}, field 35 {:?}",
        p.resolution, p.color_mode
    );
    Ok(())
}
