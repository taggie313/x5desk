//! X6 command subset and read-only status handle. The desktop uses Camera::x6_usb directly.
use crate::{Camera, Error, Event, Result, pb};
use std::{
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

/// X6 FreeFrame wire IDs verified with saved single-lens recordings.
/// The caller must also check the connected camera's configuration.
pub fn freeframe_rate(id: i32) -> bool {
    freeframe_cut(id)
        || matches!(
            id,
            413 | 414 | 417 | 418 | 421 | 422 | 425 | 426 | 429 | 430
        )
}

/// Sensor readback alone does not confirm a visible change in the saved clip.
pub fn freeframe_cut(id: i32) -> bool {
    matches!(
        id,
        23 | 24 | 48 | 92 | 122..=125 | 166 | 167 | 203 | 204 | 393 | 394 | 397..=402
    )
}

/// X6 standard Video returns the estimates for both storage devices in one
/// photography response. Decode that same packet twice to keep Params copyable.
pub fn video_params(
    c: &Camera,
    keys: &[pb::Param],
) -> Result<(pb::ReadParamsReply, Vec<pb::video_times_reply::Estimate>)> {
    profile_video_params(c, keys, pb::Profile::VideoNormal)
}

/// Read the volume estimates from the same response as the active video settings.
pub fn profile_video_params(
    c: &Camera,
    keys: &[pb::Param],
    profile: pb::Profile,
) -> Result<(pb::ReadParamsReply, Vec<pb::video_times_reply::Estimate>)> {
    use prost::Message;
    if !c.is_x6() || !matches!(profile, pb::Profile::VideoNormal | pb::Profile::VideoSuper) {
        return Err(Error::Desync);
    }
    let b = capacity_read(c, keys, profile)?;
    let r = pb::ReadParamsReply::decode(&b[..])?;
    // A missing extension should not make the rest of the controls unavailable.
    let times = pb::VideoTimesReply::decode(&b[..])
        .ok()
        .and_then(|x| x.times)
        .map(|x| x.entries)
        .unwrap_or_default();
    if !r.keys.contains(&(pb::Param::VolumeTimes as i32)) {
        return Ok((r, Vec::new()));
    }
    Ok((r, times))
}

/// Only call for an active Single or Interval Photo profile.
pub fn photo_params(
    c: &Camera,
    keys: &[pb::Param],
    profile: pb::Profile,
) -> Result<(pb::ReadParamsReply, Vec<pb::photo_counts_reply::Estimate>)> {
    use prost::Message;
    if !c.is_x6()
        || !matches!(
            profile,
            pb::Profile::PhotoSingle | pb::Profile::PhotoInterval
        )
    {
        return Err(Error::Desync);
    }
    let b = capacity_read(c, keys, profile)?;
    let r = pb::ReadParamsReply::decode(&b[..])?;
    let counts = pb::PhotoCountsReply::decode(&b[..])
        .ok()
        .and_then(|x| x.counts)
        .filter(|_| r.keys.contains(&(pb::Param::VolumeTimes as i32)))
        .map(|x| x.entries)
        .unwrap_or_default();
    Ok((r, counts))
}

fn capacity_read(c: &Camera, keys: &[pb::Param], profile: pb::Profile) -> Result<Vec<u8>> {
    use prost::Message;
    let mut keys: Vec<_> = keys.iter().map(|k| *k as i32).collect();
    if !keys.contains(&(pb::Param::VolumeTimes as i32)) {
        keys.push(pb::Param::VolumeTimes as i32);
    }
    let q = pb::ReadParams {
        keys,
        profile: profile as i32,
    };
    c.raw(crate::code::READ_PARAMS, q.encode_to_vec(), crate::T)
        .wait()
}

pub struct Session {
    camera: Camera,
    events: Receiver<Event>,
    pub model: String,
    pub firmware: String,
}

impl Session {
    /// A validated settings response with the request ID proves the camera is
    /// listening. Old heartbeats can be queued when the USB interface reopens.
    pub fn open() -> Result<Self> {
        Self::identify(Camera::x6_usb())
    }

    fn identify(opening: crate::Opening) -> Result<Self> {
        let (camera, events) = opening.wait()?;
        let s = camera
            .settings(&[pb::Setting::Model, pb::Setting::Firmware])
            .wait()?;
        if s.model != "Insta360 X6" || s.firmware.trim().is_empty() {
            return Err(Error::Unexpected(format!(
                "not an X6 that answers: model {:?}, firmware {:?}",
                s.model, s.firmware
            )));
        }
        Ok(Self {
            camera,
            events,
            model: s.model,
            firmware: s.firmware,
        })
    }

    /// Battery, storage and capture status. A session that ended says why, whether it ended between reads or during
    /// this one: a read it fails only gets `Closed`.
    pub fn status(&self) -> Result<(pb::Settings, pb::CaptureStatus)> {
        // the notifications since the last read are not needed
        let closed = |e| match e {
            Event::Closed(e) => Some(e),
            _ => None,
        };
        if let Some(e) = self.events.try_iter().find_map(closed) {
            return Err(e);
        }
        self.read().map_err(|e| match e {
            Error::Closed => self.cause(),
            e => e,
        })
    }

    fn read(&self) -> Result<(pb::Settings, pb::CaptureStatus)> {
        let s = self
            .camera
            .settings(&[pb::Setting::Battery, pb::Setting::Storage])
            .wait()?;
        // The legacy helper defaults an absent status to idle. Require presence here.
        let capture = self
            .camera
            .send(crate::code::CAPTURE_STATUS, vec![], crate::T, |b| {
                crate::dec::<pb::CaptureStatusReply>(b)?
                    .status
                    .ok_or_else(|| Error::Unexpected("no capture status".into()))
            })
            .wait()?;
        Ok((s, capture))
    }

    /// Why the session ended: its closing event, which the I/O thread sends right after failing the pending requests
    /// (then it drops the channel), else `Closed`.
    fn cause(&self) -> Error {
        let end = Instant::now() + Duration::from_secs(1);
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            match self.events.recv_timeout(left) {
                Ok(Event::Closed(e)) => return e,
                Ok(_) => {}
                Err(_) => break,
            }
        }
        Error::Closed
    }

    pub fn close(self) -> Result<()> {
        self.camera.close().wait()
    }
}

/// Compensation in tenths of an EV. The menu uses rounded thirds.
pub fn freeframe_ev(ev: i32) -> bool {
    matches!(
        ev.unsigned_abs(),
        0 | 3 | 7 | 10 | 13 | 17 | 20 | 23 | 27 | 30 | 33 | 37 | 40
    )
}

pub fn freeframe_wb(k: u32) -> bool {
    k == 0 || (2000..=10000).contains(&k) && k % 200 == 0
}

pub fn freeframe_iso_limit(iso: u32) -> bool {
    matches!(iso, 0 | 400 | 800 | 1600 | 3200)
}

/// FreeFrame axes reported by the camera. The active profile further
/// restricts the shutter by frame rate. Zero denotes an automatic axis.
pub fn freeframe_iso(iso: u32) -> bool {
    [
        100, 125, 160, 200, 250, 320, 400, 500, 640, 800, 1000, 1250, 1600, 2000, 2500, 3200, 6400,
    ]
    .contains(&iso)
}

/// Match the exact menu fraction or its X6 nanosecond readback. Do not
/// round an arbitrary incoming value to its nearest menu entry.
pub fn freeframe_denominator(seconds: f64) -> Option<u32> {
    [
        8000, 6400, 5000, 4000, 3200, 2500, 2000, 1600, 1250, 1000, 800, 640, 500, 400, 320, 240,
        200, 160, 120, 100, 80, 60, 50, 40, 30, 25,
    ]
    .into_iter()
    .find(|&d| {
        let t = 1. / f64::from(d);
        seconds == t || seconds == (t * 1e9).round() / 1e9
    })
}

pub fn freeframe_exposure(e: pb::params::Exposure) -> bool {
    let iso = freeframe_iso(e.iso);
    let shutter = freeframe_denominator(e.shutter).is_some();
    match e.program {
        0 => e.iso == 0 && e.shutter == 0.,
        1 => iso && e.shutter == 0.,
        2 => e.iso == 0 && shutter,
        3 => iso && shutter,
        _ => false,
    }
}

#[test]
fn real_x6() {
    if std::env::var_os("X6_USB").is_none() {
        return;
    }
    let session = Session::open().unwrap();
    eprintln!("{} {}", session.model, session.firmware);
    for _ in 0..2 {
        let (s, capture) = session.status().unwrap();
        eprintln!(
            "battery {:?}, storage {:?}, capture {:?}",
            s.battery, s.storage, capture
        );
        assert!(s.battery.is_some());
        std::thread::sleep(std::time::Duration::from_millis(1200));
    }
    session.close().unwrap();
}

/// A real USB session through four host counter rollovers. No captures or writes.
#[test]
fn real_x6_rollover() {
    if std::env::var_os("X6_ROLLOVER").is_none() {
        return;
    }
    let session = Session::open().unwrap();
    let result = (0..1060).try_for_each(|_| {
        let status = session.camera.capture_status().wait()?;
        if status.state == 0 {
            Ok(())
        } else {
            Err(Error::Busy)
        }
    });
    session.close().unwrap();
    result.unwrap();
}

/// Keep unverified commands, notably clock sync and storage changes, off X6 USB.
pub(crate) fn supported(method: u16, body: &[u8]) -> bool {
    use crate::code::*;
    match method {
        READ_EXTRA | READ_FAVORITES | READ_PARAMS | LIST_FILES | LIST_ENTRIES | READ_SETTINGS
        | CAPTURE_STATUS | START_PREVIEW | STOP_PREVIEW => true,
        WRITE_LAPSE => {
            use prost::Message;
            pb::WriteLapse::decode(body).is_ok_and(|q| {
                q.encode_to_vec() == body
                    && q.options.is_some_and(|o| {
                        o.output == 0
                            && o.speed == 0
                            && match q.mode {
                                1 => {
                                    o.duration == 0
                                        && matches!(o.interval_ms, 500 | 1000 | 2000 | 5000)
                                }
                                2 => {
                                    o.duration == 0 && matches!(o.interval_ms, 3000 | 5000 | 10000)
                                }
                                _ => false,
                            }
                    })
            })
        }
        READ_LAPSE => matches!(body, [8, 1 | 2]),
        GET_ACTIVE_SENSOR => body.is_empty(),
        SET_ACTIVE_SENSOR => matches!(body, [8, 1..=3]),
        LOCATE_FILE => body == [8, 3],
        MARK => {
            use prost::Message;
            pb::Mark::decode(body).is_ok_and(|m| {
                m.kind == 0
                    && m.tag == "com.insta360.keyTime.highlight"
                    && m.encode_to_vec() == body
            })
        }
        TAKE_PHOTO => matches!(body, [32, 3 | 4]),
        WRITE_PARAMS => {
            use prost::Message;
            let Ok(q) = pb::WriteParams::decode(body) else {
                return false;
            };
            let Some(params) = q.params else { return false };
            let w = params.white_balance;
            use pb::Profile::{
                PhotoInterval, PhotoSingle, PhotoStarlapse, VideoBullettime, VideoNormal, VideoPure,
            };
            let Ok(profile) = pb::Profile::try_from(q.profile) else {
                return false;
            };
            let photo = matches!(profile, PhotoSingle | PhotoInterval | PhotoStarlapse);
            let video = matches!(
                profile,
                VideoNormal | VideoPure | VideoBullettime | pb::Profile::VideoSlowMotion
            );
            if q.encode_to_vec() != body {
                return false;
            }
            use pb::Param as P;
            let key = |p: P| q.keys == [p as i32];
            let single = profile == PhotoSingle;
            let normal = profile == VideoNormal;
            let pro = photo || normal;
            if profile == pb::Profile::VideoSuper && key(P::Ev) {
                return freeframe_ev(params.ev)
                    && params
                        == pb::Params {
                            ev: params.ev,
                            ..Default::default()
                        };
            }
            if pro && key(P::Ev) {
                return (-40..=40).contains(&params.ev)
                    && params
                        == pb::Params {
                            ev: params.ev,
                            ..Default::default()
                        };
            }
            if (pro || profile == pb::Profile::VideoSuper) && key(P::IsoMax) {
                return freeframe_iso_limit(params.iso_max)
                    && params
                        == pb::Params {
                            iso_max: params.iso_max,
                            ..Default::default()
                        };
            }
            if key(P::Resolution)
                && matches!(
                    profile,
                    VideoPure
                        | pb::Profile::VideoSuper
                        | pb::Profile::VideoLooprecording
                        | pb::Profile::VideoSlowMotion
                )
            {
                let valid = match profile {
                    pb::Profile::VideoSuper => freeframe_rate(params.resolution),
                    VideoPure => matches!(params.resolution, 23 | 24 | 48 | 49 | 92),
                    pb::Profile::VideoLooprecording => {
                        matches!(params.resolution, 23 | 24 | 48 | 92)
                    }
                    pb::Profile::VideoSlowMotion => matches!(params.resolution, 250 | 348 | 410),
                    _ => false,
                };
                return valid
                    && params
                        == pb::Params {
                            resolution: params.resolution,
                            ..Default::default()
                        };
            }
            if profile == pb::Profile::VideoLooprecording && key(P::Duration) {
                return matches!(
                    params.duration,
                    0 | 60 | 180 | 300 | 600 | 900 | 1200 | 1500 | 1800
                ) && params
                    == pb::Params {
                        duration: params.duration,
                        ..Default::default()
                    };
            }
            if profile == pb::Profile::VideoSuper && key(P::Fov) {
                return matches!(params.fov, 1 | 2 | 4 | 10 | 13 | 14)
                    && params
                        == pb::Params {
                            fov: params.fov,
                            ..Default::default()
                        };
            }
            if normal && key(P::Sharpness) {
                return params.sharpness <= 2
                    && params
                        == pb::Params {
                            sharpness: params.sharpness,
                            ..Default::default()
                        };
            }
            if (normal || profile == pb::Profile::VideoSuper) && key(P::ExposureControl) {
                return matches!(params.exposure_control, Some(1 | 2))
                    && params
                        == pb::Params {
                            exposure_control: params.exposure_control,
                            ..Default::default()
                        };
            }
            if normal && key(P::DarkEis) {
                return params.dark_eis.is_some()
                    && params
                        == pb::Params {
                            dark_eis: params.dark_eis,
                            ..Default::default()
                        };
            }
            if normal && key(P::ColorMode) {
                return matches!(params.color_mode, Some(1 | 2 | 5))
                    && params
                        == pb::Params {
                            color_mode: params.color_mode,
                            ..Default::default()
                        };
            }
            if key(P::ViewAngle) {
                let allowed = match profile {
                    VideoNormal => matches!(params.view_angle, Some(88 | 110 | 154)),
                    pb::Profile::VideoGimbal => matches!(params.view_angle, Some(80 | 110 | 160)),
                    _ => false,
                };
                return allowed
                    && params
                        == pb::Params {
                            view_angle: params.view_angle,
                            ..Default::default()
                        };
            }
            if normal && key(P::Horizon) {
                return matches!(params.horizon, 0 | 1)
                    && params
                        == pb::Params {
                            horizon: params.horizon,
                            ..Default::default()
                        };
            }
            if normal && key(P::Zoom) {
                return matches!(params.zoom, 1.0 | 1.2)
                    && params
                        == pb::Params {
                            zoom: params.zoom,
                            ..Default::default()
                        };
            }
            if normal && key(P::Hdr) {
                return params
                    == pb::Params {
                        hdr: params.hdr,
                        ..Default::default()
                    };
            }
            if normal && key(P::Resolution) {
                return matches!(
                    params.resolution,
                    0 | 11 | 12 | 23 | 24 | 48 | 49 | 92 | 97 | 98 | 122..=126 | 165..=167 | 203..=205 | 208 | 214 | 220 | 402
                ) && params
                    == pb::Params {
                        resolution: params.resolution,
                        ..Default::default()
                    };
            }
            if (single || profile == PhotoInterval) && key(P::PhotoResolution) {
                return matches!(params.photo_resolution, 25 | 27)
                    && params
                        == pb::Params {
                            photo_resolution: params.photo_resolution,
                            ..Default::default()
                        };
            }
            if single && key(P::PhotoHdr) {
                return matches!(params.photo_hdr, 0..=2)
                    && params
                        == pb::Params {
                            photo_hdr: params.photo_hdr,
                            ..Default::default()
                        };
            }
            if single && key(P::Brackets) {
                return matches!(params.brackets, 3 | 5 | 7)
                    && params
                        == pb::Params {
                            brackets: params.brackets,
                            ..Default::default()
                        };
            }
            if single && key(P::Format) {
                return matches!(params.format, 3 | 4)
                    && params
                        == pb::Params {
                            format: params.format,
                            ..Default::default()
                        };
            }
            if ((normal || profile == pb::Profile::VideoSuper) && key(P::VideoExposure))
                || (photo && q.keys == [P::VideoExposure as i32, P::PhotoExposure as i32])
            {
                let Some(e) = params.video_exposure else {
                    return false;
                };
                if profile == pb::Profile::VideoSuper && !freeframe_exposure(e) {
                    return false;
                }
                return (0..=5).contains(&e.program)
                    && e.iso <= 102400
                    && (0.0..=120.0).contains(&e.shutter)
                    && params
                        == pb::Params {
                            video_exposure: Some(e),
                            photo_exposure: photo.then_some(e),
                            ..Default::default()
                        };
            }
            match q.keys.as_slice() {
                [k] if *k == pb::Param::WhiteBalance as i32 => {
                    (photo || video || profile == pb::Profile::VideoSuper)
                        && freeframe_wb(w)
                        && params
                            == pb::Params {
                                white_balance: w,
                                ..Default::default()
                            }
                }
                [k] if *k == pb::Param::Timer as i32 => {
                    photo
                        && matches!(params.timer, 0 | 3 | 5 | 10 | 15)
                        && params
                            == pb::Params {
                                timer: params.timer,
                                ..Default::default()
                            }
                }
                _ => false,
            }
        }
        START_RECORDING => matches!(body, [8, 1 | 2 | 4 | 5 | 6 | 11 | 12 | 13]),
        STOP_RECORDING => matches!(body, [16, 1 | 2 | 4 | 5 | 6 | 11 | 12 | 13]),
        START_LAPSE | STOP_LAPSE => matches!(body, [8, 1 | 2 | 5]),
        // Single photo / normal video are zero. Nonzero values use the
        // varint tags for Settings fields 40 (photo) and 41 (video).
        WRITE_SETTINGS => matches!(
            body,
            [8, 40 | 41, 18, 0]
                | [8, 40, 18, 3, 192, 2, 2 | 7]
                | [8, 41, 18, 3, 200, 2, 1 | 2 | 4 | 5 | 6 | 9 | 11 | 14 | 15]
        ),
        _ => false,
    }
}

#[test]
fn control_subset() {
    use crate::code::*;
    use prost::Message;
    assert!(supported(TAKE_PHOTO, &[32, 3]));
    assert!(!supported(TAKE_PHOTO, &[8, 3, 32, 3]));
    let mut q = pb::WriteParams {
        keys: vec![pb::Param::WhiteBalance as i32],
        profile: pb::Profile::PhotoSingle as i32,
        params: Some(pb::Params {
            white_balance: 5000,
            ..Default::default()
        }),
    };
    assert!(supported(WRITE_PARAMS, &q.encode_to_vec()));
    q.params.as_mut().unwrap().timer = 5;
    assert!(!supported(WRITE_PARAMS, &q.encode_to_vec()));
    assert!(supported(WRITE_SETTINGS, &[8, 40, 18, 3, 192, 2, 2]));
    assert!(supported(WRITE_SETTINGS, &[8, 41, 18, 3, 200, 2, 4]));
    assert!(supported(WRITE_SETTINGS, &[8, 41, 18, 3, 200, 2, 15]));
    assert!(supported(WRITE_SETTINGS, &[8, 41, 18, 0]));
    assert!(supported(WRITE_SETTINGS, &[8, 40, 18, 0]));
    assert!(!supported(WRITE_SETTINGS, &[8, 41, 18, 0, 24, 1]));
    assert!(!supported(WRITE_SETTINGS, &[8, 12, 18, 0]));
    assert!(supported(GET_ACTIVE_SENSOR, &[]));
    assert!(!supported(GET_ACTIVE_SENSOR, &[8, 1]));
    for bytes in [&[][..], &[8, 0], &[8, 4], &[8, 1, 16, 1], &[16, 2]] {
        assert!(!supported(SET_ACTIVE_SENSOR, bytes));
    }
    // These were acknowledged on v1.4.165 but did not change the active lens or mode.
    for lens in 1..=3 {
        let q = pb::ActiveSensor {
            device: lens as i32,
        };
        assert!(supported(SET_ACTIVE_SENSOR, &q.encode_to_vec()));
        assert!(!supported(WRITE_SETTINGS, &[8, 82, 18, 3, 144, 5, lens]));
    }
    assert!(crate::Mode::Video(pb::VideoMode::VideoSuper).supported_on_x6());
    assert!(supported(START_RECORDING, &[8, 1]));
    assert!(supported(STOP_RECORDING, &[16, 1]));
    assert!(!supported(START_RECORDING, &[8, 14]));
    for mode in [1, 2, 4, 5, 6, 11, 12, 13] {
        assert!(supported(START_RECORDING, &[8, mode]));
        assert!(supported(STOP_RECORDING, &[16, mode]));
        assert!(!supported(STOP_RECORDING, &[8, mode]));
    }
    for method in [START_LAPSE, STOP_LAPSE] {
        for mode in [1, 2, 5] {
            assert!(supported(method, &[8, mode]));
        }
        assert!(!supported(method, &[8, 3]));
        assert!(!supported(method, &[8, 2, 16, 0]));
    }
    q.keys = vec![pb::Param::Timer as i32];
    q.params = Some(pb::Params {
        timer: 3,
        ..Default::default()
    });
    assert!(supported(WRITE_PARAMS, &q.encode_to_vec()));
    q.profile = pb::Profile::VideoNormal as i32;
    assert!(!supported(WRITE_PARAMS, &q.encode_to_vec()));
    q.profile = pb::Profile::PhotoInterval as i32;
    q.params.as_mut().unwrap().timer = 123;
    assert!(!supported(WRITE_PARAMS, &q.encode_to_vec()));
    for method in [
        DELETE_FILES,
        ERASE,
        FORMAT_VOLUME,
        WRITE_PARAMS,
        TAKE_PHOTO,
        START_LAPSE,
    ] {
        assert!(!supported(method, &[]));
    }
}

#[test]
fn real_x6_conf() {
    if std::env::var("X6_CONF").as_deref() != Ok("1") {
        return;
    }
    let session = Session::open().unwrap();
    let c = &session.camera;

    let (_, b) = c.conf().wait().unwrap();
    assert!(b.starts_with(b"{"));
    let a = c
        .files(pb::Media::VideoPhoto, pb::Volume::Camera)
        .wait()
        .unwrap();
    if let Some(u) = a.iter().find(|u| u.ends_with(".insv")) {
        let b = c.thumbnail(u).wait().unwrap();
        let (w, h, _) = crate::nv12(&b).unwrap();
        eprintln!("thumb {w}x{h}");
    }
    session.close().unwrap();
}

#[test]
fn real_x6_photo() {
    if std::env::var("X6_PHOTO").as_deref() != Ok("1") {
        return;
    }
    let session = Session::open().unwrap();
    let c = &session.camera;
    use pb::Setting::*;
    let o = c
        .settings(&[PhotoMode, VideoMode, Lens, Battery, Storage])
        .wait()
        .unwrap();
    assert_eq!(o.photo_mode, 0);
    assert_eq!(o.video_mode, pb::VideoMode::VideoNone as i32);
    assert_eq!(o.lens, pb::Lens::Both as i32);
    assert!(o.storage.unwrap().free > 1_000_000_000 && o.battery.unwrap().level > 10);
    let profile = pb::Profile::PhotoSingle;
    let read = || {
        c.params(
            &[pb::Param::Format, pb::Param::WhiteBalance, pb::Param::Timer],
            profile,
        )
        .wait()
        .map(|v| v.params.unwrap())
    };
    let p = read().unwrap();
    assert_eq!(p.format, 3);
    eprintln!("stored timer {}", p.timer);
    assert_eq!(p.white_balance, 0);
    assert_eq!(c.capture_status().wait().unwrap().state, 0);
    let set = |white_balance| {
        c.set_params(
            &[pb::Param::WhiteBalance],
            pb::Params {
                white_balance,
                ..Default::default()
            },
            profile,
        )
        .wait()
    };
    let changed = set(5000).and_then(|_| read());
    set(p.white_balance).unwrap();
    assert_eq!(read().unwrap().white_balance, p.white_balance);
    eprintln!(
        "restored white balance, observed {:?}",
        changed.as_ref().map(|p| p.white_balance)
    );
    assert_eq!(changed.unwrap().white_balance, 5000);
    assert_eq!(c.capture_status().wait().unwrap().state, 0);
    let list = || {
        c.files(pb::Media::VideoPhoto, pb::Volume::Camera)
            .wait()
            .unwrap()
    };
    let before = list();
    let r = c
        .take_photo(pb::TakePhoto {
            kind: 0,
            format: p.format,
        })
        .wait()
        .unwrap();
    eprintln!("ack {:?}", r.photo.map(|p| p.uri));
    let start = std::time::Instant::now();
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        if c.capture_status().wait().unwrap().state == 0
            && let Some(u) = list().iter().find(|u| !before.contains(u))
        {
            eprintln!("saved {u} in {:?}", start.elapsed());
            break;
        }
        assert!(start.elapsed().as_secs() < 90, "no new photo listed");
    }
    session.close().unwrap();
}

#[test]
fn pro_write_boundaries() {
    use pb::{Param as P, Params as V, Profile as F};
    use prost::Message;
    let ok = |profile: F, keys: &[P], params: V| {
        let q = pb::WriteParams {
            profile: profile as i32,
            keys: keys.iter().map(|k| *k as i32).collect(),
            params: Some(params),
        };
        supported(crate::code::WRITE_PARAMS, &q.encode_to_vec())
    };
    for (key, value, bad) in [
        (
            P::Ev,
            V {
                ev: -40,
                ..Default::default()
            },
            V {
                ev: 11,
                ..Default::default()
            },
        ),
        (
            P::WhiteBalance,
            V {
                white_balance: 10000,
                ..Default::default()
            },
            V {
                white_balance: 4900,
                ..Default::default()
            },
        ),
        (
            P::IsoMax,
            V {
                iso_max: 800,
                ..Default::default()
            },
            V {
                iso_max: 6400,
                ..Default::default()
            },
        ),
    ] {
        assert!(ok(F::VideoSuper, &[key], value));
        assert!(ok(F::VideoSuper, &[key], V::default()));
        assert!(!ok(F::VideoSuper, &[key], bad));
        assert!(!ok(F::VideoSuper, &[key], V { hdr: true, ..value }));
        assert!(!ok(F::VideoSuper, &[key, P::Hdr], value));
    }
    for duration in [0, 60, 180, 300, 600, 900, 1200, 1500, 1800] {
        let v = V {
            duration,
            ..Default::default()
        };
        assert!(ok(F::VideoLooprecording, &[P::Duration], v));
        assert!(!ok(F::VideoNormal, &[P::Duration], v));
        assert!(!ok(F::VideoTimelapse, &[P::Duration], v));
        assert!(!ok(
            F::VideoLooprecording,
            &[P::Duration],
            V {
                resolution: 24,
                ..v
            }
        ));
    }
    assert!(!ok(
        F::VideoLooprecording,
        &[P::Duration],
        V {
            duration: 120,
            ..Default::default()
        }
    ));
    let video = V {
        resolution: 402,
        ..Default::default()
    };
    assert!(ok(F::VideoNormal, &[P::Resolution], video));
    for resolution in [
        0, 11, 12, 97, 98, 122, 123, 124, 125, 126, 203, 204, 205, 208, 214, 220,
    ] {
        let v = V {
            resolution,
            ..Default::default()
        };
        assert!(ok(F::VideoNormal, &[P::Resolution], v));
        assert!(!ok(F::VideoSlowMotion, &[P::Resolution], v));
        assert!(!ok(F::VideoNormal, &[P::Resolution], V { hdr: true, ..v }));
    }
    for resolution in [23, 24, 48, 49, 92] {
        let value = V {
            resolution,
            ..video
        };
        assert!(ok(F::VideoNormal, &[P::Resolution], value));
        assert!(ok(F::VideoPure, &[P::Resolution], value));
        assert_eq!(
            ok(F::VideoLooprecording, &[P::Resolution], value),
            resolution != 49
        );
        assert!(!ok(F::VideoSlowMotion, &[P::Resolution], value));
        assert!(!ok(
            F::VideoNormal,
            &[P::Resolution],
            V { hdr: true, ..value }
        ));
    }
    for fov in [1, 2, 4, 10, 13, 14] {
        let v = V {
            fov,
            ..Default::default()
        };
        assert!(ok(F::VideoSuper, &[P::Fov], v));
        assert!(!ok(
            F::VideoSuper,
            &[P::Fov],
            V {
                resolution: 24,
                ..v
            }
        ));
    }
    assert!(!ok(
        F::VideoSuper,
        &[P::Fov],
        V {
            fov: 3,
            ..Default::default()
        }
    ));
    for resolution in [
        23, 24, 48, 92, 122, 123, 124, 125, 166, 167, 203, 204, 393, 394, 397, 398, 399, 400, 401,
        402, 413, 414, 417, 418, 421, 422, 425, 426, 429, 430,
    ] {
        let v = V {
            resolution,
            ..Default::default()
        };
        assert!(ok(F::VideoSuper, &[P::Resolution], v));
        assert!(!ok(F::VideoSuper, &[P::Resolution], V { hdr: true, ..v }));
    }
    for resolution in [0, 49, 126, 165, 205, 395, 396, 403, 416, 419, 999] {
        assert!(!ok(
            F::VideoSuper,
            &[P::Resolution],
            V {
                resolution,
                ..Default::default()
            }
        ));
    }
    for resolution in [250, 348, 410] {
        let v = V {
            resolution,
            ..Default::default()
        };
        assert!(ok(F::VideoSlowMotion, &[P::Resolution], v));
        assert!(!ok(F::VideoNormal, &[P::Resolution], v));
    }
    for view_angle in [
        None,
        Some(0),
        Some(80),
        Some(88),
        Some(110),
        Some(154),
        Some(155),
        Some(160),
    ] {
        let v = V {
            view_angle,
            ..Default::default()
        };
        assert_eq!(
            ok(F::VideoNormal, &[P::ViewAngle], v),
            matches!(view_angle, Some(88 | 110 | 154))
        );
        assert_eq!(
            ok(F::VideoGimbal, &[P::ViewAngle], v),
            matches!(view_angle, Some(80 | 110 | 160))
        );
        assert!(!ok(F::VideoGimbal, &[P::ViewAngle], V { zoom: 1.0, ..v }));
        assert!(!ok(F::VideoGimbal, &[P::ViewAngle, P::Zoom], v));
        assert!(!ok(F::VideoPure, &[P::ViewAngle], v));
        assert!(!ok(F::VideoNormal, &[P::ViewAngle], V { zoom: 1.0, ..v }));
    }
    for horizon in [-1, 0, 1, 2] {
        let v = V {
            horizon,
            ..Default::default()
        };
        assert_eq!(
            ok(F::VideoNormal, &[P::Horizon], v),
            matches!(horizon, 0 | 1)
        );
        assert!(!ok(F::PhotoSingle, &[P::Horizon], v));
    }
    for exposure_control in [None, Some(0), Some(1), Some(2), Some(3)] {
        let v = V {
            exposure_control,
            ..Default::default()
        };
        assert_eq!(
            ok(F::VideoNormal, &[P::ExposureControl], v),
            matches!(exposure_control, Some(1 | 2))
        );
        assert_eq!(
            ok(F::VideoSuper, &[P::ExposureControl], v),
            matches!(exposure_control, Some(1 | 2))
        );
        assert!(!ok(F::VideoPure, &[P::ExposureControl], v));
        assert!(!ok(
            F::VideoNormal,
            &[P::ExposureControl],
            V {
                dark_eis: Some(false),
                ..v
            }
        ));
    }
    for dark_eis in [None, Some(false), Some(true)] {
        let v = V {
            dark_eis,
            ..Default::default()
        };
        assert_eq!(ok(F::VideoNormal, &[P::DarkEis], v), dark_eis.is_some());
        assert!(!ok(F::PhotoSingle, &[P::DarkEis], v));
    }
    for color_mode in [None, Some(0), Some(3), Some(4), Some(6)] {
        assert!(!ok(
            F::VideoNormal,
            &[P::ColorMode],
            V {
                color_mode,
                ..V::default()
            }
        ));
    }
    for (key, p) in [
        (
            P::ColorMode,
            V {
                color_mode: Some(1),
                ..V::default()
            },
        ),
        (
            P::ColorMode,
            V {
                color_mode: Some(2),
                ..V::default()
            },
        ),
        (
            P::ColorMode,
            V {
                color_mode: Some(5),
                ..V::default()
            },
        ),
        (
            P::Zoom,
            V {
                zoom: 1.2,
                ..V::default()
            },
        ),
        (
            P::Sharpness,
            V {
                sharpness: 2,
                ..V::default()
            },
        ),
        (
            P::Hdr,
            V {
                hdr: true,
                ..V::default()
            },
        ),
    ] {
        assert!(ok(F::VideoNormal, &[key], p));
        assert!(!ok(F::VideoPure, &[key], p));
        assert!(!ok(
            F::VideoNormal,
            &[key],
            V {
                resolution: 402,
                ..p
            }
        ));
    }
    assert!(!ok(
        F::VideoNormal,
        &[P::Zoom],
        V {
            zoom: f64::NAN,
            ..V::default()
        }
    ));
    assert!(!ok(
        F::VideoNormal,
        &[P::Sharpness],
        V {
            sharpness: 3,
            ..V::default()
        }
    ));
    assert!(!ok(F::VideoGimbal, &[P::Resolution], video));
    assert!(!ok(
        F::VideoNormal,
        &[P::Resolution],
        V {
            resolution: 318,
            ..video
        }
    ));
    assert!(!ok(
        F::VideoNormal,
        &[P::Resolution],
        V { log: true, ..video }
    ));
    let e = pb::params::Exposure {
        program: 3,
        iso: 400,
        shutter: 0.01,
    };
    for (program, iso, shutter, valid) in [
        (0, 0, 0., true),
        (1, 400, 0., true),
        (2, 0, 0.02, true),
        (3, 800, 0.005, true),
        (0, 400, 0.01, false),
        (1, 400, 0.01, false),
        (2, 200, 0.02, false),
        (3, 0, 0.01, false),
        (3, 800, 0.1, false),
        (4, 0, 0., false),
    ] {
        let v = V {
            video_exposure: Some(pb::params::Exposure {
                program,
                iso,
                shutter,
            }),
            ..Default::default()
        };
        assert_eq!(ok(F::VideoSuper, &[P::VideoExposure], v), valid);
        assert!(!ok(F::VideoSuper, &[P::VideoExposure], V { fov: 14, ..v }));
    }
    let photo = V {
        video_exposure: Some(e),
        photo_exposure: Some(e),
        ..Default::default()
    };
    let keys = [P::VideoExposure, P::PhotoExposure];
    assert!(ok(F::PhotoSingle, &keys, photo));
    assert!(!ok(
        F::PhotoSingle,
        &keys,
        V {
            photo_exposure: None,
            ..photo
        }
    ));
    assert!(!ok(F::PhotoSingle, &[P::VideoExposure], photo));
    assert!(!ok(F::VideoNormal, &keys, photo));
    assert!(!ok(
        F::VideoNormal,
        &[P::VideoExposure],
        V {
            video_exposure: Some(pb::params::Exposure {
                shutter: f64::INFINITY,
                ..e
            }),
            ..Default::default()
        }
    ));
    assert!(supported(crate::code::TAKE_PHOTO, &[32, 4]));
    assert!(!supported(crate::code::TAKE_PHOTO, &[32, 5]));
}

#[test]
fn lapse_spacing_limits() {
    use crate::code::{READ_LAPSE, WRITE_LAPSE};
    use prost::Message;
    for mode in [1, 2] {
        assert!(supported(READ_LAPSE, &[8, mode]));
        for interval_ms in [0, 500, 1000, 2000, 3000, 5000, 10000, 12000] {
            let mut q = pb::WriteLapse {
                mode: i32::from(mode),
                options: Some(pb::LapseOptions {
                    interval_ms,
                    ..Default::default()
                }),
            };
            let allowed = if mode == 1 {
                matches!(interval_ms, 500 | 1000 | 2000 | 5000)
            } else {
                matches!(interval_ms, 3000 | 5000 | 10000)
            };
            assert_eq!(supported(WRITE_LAPSE, &q.encode_to_vec()), allowed);
            q.options.as_mut().unwrap().duration = 300;
            assert!(!supported(WRITE_LAPSE, &q.encode_to_vec()));
        }
    }
    assert!(!supported(READ_LAPSE, &[8, 5]));
    assert!(!supported(WRITE_LAPSE, &[]));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Link, Msg, code, framing::Framing, start, ucd2, wire};
    use prost::Message;
    use std::sync::mpsc::Sender;

    #[derive(Clone, Copy)]
    enum Scenario {
        Normal,
        WrongModel,
        Unplug,
        BadCrc,
        MissingStatus,
        /// A corrupt packet after the first whole status read.
        BadCrcLater,
    }

    struct Device {
        tx: Sender<Msg>,
        scenario: Scenario,
        sent: usize,
    }

    impl Link for Device {
        fn framing(&self) -> Framing {
            Framing::Ucd2(0)
        }
        fn send(&mut self, b: &[u8]) -> std::io::Result<()> {
            // Count independently of the sender, including interleaved heartbeats.
            assert_eq!(usize::from(b[7]), self.sent % 255 + 1);
            self.sent += 1;
            let mut then = None;
            let response = match ucd2::decode(b).unwrap() {
                ucd2::Packet::Heartbeat(_) => {
                    // A stale fragment followed by a split heartbeat.
                    if self.sent == 1 {
                        self.tx.send(Msg::Rx(vec![0xaa, 0xbb])).unwrap();
                    }
                    ucd2::encode(5, 0, &[])
                }
                ucd2::Packet::Message {
                    code: method,
                    id,
                    body,
                    end: true,
                    notification: false,
                    ..
                } => {
                    let mut p = wire::message_header(200, id, true).to_vec();
                    match method {
                        code::READ_SETTINGS => {
                            let keys = pb::ReadSettings::decode(body).unwrap().keys;
                            let mut settings = pb::Settings::default();
                            if keys == [pb::Setting::Model as i32, pb::Setting::Firmware as i32] {
                                // A delayed reply from a previous session must not satisfy this read.
                                let stale = wire::message_header(200, id ^ 1, true);
                                self.tx.send(Msg::Rx(ucd2::encode(4, 7, &stale))).unwrap();
                                settings.model = match self.scenario {
                                    Scenario::WrongModel => "unknown",
                                    _ => "Insta360 X6",
                                }
                                .into();
                                settings.firmware = "test".into();
                            } else {
                                assert_eq!(
                                    keys,
                                    [pb::Setting::Battery as i32, pb::Setting::Storage as i32]
                                );
                                match self.scenario {
                                    Scenario::Unplug => {
                                        self.tx.send(Msg::Gone(Error::NoDevice)).unwrap();
                                        return Ok(());
                                    }
                                    Scenario::BadCrc => {
                                        let mut frame = ucd2::encode(4, 1, &p);
                                        frame[7] ^= 1;
                                        self.tx.send(Msg::Rx(frame)).unwrap();
                                        return Ok(());
                                    }
                                    _ => settings.battery = Some(Default::default()),
                                }
                            }
                            pb::ReadSettingsReply {
                                settings: Some(settings),
                                ..Default::default()
                            }
                            .encode(&mut p)
                            .unwrap();
                        }
                        code::CAPTURE_STATUS => {
                            assert!(body.is_empty());
                            if !matches!(self.scenario, Scenario::MissingStatus) {
                                pb::CaptureStatusReply {
                                    status: Some(Default::default()),
                                }
                                .encode(&mut p)
                                .unwrap();
                            }
                            if matches!(self.scenario, Scenario::BadCrcLater) {
                                let mut frame =
                                    ucd2::encode(4, 2, &wire::message_header(200, 0, true));
                                frame[7] ^= 1;
                                then = Some(frame);
                            }
                        }
                        _ => panic!("unexpected command {method}"),
                    }
                    ucd2::encode(4, 0, &p)
                }
                _ => panic!("unexpected packet"),
            };
            for part in response.chunks(5) {
                self.tx.send(Msg::Rx(part.to_vec())).unwrap();
            }
            if let Some(frame) = then {
                self.tx.send(Msg::Rx(frame)).unwrap();
            }
            Ok(())
        }
        fn http_open(
            &mut self,
            _: &mut crate::framing::Framing,
            _: u32,
            _: &[u8],
        ) -> std::io::Result<()> {
            unreachable!()
        }
        fn http_ack(
            &mut self,
            _: &mut crate::framing::Framing,
            _: u32,
            _: u64,
        ) -> std::io::Result<()> {
            unreachable!()
        }
        fn http_close(&mut self, _: &mut crate::framing::Framing, _: u32) -> std::io::Result<()> {
            unreachable!()
        }
        fn busy(&self) -> bool {
            false
        }
        fn host(&self) -> &str {
            ""
        }
        fn stop(&mut self) {}
    }

    fn open(scenario: Scenario) -> Result<Session> {
        Session::identify(start(
            move |tx, _| {
                Ok(Device {
                    tx,
                    scenario,
                    sent: 0,
                })
            },
            None,
        ))
    }

    #[test]
    fn read_only_session() {
        let wrong = open(Scenario::WrongModel);
        assert!(
            matches!(&wrong, Err(Error::Unexpected(s)) if s.contains("\"unknown\"")),
            "{:?}",
            wrong.err()
        );
        let session = open(Scenario::Normal).unwrap();
        assert_eq!(session.firmware, "test");
        // Two requests per status read cross the 255 -> 1 boundary twice.
        for _ in 0..260 {
            assert!(session.status().unwrap().0.battery.is_some());
        }
        session.close().unwrap();
    }

    #[test]
    fn missing_is_not_idle() {
        let s = open(Scenario::MissingStatus).unwrap();
        assert!(matches!(s.status(), Err(Error::Unexpected(_))));
        s.close().unwrap();
    }

    /// A read the session's end fails returns why it ended, as does the next read once it ended between reads.
    #[test]
    fn interrupted_status() {
        for scenario in [Scenario::Unplug, Scenario::BadCrc, Scenario::BadCrcLater] {
            let session = open(scenario).unwrap();
            if matches!(scenario, Scenario::BadCrcLater) {
                session.status().unwrap();
            }
            let r = session.status();
            assert!(
                matches!(
                    (scenario, &r),
                    (Scenario::Unplug, Err(Error::NoDevice))
                        | (Scenario::BadCrc | Scenario::BadCrcLater, Err(Error::Desync))
                ),
                "{:?}",
                r.err()
            );
        }
    }

    #[test]
    #[ignore = "requires an X6 in USB Android App mode"]
    fn real_x6() {
        use std::time::{Duration, Instant};
        eprintln!("Waiting up to 90 seconds for an X6. Select Control with Android now.");
        let deadline = Instant::now() + Duration::from_secs(90);
        let session = loop {
            match Session::open() {
                Err(Error::NoDevice) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(250));
                }
                result => break result.unwrap(),
            }
        };
        eprintln!("{} {}", session.model, session.firmware);
        assert!(!session.firmware.is_empty());
        for _ in 0..2 {
            let (s, capture) = session.status().unwrap();
            eprintln!(
                "battery {:?}, storage {:?}, capture {:?}",
                s.battery, s.storage, capture
            );
            assert!(s.battery.is_some());
            std::thread::sleep(Duration::from_millis(1200));
        }
        session.close().unwrap();
    }
}
