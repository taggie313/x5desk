//! Windows USB on firmware v1.9.21. An acknowledged command alone is
//! insufficient: see docs/x4-usb.md for readbacks and capture evidence.
use super::*;

/// Advertised standard Video rates with confirmed parameter 31 readback.
/// The 360 names use panorama dimensions, including 3840x1920 at code 0.
pub(super) fn rate(both: bool, name: &str) -> Option<f64> {
    let (size, fps) = name.rsplit_once('_')?;
    let fps = fps.parse::<u32>().ok()?;
    let supported = match (both, size) {
        (true, "7680_3840") | (false, "2160_3840") => matches!(fps, 24 | 25 | 30),
        (true, "5760_2880") => matches!(fps, 24 | 25 | 30 | 48 | 50 | 60),
        (true, "3840_1920") => matches!(fps, 24 | 25 | 30 | 48 | 50 | 60 | 100),
        (false, "3840_2160" | "2720_1530" | "1920_1080" | "1530_2720" | "1080_1920") => {
            matches!(fps, 24 | 25 | 30 | 50 | 60)
        }
        _ => false,
    };
    (supported && conf::val(conf::Slot::Res, name).is_some()).then_some(f64::from(fps))
}
/// The two lenses returned all 65 FreeFrame profiles from configuration 46.
/// A square frame here is a single-lens crop, even when the code overlaps 360.
pub(super) fn freeframe_rate(name: &str) -> Option<f64> {
    let (size, fps) = name.rsplit_once('_')?;
    let fps = fps.parse::<u32>().ok()?;
    let supported = match size {
        "3840_2160" | "2160_3840" | "4000_3000" | "3000_4000" | "3840_3840" => {
            matches!(fps, 24 | 25 | 30)
        }
        "2720_1530" | "1530_2720" | "2720_2040" | "2040_2720" | "2720_2720" | "1920_1080"
        | "1080_1920" | "1920_1440" | "1440_1920" | "1920_1920" => {
            matches!(fps, 24 | 25 | 30 | 50 | 60)
        }
        _ => false,
    };
    (supported && conf::val(conf::Slot::Res, name).is_some()).then_some(f64::from(fps))
}
impl St {
    pub fn is_x4(&self) -> bool {
        self.o.model == "Insta360 X4"
            || self.conf.as_ref().is_some_and(|cf| {
                cf.blocks
                    .iter()
                    .any(|b| matches!(b.name.as_str(), "Sphere586" | "Fisheyes586"))
            })
    }

    pub fn x4_mode(&self, m: &str) -> bool {
        self.x4_usb
            && self
                .conf
                .as_ref()
                .and_then(|cf| cf.block(self.both))
                .and_then(|b| b.mode(m))
                .is_some()
            && if self.both {
                matches!(
                    m,
                    "PHOTO_SINGLE"
                        | "PHOTO_HDR"
                        | "PHOTO_BURST"
                        | "PHOTO_INTERVAL"
                        | "PHOTO_STARLAPSE"
                        | "VIDEO_NORMAL"
                        | "VIDEO_HDR"
                        | "VIDEO_TIMESHIFT"
                        | "VIDEO_BULLETTIME"
                        | "VIDEO_TIMELAPSE"
                        | "VIDEO_LOOPRECORDING"
                        | "VIDEO_DASHCAM"
                )
            } else {
                matches!(
                    m,
                    "PHOTO_SINGLE"
                        | "VIDEO_NORMAL"
                        | "VIDEO_SUPER"
                        | "VIDEO_SELFIE"
                        | "VIDEO_LOOPRECORDING"
                )
            }
    }

    pub fn x4_active(&self, o: &pb::Settings, m: &str) -> bool {
        self.x4_mode(m)
            && o.lens == self.o.lens
            && self.both == (o.lens() == pb::Lens::Both)
            && matches!(o.lens(), pb::Lens::Both | pb::Lens::Front | pb::Lens::Rear)
            && conf::known(o)
            && conf::current(o).as_deref() == Some(m)
            && if conf::photo(m) {
                o.video_mode == 100
            } else {
                o.photo_mode == 100
            }
    }

    pub fn x4_shutter(&self, m: &str) -> bool {
        self.x4_active(&self.o, m) && self.vals.as_deref() == Some(m)
            // A three-frame RAW HDR request remained in HDR_SHOOTING beyond
            // the photo timeout. Disable the button as well as guarding shoot.
            && (m != "PHOTO_HDR" || self.param_keys.contains(&(pb::Param::Format as i32))
                && self.po.format == 3)
    }

    pub fn x4_control(&self, m: &str, k: &str) -> bool {
        self.x4_active(&self.o, m)
            && self.vals.as_deref() == Some(m)
            && match (m, k) {
                ("PHOTO_SINGLE", "photography_self_timer" | "white_balance" | "exposure_bias") => {
                    true
                }
                ("PHOTO_SINGLE", "photo_resolution") => self.both,
                (
                    "VIDEO_SUPER" | "VIDEO_LOOPRECORDING",
                    "white_balance" | "exposure_bias" | "color_mode" | "fov_type",
                ) => {
                    !self.both
                        && self.po.resolution == 24
                        && self.param_keys.contains(&(pb::Param::Resolution as i32))
                }
                (
                    "VIDEO_NORMAL",
                    "white_balance" | "exposure_bias" | "record_resolution" | "color_mode",
                ) => true,
                ("PHOTO_SINGLE", "raw_capture_type") => true,
                // Zero may be acknowledged without clearing an active ceiling.
                ("VIDEO_NORMAL", "video_iso_top_limit") => {
                    self.po.video_exposure.is_some_and(|v| v.program == 5)
                        && self.param_keys.contains(&(pb::Param::VideoExposure as i32))
                        && matches!(self.po.iso_max, 800 | 1600 | 3200)
                }
                ("VIDEO_SUPER", "record_resolution") => {
                    !self.both
                        && self
                            .conf
                            .as_ref()
                            .and_then(|cf| cf.block(false)?.mode(m))
                            .and_then(|md| self.cur(md, k))
                            .is_some_and(|value| freeframe_rate(&value).is_some())
                }
                ("PHOTO_BURST", "burst_capture_params")
                | ("VIDEO_TIMESHIFT", "accelerate_frequency")
                | ("PHOTO_INTERVAL", "photo_resolution") => self.both,
                ("VIDEO_LOOPRECORDING", "record_duration") => self.loop_duration_available(),
                ("VIDEO_NORMAL" | "PHOTO_SINGLE", "fov_type") => !self.both,
                (
                    "VIDEO_NORMAL" | "PHOTO_SINGLE",
                    "exposure_program" | "exposure_iso" | "exposure_shutter_speed",
                ) => {
                    let axes = if conf::photo(m) {
                        self.po.photo_exposure
                    } else {
                        self.po.video_exposure
                    };
                    (self.both || m == "VIDEO_NORMAL")
                        && axes.is_some_and(|v| {
                            v.program == 3
                                || k == "exposure_program" && v.program == 5
                                || m == "VIDEO_NORMAL" && v.program == 2 && k != "exposure_iso"
                        })
                }
                _ => false,
            }
            && conf::slot(k).is_some_and(|s| {
                conf::types(s, conf::photo(m))
                    .iter()
                    .all(|p| self.param_keys.contains(&(*p as i32)))
            })
    }
}

impl W {
    // A Plain video still can leave key 25 at PureShot on both lenses.
    // Only undo the observed 5 -> 3 change for this exact stopped clip.
    pub(super) fn restore_x4_still(
        &self,
        c: &Camera,
        mode: &str,
        (profile, lens, rate): (pb::Profile, i32, i32),
    ) -> link::Result<bool> {
        use pb::Param::{Format, Resolution};
        use pb::Setting::{Lens, PhotoMode, VideoMode};
        if !self.st.x4_usb
            || self.st.both
            || conf::func(mode) != Some(profile)
            || self.st.o.lens != lens
        {
            return Ok(false);
        }
        for _ in 0..5 {
            if c.capture_status().wait()?.state == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        let o = c.settings(&[PhotoMode, VideoMode, Lens]).wait()?;
        if !self.st.x4_active(&o, mode) || c.active_sensor().wait()?.device != lens {
            return Ok(false);
        }
        let read = || -> link::Result<Option<i32>> {
            let r = c.params(&[Format, Resolution], profile).wait()?;
            Ok(r.params
                .filter(|p| {
                    p.resolution == rate
                        && [Format, Resolution]
                            .iter()
                            .all(|k| r.keys.contains(&(*k as i32)))
                })
                .map(|p| p.format))
        };
        let value = read()?;
        if value == Some(5) {
            return Ok(true);
        }
        if value != Some(3) || c.capture_status().wait()?.state != 0 {
            return Ok(false);
        }
        c.set_params(
            &[Format],
            pb::Params {
                format: 5,
                ..Default::default()
            },
            profile,
        )
        .wait()?;
        std::thread::sleep(Duration::from_millis(500));
        Ok(read()? == Some(5))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn camera() -> St {
        let conf=Conf::parse(46,br#"{
            "Sphere586":{
            "PHOTO_SINGLE":{"raw_capture_type":{"list":{"default":["INSP","PURESHOT","PURESHOT_RAW"]}}},
            "VIDEO_TIMELAPSE":{"lapse_time":{"list":{"default":["2","5","10","30"]}}},
            "PHOTO_HDR":{},"VIDEO_HDR":{},"VIDEO_LOOPRECORDING":{"record_duration":{"list":{"default":["60","180","300"]}}},"VIDEO_DASHCAM":{},"VIDEO_NORMAL":{"exposure_program":{"list":{"default":["FULL_AUTO","ISO_PRIORITY","SHUTTER_PRIORITY","MANUAL"]}},"video_iso_top_limit":{"list":{"default":["0","400","800","1600","3200","6400"]}},"record_resolution":{"list":{"default":["7680_3840_30","5760_2880_30","7680_3840_25"]}}}},
            "Fisheyes586":{"VIDEO_LOOPRECORDING":{"record_duration":{"list":{"default":["60","180","300"]}}},"VIDEO_NORMAL":{},"VIDEO_SUPER":{},"VIDEO_SELFIE":{}}
        }"#).unwrap();
        St {
            x4_usb: true,
            both: true,
            conf: Some(Arc::new(conf)),
            mode: Some("VIDEO_NORMAL".into()),
            vals: Some("VIDEO_NORMAL".into()),
            param_keys: vec![31, 39, 21],
            o: pb::Settings {
                model: "Insta360 X4".into(),
                firmware: "v1.9.21".into(),
                lens: 3,
                video_mode: 0,
                photo_mode: 100,
                ..Default::default()
            },
            ..Default::default()
        }
    }
    #[test]
    fn matches_lens_profile_and_echoed_keys() {
        let mut s = camera();
        assert!(s.can_select_sensor() && s.x4_shutter("VIDEO_NORMAL"));
        assert_eq!(
            s.allowed("record_resolution"),
            ["7680_3840_30", "5760_2880_30", "7680_3840_25"]
        );
        assert!(!s.x4_control("VIDEO_NORMAL", "fov_type"));
        s.param_keys.clear();
        assert!(!s.x4_control("VIDEO_NORMAL", "white_balance"));
        s.o.lens = 1;
        assert!(!s.x4_shutter("VIDEO_NORMAL"));
        s.both = false;
        assert!(s.x4_mode("VIDEO_SUPER"));
        assert!(!s.x4_mode("VIDEO_HDR"));
        s.cap = 1;
        s.po.resolution = 24;
        assert_eq!(s.recording_lens(), None);
        s.x4_usb = false;
        assert!(!s.x4_mode("VIDEO_NORMAL") && !s.can_select_sensor());
    }
    #[test]
    fn video_exposure_requires_confirmed_program_and_ceiling() {
        let mut s = camera();
        s.po.video_exposure = Some(pb::params::Exposure {
            program: 5,
            iso: 200,
            shutter: 0.01,
        });
        s.po.iso_max = 3200;
        assert!(s.allowed("video_iso_top_limit").is_empty());
        s.param_keys.push(24);
        assert_eq!(s.allowed("video_iso_top_limit"), ["800", "1600", "3200"]);
        assert_eq!(
            s.allowed("exposure_program"),
            ["FULL_AUTO", "SHUTTER_PRIORITY", "MANUAL"]
        );
        s.po.video_exposure.as_mut().unwrap().program = 2;
        assert!(!s.x4_control("VIDEO_NORMAL", "exposure_iso"));
        assert!(s.x4_control("VIDEO_NORMAL", "exposure_shutter_speed"));
        assert!(s.allowed("video_iso_top_limit").is_empty());
        s.po.video_exposure.as_mut().unwrap().program = 5;
        s.po.iso_max = 0;
        assert!(s.allowed("video_iso_top_limit").is_empty());
    }

    #[test]
    fn x4_verified_options_require_readback() {
        let mut s = camera();
        s.o.video_mode = 6;
        s.mode = Some("VIDEO_LOOPRECORDING".into());
        s.vals = s.mode.clone();
        s.po.resolution = 10;
        assert!(s.allowed("record_duration").is_empty());
        s.param_keys.push(29);
        assert_eq!(s.allowed("record_duration"), ["60", "180"]);
        assert!(s.x4_shutter("VIDEO_LOOPRECORDING"));
        s.o.video_mode = 2;
        s.mode = Some("VIDEO_TIMELAPSE".into());
        s.vals = s.mode.clone();
        s.lapse = Some(pb::LapseOptions {
            interval_ms: 2000,
            ..Default::default()
        });
        assert!(s.spacing().is_empty());
        s.po.resolution = 306;
        assert_eq!(s.spacing(), [2000, 5000, 10000]);
        s.o.video_mode = 100;
        s.o.photo_mode = 0;
        s.mode = Some("PHOTO_SINGLE".into());
        s.vals = s.mode.clone();
        assert!(s.allowed("raw_capture_type").is_empty());
        s.param_keys.push(25);
        assert_eq!(s.allowed("raw_capture_type"), ["PURESHOT", "PURESHOT_RAW"]);
    }
    #[test]
    fn loop_on_all_lenses_and_dashcam_in_360() {
        let mut s = camera();
        for (m, v, record, state) in [
            ("VIDEO_LOOPRECORDING", 6, 6, 18),
            ("VIDEO_DASHCAM", 14, 12, 29),
        ] {
            s.o.video_mode = v;
            s.mode = Some(m.into());
            s.vals = s.mode.clone();
            assert!(s.x4_shutter(m));
            assert!(matches!(conf::shot(m),Shot::Rec(x) if x as i32==record));
            assert!(running(state));
        }
        s.both = false;
        for lens in [1, 2] {
            s.o.lens = lens;
            s.o.video_mode = 6;
            s.mode = Some("VIDEO_LOOPRECORDING".into());
            s.vals = s.mode.clone();
            assert!(s.x4_mode("VIDEO_LOOPRECORDING"));
            assert!(s.x4_shutter("VIDEO_LOOPRECORDING"));
            s.po.resolution = 24;
            s.param_keys = vec![31];
            assert!(!s.loop_duration_available());
            s.param_keys.push(29);
            assert_eq!(s.allowed("record_duration"), ["60", "180"]);
            s.cap = 18;
            assert!(s.allowed("record_duration").is_empty());
            s.cap = 0;
            s.po.resolution = 23;
            assert!(!s.loop_duration_available());
            s.vals = None;
            assert!(!s.x4_shutter("VIDEO_LOOPRECORDING"));
            assert!(!s.x4_mode("VIDEO_DASHCAM"));
        }
    }
    #[test]
    fn recording_still_needs_an_explicit_capability_and_current_profile() {
        let mut s = camera();
        s.both = false;
        s.o.lens = 1;
        s.o.battery = Some(pb::Battery {
            level: 90,
            ..Default::default()
        });
        s.o.storage = Some(pb::Storage {
            free: 1000000000,
            ..Default::default()
        });
        s.since = Some(Instant::now() - Duration::from_secs(6));
        s.cap = 1;
        s.po.resolution = 24;
        assert!(s.video_photo().is_none());
        s.conf=Some(Arc::new(Conf::parse(46,br#"{"Fisheyes586":{
        "VIDEO_NORMAL":{"record_resolution":{"list":{"default":["3840_2160_30","3840_2160_60"]}},"shoot_on_video":{"list":{"default":["true"]}}},
        "VIDEO_LOOPRECORDING":{"record_resolution":{"list":{"default":["3840_2160_30"]}},"shoot_on_video":{"list":{"default":["true"]}}},
        "VIDEO_SUPER":{"record_resolution":{"list":{"default":["3840_2160_30","1920_1080_30","2720_1530_60"]}},"shoot_on_video":{"depend_on":["record_resolution"],"list":{"3840_2160_30":["false"],"1920_1080_30":["true"]}}}
        }}"#).unwrap()));
        for (m, v, state) in [("VIDEO_NORMAL", 0, 1), ("VIDEO_LOOPRECORDING", 6, 18)] {
            s.mode = Some(m.into());
            s.vals = s.mode.clone();
            s.o.video_mode = v;
            s.cap = state;
            for lens in [1, 2] {
                s.o.lens = lens;
                s.po.resolution = 24;
                assert!(s.video_photo().is_some());
                s.po.resolution = 23;
                assert!(s.video_photo().is_none());
            }
            s.po.resolution = 24;
            s.cap = 0;
            assert!(s.video_photo().is_none());
        }
        s.mode = Some("VIDEO_SUPER".into());
        s.vals = s.mode.clone();
        s.o.video_mode = 5;
        assert_eq!(
            s.allowed("record_resolution"),
            ["3840_2160_30", "1920_1080_30", "2720_1530_60"]
        );
        s.po.video_exposure = Some(pb::params::Exposure {
            program: 3,
            shutter: 1. / 30.,
            ..Default::default()
        });
        assert_eq!(
            s.allowed("record_resolution"),
            ["3840_2160_30", "1920_1080_30"]
        );
        s.po.resolution = 38;
        assert!(s.x4_control("VIDEO_SUPER", "record_resolution"));
        s.po.resolution = 24;
        s.cap = 17;
        assert!(s.video_photo().is_none());
        s.po.resolution = 29;
        assert!(s.video_photo().is_some());
        s.freeframe_still = Some(Instant::now());
        assert!(s.video_photo().is_none());
    }

    #[test]
    fn separate_hdr_shutters() {
        let mut s = camera();
        s.o.video_mode = 3;
        s.mode = Some("VIDEO_HDR".into());
        s.vals = s.mode.clone();
        assert!(s.x4_shutter("VIDEO_HDR"));
        s.o.video_mode = 100;
        s.o.photo_mode = 1;
        s.mode = Some("PHOTO_HDR".into());
        s.vals = s.mode.clone();
        s.po.timer = 5;
        s.po.format = 3;
        assert!(!s.x4_shutter("PHOTO_HDR"));
        s.param_keys.push(pb::Param::Format as i32);
        s.po.format = 4;
        assert!(!s.x4_shutter("PHOTO_HDR"));
        s.po.format = 3;
        assert!(s.x4_shutter("PHOTO_HDR"));
        assert_eq!(s.photo_delays("PHOTO_HDR"), (0, 5));
        s.vals = None;
        assert!(!s.x4_shutter("PHOTO_HDR"));
    }
}

#[test]
fn standard_video_rate_codes() {
    let groups: &[(&str, &[(u32, i32)])] = &[
        ("7680_3840", &[(30, 167), (25, 166), (24, 165)]),
        (
            "5760_2880",
            &[
                (60, 252),
                (50, 251),
                (48, 338),
                (30, 10),
                (25, 19),
                (24, 20),
            ],
        ),
        (
            "3840_1920",
            &[
                (100, 250),
                (60, 11),
                (50, 12),
                (48, 208),
                (30, 0),
                (25, 98),
                (24, 97),
            ],
        ),
        (
            "3840_2160",
            &[(60, 23), (50, 92), (30, 24), (25, 48), (24, 49)],
        ),
        ("2160_3840", &[(30, 124), (25, 125), (24, 126)]),
        (
            "2720_1530",
            &[(60, 38), (50, 100), (30, 39), (25, 50), (24, 51)],
        ),
        (
            "1920_1080",
            &[(60, 40), (50, 81), (30, 29), (25, 52), (24, 53)],
        ),
        (
            "1530_2720",
            &[(60, 132), (50, 133), (30, 134), (25, 135), (24, 136)],
        ),
        (
            "1080_1920",
            &[(60, 68), (50, 82), (30, 64), (25, 71), (24, 85)],
        ),
    ];
    for (i, (size, codes)) in groups.iter().enumerate() {
        for &(fps, code) in *codes {
            let key = format!("{size}_{fps}");
            assert_eq!(rate(i < 3, &key), Some(f64::from(fps)), "{key}");
            assert_eq!(rate(i >= 3, &key), None);
            assert_eq!(
                conf::val(conf::Slot::Res, &key),
                Some(f64::from(code)),
                "{key}"
            );
        }
    }
    assert_eq!(rate(false, "2160_3840_60"), None);
    assert_eq!(rate(true, "7680_3840_60"), None);
}

#[test]
fn freeframe_readback_codes() {
    // Column order: 24, 25, 30, 50, 60 fps. Missing columns are unsupported.
    let rows: &[(&str, &[i32])] = &[
        ("1080_1920", &[85, 71, 64, 82, 68]),
        ("1440_1920", &[297, 296, 65, 294, 67]),
        ("1530_2720", &[136, 135, 134, 133, 132]),
        ("1920_1080", &[53, 52, 29, 81, 40]),
        ("1920_1440", &[59, 58, 42, 218, 62]),
        ("1920_1920", &[304, 303, 302, 300, 299]),
        ("2040_2720", &[313, 312, 311, 309, 308]),
        ("2160_3840", &[126, 125, 124]),
        ("2720_1530", &[51, 50, 39, 100, 38]),
        ("2720_2040", &[57, 56, 41, 216, 215]),
        ("2720_2720", &[293, 292, 291, 289, 288]),
        ("3000_4000", &[280, 279, 278]),
        ("3840_2160", &[49, 48, 24]),
        ("3840_3840", &[165, 166, 167]),
        ("4000_3000", &[55, 54, 31]),
    ];
    let mut ids = std::collections::HashSet::new();
    for (size, codes) in rows {
        for (i, fps) in [24, 25, 30, 50, 60].into_iter().enumerate() {
            let name = format!("{size}_{fps}");
            assert_eq!(freeframe_rate(&name), codes.get(i).map(|_| fps as f64));
            if let Some(&code) = codes.get(i) {
                assert_eq!(
                    conf::val(conf::Slot::Res, &name),
                    Some(code as f64),
                    "{name}"
                );
                assert!(ids.insert(code));
            }
        }
    }
    assert_eq!(ids.len(), 65);
    assert_eq!(freeframe_rate("7680_3840_30"), None);
    assert_eq!(freeframe_rate("2720_1530_48"), None);
}
