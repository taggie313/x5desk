//! The capture worker: a thread that runs the capture requests on the camera worker's session (`camera::Tap`): the
//! mode and its values, `/CONF` (`conf`) once per session, the status and the notifications, the live preview's
//! calibration, clock and start, setting changes, the shutter (a photo; a recording's or timelapse's explicit start
//! or stop), highlight marks. It checks what a host asks for: a setting only to a value `/CONF` allows the mode now,
//! no start at 5 % battery or less unless charging, a start or stop only when the camera's capture state is the other
//! one, no mode or setting change while the camera captures (each read from the camera first). Its reports carry the
//! session they belong to; a command sent as [`Cmd::Ask`] gets its outcome in the report after it ([`St::out`]).
//! Another host on the same session (an agents' host beside the app's screens) gets copies of the reports
//! ([`Cmd::Tee`]) and follows the session without reloading it ([`Cmd::Follow`]).

mod preset;
mod timed;
mod video_photo;
mod x4;
use crate::{
    camera::{self, Tees},
    conf::{self, Conf, Shot, Write},
    mono,
};
use link::{Camera, Note, code, pb};
pub use preset::{Preset, Values};
use std::{
    sync::{
        Arc,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
pub use timed::StopTimer;

const T: Duration = Duration::from_secs(10);

pub enum Cmd {
    /// the session (`camera::Tap::sid`) and its handle: its state read anew, also when it is the one the worker has
    Cam(u32, Option<Camera>),
    /// [`Cmd::Cam`] unless the worker has that session or a later one already (another host following the session;
    /// session numbers only grow)
    Follow(u32, Option<Camera>),
    /// every report to this sender too (another host), the next one first; dropped once its receiver is gone
    Tee(Sender<(u32, St)>),
    Live(bool),
    Mode(String),
    Lens(u32, pb::Lens),
    /// Session, capture state and explicit single-lens destination. Never
    /// reinterpret a late recording request as an idle lens switch.
    RecordingLens(u32, i32, pb::Lens),
    /// Session, active sensor and observed recording start.
    VideoPhoto(u32, pb::Lens, Instant),
    /// Session, lens, observed value and requested change.
    VideoOption(u32, pb::Lens, VideoOption, VideoOption),
    /// Session, original spacing and desired spacing in milliseconds.
    LapseSpacing(u32, pb::LapseMode, u32, u32),
    /// a setting of the current mode (`/CONF` key and value): only a value its list allows now
    Set(String, String),
    /// Session, reviewed settings and saved values.
    Preset(u32, Preset, Values),
    /// the shutter of a photo mode
    Shoot,
    /// a recording or timelapse of the current mode started, stopped: not while the camera already does, or does
    /// not; no start at 5 % battery or less unless charging
    Start,
    /// Desktop timer for this session and lapse mode. Requires a live USB session.
    StartTimed(u32, pb::LapseMode, u32),
    Stop,
    /// a highlight mark in the running recording
    Mark,
    Note(Note),
    /// command `c` (Mode, Set, Shoot, Start, Stop, Mark) with its outcome in the report after it ([`St::out`], under
    /// number `n`); with `seen`, refused unless the camera is as the caller saw it when it checked `c`
    Ask {
        n: u64,
        c: Box<Cmd>,
        seen: Option<Seen>,
    },
    Quit,
}

/// What a caller checked a command against: the camera's mode, its lens block (360), whether its sub-mode is one the
/// protocol knows (`conf::known`).
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub mode: String,
    pub both: bool,
    pub known: bool,
}

impl Seen {
    /// The camera as `st` shows it; none without a mode.
    pub fn of(st: &St) -> Option<Seen> {
        Some(Seen {
            mode: st.mode.clone()?,
            both: st.both,
            known: conf::known(&st.o),
        })
    }
}

/// What an asked command ([`Cmd::Ask`]) came to.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// it went to the camera, which took it; what it answered (the photo's or clip's URI), if anything
    Sent(Option<String>),
    /// nothing went to the camera, or nothing more after a look at its state: why
    No(String),
    /// the camera or the link failed
    Failed(String),
}

/// What the worker knows: the camera's `/CONF`, lens block, mode and its values, status, and the live preview's
/// calibration, parameters and clock.
#[derive(Clone, Default)]
pub struct St {
    pub on: bool,
    pub x6: bool,
    /// Confirmed X5 USB session with the tested firmware and configuration.
    pub x5_usb: bool,
    pub x4_usb: bool,
    pub conf: Option<Arc<Conf>>,
    /// 360 (`Sphere06C`), else a single lens
    pub both: bool,
    pub mode: Option<String>,
    pub po: pb::Params,
    pub param_keys: Vec<i32>,
    pub video_times: Vec<pb::video_times_reply::Estimate>,
    pub photo_counts: Vec<pb::photo_counts_reply::Estimate>,
    pub lapse: Option<pb::LapseOptions>,
    pub o: pb::Settings,
    pub cap: i32,
    /// capturing since (this computer's clock); the camera's capture time then, s
    pub since: Option<Instant>,
    /// Give a FreeFrame still time to finish before another shutter or lens change.
    pub freeframe_still: Option<Instant>,
    /// X4 video profile, sensor and resolution observed with format 5 before an in-video still.
    pub x4_still_restore: Option<(pb::Profile, i32, i32)>,
    pub stop_timer: Option<StopTimer>,
    pub temp: Option<pb::TempNote>,
    /// calibration string and the option it came from
    pub cal: Option<(String, &'static str)>,
    pub params: Option<pb::LiveNote>,
    /// mono ns − camera ns, and the round trip it was measured with, ms
    pub off: Option<(i64, f64)>,
    pub live: bool,
    /// Completed sensor selection attempts in this camera session.
    pub lens_revision: u64,
    pub note: Option<(String, bool)>,
    /// notifications seen, the last one
    pub notes: u64,
    pub last: String,
    /// the mode whose params the last load read (`po` is that mode's); none while it failed
    pub vals: Option<String>,
    /// the newest asked command's number and outcome ([`Cmd::Ask`]), kept across sessions
    pub out: Option<(u64, Out)>,
    /// when the capture state was last read from the camera or reported by it
    pub cap_at: Option<Instant>,
}

fn retry_x6_stop(
    mode: pb::RecordMode,
    before: &pb::CaptureStatus,
    after: &pb::CaptureStatus,
) -> bool {
    let expected = match mode {
        pb::RecordMode::Looprecording => pb::CaptureState::LoopRecording,
        pb::RecordMode::Super => pb::CaptureState::SuperRecording,
        _ => return false,
    };
    before.state == expected as i32 && after.state == before.state && after.elapsed > before.elapsed
}

/// X5 standard Video can ignore ISO priority when shutter is nonzero.
/// Clear the automatic axis. Seed newly manual axes at ISO 200 and 1/100 s.
fn single_lens_program(e: &mut pb::params::Exposure) {
    use pb::params::exposure::Program::*;
    match e.program() {
        Auto => {
            e.iso = 0;
            e.shutter = 0.;
        }
        IsoPriority => {
            e.shutter = 0.;
            if e.iso == 0 {
                e.iso = 200;
            }
        }
        ShutterPriority => {
            e.iso = 0;
            if e.shutter == 0. {
                e.shutter = 0.01;
            }
        }
        Manual => {
            if e.iso == 0 {
                e.iso = 200;
            }
            if e.shutter == 0. {
                e.shutter = 0.01;
            }
        }
        _ => {}
    }
}

/// Single-lens rates verified for both the profile write and a live lens cut.
/// The camera configuration can further restrict this set.
fn x6_single_rate(mode: &str, value: &str) -> bool {
    match value {
        "3840_2160_24" => matches!(mode, "VIDEO_NORMAL" | "VIDEO_PURE"),
        "3840_2160_25" | "3840_2160_30" | "3840_2160_50" | "3840_2160_60" => {
            matches!(mode, "VIDEO_NORMAL" | "VIDEO_PURE" | "VIDEO_LOOPRECORDING")
        }
        _ => false,
    }
}

/// Verified X6 video parameters and X5 USB InstaFrame framing.
/// Keep the HDR flag separate from the camera's IQ color profiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoOption {
    Pro(bool),
    FreeFramePro(bool),
    DarkEis(bool),
    Sharpness(u32),
    Hdr(bool),
    Angle(u32),
    InstaFrameAngle(u32),
    Horizon(bool),
    Zoom(u8),
    Normal,
    ILog,
    DolbyVision,
}

impl VideoOption {
    fn value(self, both: bool) -> (pb::Param, pb::Params) {
        use pb::{Param as P, Params as V};
        match self {
            Self::Pro(on) | Self::FreeFramePro(on) => (
                P::ExposureControl,
                V {
                    exposure_control: Some(if on { 2 } else { 1 }),
                    ..V::default()
                },
            ),
            Self::DarkEis(on) => (
                P::DarkEis,
                V {
                    dark_eis: Some(on),
                    ..V::default()
                },
            ),
            Self::Sharpness(n) => (
                P::Sharpness,
                V {
                    sharpness: n,
                    ..V::default()
                },
            ),
            Self::Hdr(on) => (
                P::Hdr,
                V {
                    hdr: on,
                    ..V::default()
                },
            ),
            profile @ (Self::Normal | Self::ILog | Self::DolbyVision) => (
                P::ColorMode,
                V {
                    // The X6 reuses 2 for single-lens Normal and panoramic I-Log.
                    color_mode: Some(match profile {
                        Self::DolbyVision => 5,
                        Self::Normal if both => 1,
                        _ => 2,
                    }),
                    ..V::default()
                },
            ),
            Self::Angle(n) | Self::InstaFrameAngle(n) => (
                P::ViewAngle,
                V {
                    view_angle: Some(n),
                    ..V::default()
                },
            ),
            Self::Horizon(on) => (
                P::Horizon,
                V {
                    horizon: i32::from(on),
                    ..V::default()
                },
            ),
            Self::Zoom(n) => (
                P::Zoom,
                V {
                    zoom: f64::from(n) / 10.,
                    ..V::default()
                },
            ),
        }
    }
}

impl St {
    /// X4 photos and X6 Single Photo start its own countdown on TAKE_PHOTO. The X5
    /// needs the host to wait. Ignore values from a previous profile.
    pub fn photo_delays(&self, mode: &str) -> (u32, u32) {
        if !conf::photo(mode) || self.vals.as_deref() != Some(mode) {
            (0, 0)
        } else if self.x4_usb || self.x6 && mode == "PHOTO_SINGLE" {
            (0, self.po.timer)
        } else {
            (self.po.timer, 0)
        }
    }

    /// Prefer the selected volume's estimate, including an explicit zero.
    /// Photo profiles can use Param 41 for an image count. Never display
    /// that value as seconds or borrow time from the other volume.
    pub fn video_seconds(&self) -> u32 {
        if let Some(selected) = self.o.storage.as_ref()
            && let Ok(volume) = pb::Volume::try_from(selected.volume)
            && let Some(seconds) = self.remaining_video(volume)
        {
            return seconds;
        }
        let current = self.mode == self.vals
            && self
                .mode
                .as_deref()
                .is_some_and(|m| m.starts_with("VIDEO_"));
        if !current
            || self.x6 && matches!(self.mode.as_deref(), Some("VIDEO_NORMAL" | "VIDEO_SUPER"))
        {
            self.o.video_left
        } else {
            self.o.video_left.max(self.po.time_left)
        }
    }

    fn capacity_profile(&self, photos: bool) -> Option<pb::Profile> {
        let mode = self.mode.as_deref()?;
        if !self.x6 || self.conf.as_ref()?.version != 37 || !conf::x6_active(&self.o, mode) {
            return None;
        }
        match (photos, mode) {
            (false, "VIDEO_NORMAL" | "VIDEO_SUPER") | (true, "PHOTO_SINGLE" | "PHOTO_INTERVAL") => {
                conf::func(mode)
            }
            _ => None,
        }
    }

    fn current_card(&self, volume: pb::Volume) -> Option<()> {
        if self.mode != self.vals || !matches!(volume, pb::Volume::Internal | pb::Volume::Sd) {
            return None;
        }
        let mut cards = self.o.storages.iter().filter(|s| s.volume == volume as i32);
        let card = cards.next()?;
        if cards.next().is_some() || card.card != pb::Card::Ok as i32 || card.total == 0 {
            return None;
        }
        Some(())
    }

    /// Image count only while Single or Interval Photo is active. A query
    /// for an inactive profile can return the current video's seconds.
    pub fn remaining_photos(&self, volume: pb::Volume) -> Option<u32> {
        self.capacity_profile(true)?;
        self.current_card(volume)?;
        let mut matches = self
            .photo_counts
            .iter()
            .filter(|s| s.volume == volume as i32);
        let value = matches.next()?.images?;
        matches.next().is_none().then_some(value)
    }

    pub fn photo_capacity(&self) -> u32 {
        if self.x4_usb
            && self.mode == self.vals
            && self.mode.as_deref() == Some("PHOTO_SINGLE")
            && self.param_keys.contains(&(pb::Param::TimeLeft as i32))
        {
            return self.po.time_left;
        }
        self.o
            .storage
            .as_ref()
            .and_then(|s| pb::Volume::try_from(s.volume).ok())
            .and_then(|v| self.remaining_photos(v))
            .unwrap_or(self.o.photos_left)
    }

    /// Per-volume estimates, including an explicit zero. Never infer the
    /// selected storage from the order of the returned entries.
    pub fn remaining_video(&self, volume: pb::Volume) -> Option<u32> {
        self.capacity_profile(false)?;
        self.current_card(volume)?;
        let mut matches = self
            .video_times
            .iter()
            .filter(|s| s.volume == volume as i32);
        let value = matches.next()?.seconds?;
        matches.next().is_none().then_some(value)
    }

    /// Spacing is independent of the photography profile. Do not replace
    /// a preset that also changes duration, speed or output type.
    pub fn spacing(&self) -> Vec<u32> {
        if self.is_x4() && !self.x4_usb {
            return vec![];
        }
        let Some(o) = self.lapse else { return vec![] };
        if !self.sensor_controls()
            || !self.both
            || self.cap != 0
            || self.mode != self.vals
            || o.duration != 0
            || o.output != 0
            || o.speed != 0
        {
            return vec![];
        }
        let Some(m) = self.mode.as_deref() else {
            return vec![];
        };
        if !conf::active(&self.o, m, self.x6) {
            return vec![];
        }
        let choices: &[u32] = match m {
            "VIDEO_TIMELAPSE"
                if self.x4_usb
                    && self.po.resolution == 306
                    && self.param_keys.contains(&(pb::Param::Resolution as i32)) =>
            {
                &[2000, 5000, 10000]
            }
            "VIDEO_TIMELAPSE"
                if self.x5_usb
                    && self.po.resolution == 167
                    && self.param_keys.contains(&(pb::Param::Resolution as i32)) =>
            {
                &[2000, 5000, 10000]
            }
            "VIDEO_TIMELAPSE" if self.x6 && self.po.resolution == 167 => &[500, 1000, 2000, 5000],
            "PHOTO_INTERVAL" => &[3000, 5000, 10000],
            _ => return vec![],
        };
        let allowed = self.allowed("lapse_time");
        let values: Vec<_> = choices
            .iter()
            .copied()
            .filter(|&ms| allowed.contains(&(ms as f64 / 1000.).to_string()))
            .collect();
        if values.contains(&o.interval_ms) {
            values
        } else {
            vec![]
        }
    }

    fn instaframe_angle(&self, requested: u32) -> Option<u32> {
        use pb::{Lens, Param};
        let cf = self.conf.as_ref()?;
        let tested = match (
            self.x6,
            self.x5_usb,
            self.o.lens(),
            self.both,
            self.po.resolution,
        ) {
            (true, false, Lens::Front, false, 43) => {
                cf.version == 37 && self.o.model == "Insta360 X6" && self.o.firmware == "v1.4.165"
            }
            (false, true, Lens::Both, true, 0) => {
                cf.version == 71 && self.o.model == "Insta360 X5" && self.o.firmware == "v1.14.21"
            }
            _ => false,
        };
        if !tested
            || self.o.stitching
            || self.cap != 0
            || self.mode.as_deref() != Some("VIDEO_GIMBAL")
            || self.mode != self.vals
            || !conf::active(&self.o, "VIDEO_GIMBAL", self.x6)
            || ![
                Param::Resolution,
                Param::ViewAngle,
                Param::Fov,
                Param::Horizon,
                Param::Zoom,
            ]
            .iter()
            .all(|&key| self.param_keys.contains(&(key as i32)))
            || self.po.fov != 14
            || self.po.horizon != if self.x6 { 0 } else { 2 }
            || !conf::same(self.po.zoom, if self.x6 { 1. } else { 0. })
        {
            return None;
        }
        let slide = cf
            .block(self.both)?
            .mode("VIDEO_GIMBAL")?
            .keys
            .iter()
            .find(|k| k.name == "fov_type_slide")?;
        let list = slide.allowed(&|_| None);
        // X5 also returned 135 on entry and accepted it again on restoration.
        let valid = |n| {
            matches!(n, 80 | 110 | 160) && list.contains(&n.to_string()) || self.x5_usb && n == 135
        };
        let current = self.po.view_angle?;
        (valid(current) && valid(requested)).then_some(current)
    }

    /// Return the current value only if this transition is reversible.
    pub fn video_option(&self, target: VideoOption) -> Option<VideoOption> {
        use VideoOption::*;
        if let InstaFrameAngle(n) = target {
            return self.instaframe_angle(n).map(InstaFrameAngle);
        }
        if let FreeFramePro(_) = target {
            use pb::Param::*;
            if !self.x6
                || self.cap != 0
                || self.mode.as_deref() != Some("VIDEO_SUPER")
                || self.mode != self.vals
                || !conf::x6_active(&self.o, "VIDEO_SUPER")
                || self.o.model != "Insta360 X6"
                || self.po.fov != 14
                || self.po.horizon != 1
                || !self.freeframe_profile(match (self.o.lens(), self.po.resolution) {
                    (pb::Lens::Front | pb::Lens::Rear, 24) => "3840_2160_30",
                    (pb::Lens::Front | pb::Lens::Rear, 48) => "3840_2160_25",
                    (pb::Lens::Front | pb::Lens::Rear, 92) => "3840_2160_50",
                    (pb::Lens::Front | pb::Lens::Rear, 23) => "3840_2160_60",
                    (pb::Lens::Front, 417) => "6016_3384_30",
                    (pb::Lens::Front, 418) => "6016_3384_25",
                    _ => return None,
                })
                || ![VideoExposure, ExposureControl, Horizon]
                    .iter()
                    .all(|&k| self.param_keys.contains(&(k as i32)))
            {
                return None;
            }
            let e = self.po.video_exposure?;
            return match self.po.exposure_control {
                Some(1) if e.program == 5 => Some(FreeFramePro(false)),
                Some(2) if link::x6::freeframe_exposure(e) => Some(FreeFramePro(true)),
                _ => None,
            };
        }
        if !self.x6
            || self.cap != 0
            || self.mode.as_deref() != Some("VIDEO_NORMAL")
            || self.mode != self.vals
            || !conf::x6_active(&self.o, "VIDEO_NORMAL")
            || self.conf.as_ref()?.version != 37
            || !self
                .param_keys
                .contains(&(target.value(self.both).0 as i32))
            || !self.param_keys.contains(&(pb::Param::Resolution as i32))
        {
            return None;
        }
        let p = &self.po;
        let tested = matches!(
            (self.o.lens(), self.both, p.resolution),
            (pb::Lens::Both, true, 402) | (pb::Lens::Front | pb::Lens::Rear, false, 24)
        ) && self.param_keys.contains(&(pb::Param::VideoExposure as i32));
        // A zoom acknowledgement alone did not change recorded framing.
        // X6 standard single-lens Video uses the slide angle in degrees.
        let framing = !self.both
            && p.color_mode == Some(2)
            && conf::same(p.zoom, 1.)
            && [
                pb::Param::Horizon,
                pb::Param::ViewAngle,
                pb::Param::Zoom,
                pb::Param::ColorMode,
            ]
            .iter()
            .all(|&k| self.param_keys.contains(&(k as i32)));
        match (self.o.lens(), p.resolution, target) {
            (pb::Lens::Front | pb::Lens::Rear, 24, Angle(88 | 110 | 154))
                if framing && p.horizon == 0 =>
            {
                p.view_angle
                    .filter(|v| matches!(v, 88 | 110 | 154))
                    .map(Angle)
            }
            (pb::Lens::Front | pb::Lens::Rear, 24, Horizon(_))
                if framing && p.view_angle == Some(110) && matches!(p.horizon, 0 | 1) =>
            {
                Some(Horizon(p.horizon == 1))
            }
            (_, _, Pro(_)) if tested => match (p.exposure_control, p.video_exposure?.program) {
                (Some(1), 5) => Some(Pro(false)),
                (Some(2), 0..=3) => Some(Pro(true)),
                _ => None,
            },
            (_, _, DarkEis(_)) if tested && matches!(p.video_exposure?.program, 0 | 5) => {
                p.dark_eis.map(DarkEis)
            }
            (pb::Lens::Both, 402, Sharpness(0..=2))
                if p.sharpness <= 2 && p.video_exposure.as_ref()?.program == 0 =>
            {
                Some(Sharpness(p.sharpness))
            }
            // Field 63 is a preference. The resulting files still signal BT.709.
            (pb::Lens::Both, 0 | 167, Hdr(_))
                if self.both
                    && self.o.firmware == "v1.4.165"
                    && self.param_keys.contains(&(pb::Param::ColorMode as i32))
                    && p.color_mode == Some(1) =>
            {
                Some(Hdr(p.hdr))
            }
            (pb::Lens::Both, 402, Hdr(_)) if self.both => Some(Hdr(p.hdr)),
            (
                pb::Lens::Front | pb::Lens::Rear,
                23 | 24 | 48 | 49 | 92 | 122..=126 | 203..=205,
                Normal | DolbyVision,
            ) if !self.both
                && p.horizon == 0
                && self.param_keys.contains(&(pb::Param::Horizon as i32)) =>
            {
                match p.color_mode {
                    Some(2) => Some(Normal),
                    Some(5) => Some(DolbyVision),
                    _ => None,
                }
            }
            (
                pb::Lens::Both,
                0 | 11 | 12 | 97 | 98 | 165..=167 | 208 | 402,
                Normal | ILog | DolbyVision,
            ) if self.both => match p.color_mode {
                Some(1) => Some(Normal),
                Some(2) => Some(ILog),
                Some(5) => Some(DolbyVision),
                _ => None,
            },
            (pb::Lens::Rear, 24, Zoom(10 | 12)) => [10, 12]
                .into_iter()
                .find(|&v| conf::same(p.zoom, f64::from(v) / 10.))
                .map(Zoom),
            _ => None,
        }
    }

    fn freeframe_confirmed(&self, expected: pb::params::Exposure) -> bool {
        let Some(actual) = self.po.video_exposure else {
            return false;
        };
        if actual.program != expected.program {
            return false;
        }
        if self.x5_usb && actual.program == 5 {
            return true;
        }
        actual.iso == expected.iso
            && (actual.shutter == expected.shutter
                || self.x6
                    && link::x6::freeframe_denominator(expected.shutter).is_some_and(|d| {
                        link::x6::freeframe_denominator(actual.shutter) == Some(d)
                    }))
    }

    /// Profile 16 uses a separate Pro switch on X6. The X5 reports
    /// FullAuto directly in the exposure tuple and retains its manual axes.
    pub fn freeframe_exposure_controls(&self) -> bool {
        use pb::Param::*;
        if self.x6 {
            let pro = VideoOption::FreeFramePro(true);
            return self.video_option(pro) == Some(pro);
        }
        self.x5_usb
            && !self.both
            && !self.o.stitching
            && self.cap == 0
            && self.o.model == "Insta360 X5"
            && self.o.firmware == "v1.14.21"
            && self.conf.as_ref().is_some_and(|cf| cf.version == 71)
            && self.mode.as_deref() == Some("VIDEO_SUPER")
            && self.vals == self.mode
            && conf::active(&self.o, "VIDEO_SUPER", false)
            && matches!(self.o.lens(), pb::Lens::Front | pb::Lens::Rear)
            && matches!(self.po.resolution, 24 | 48)
            && self.po.fov == 14
            && self.po.horizon == 1
            && [Resolution, Fov, Horizon, VideoExposure]
                .iter()
                .all(|&k| self.param_keys.contains(&(k as i32)))
            && self.po.video_exposure.is_some_and(|e| {
                link::x6::freeframe_exposure(e)
                    || (e.program == 5
                        && link::x6::freeframe_exposure(pb::params::Exposure { program: 3, ..e }))
            })
    }

    // Changing aspect alone can retain an incompatible FOV. The X6
    // reads back the requested resolution but then refuses to record.
    fn freeframe_profile(&self, rate: &str) -> bool {
        if !self.x6
            || self.both
            || self.o.firmware != "v1.4.165"
            || self.o.stitching
            || ![pb::Param::Resolution, pb::Param::Fov]
                .iter()
                .all(|&k| self.param_keys.contains(&(k as i32)))
            || !matches!(self.po.fov, 1 | 2 | 4 | 10 | 13 | 14)
        {
            return false;
        }
        let Some(cf) = self.conf.as_ref().filter(|cf| cf.version == 37) else {
            return false;
        };
        let Some(md) = cf.block(false).and_then(|b| b.mode("VIDEO_SUPER")) else {
            return false;
        };
        let Some(id) = pb::Resolution::from_str_name(&format!("RESOLUTION_{rate}")) else {
            return false;
        };
        let Some(fov) = self.cur(md, "fov_type") else {
            return false;
        };
        link::x6::freeframe_rate(id as i32)
            && md
                .keys
                .iter()
                .find(|k| k.name == "fov_type")
                .is_some_and(|k| {
                    k.allowed(&|dep| {
                        if dep == "record_resolution" {
                            Some(rate.to_owned())
                        } else {
                            self.cur(md, dep)
                        }
                    })
                    .contains(&fov)
                })
    }

    /// Extended standard Video rates are conditional on the camera's current
    /// horizon and color settings. Live cuts were tested with Normal only.
    fn shutter_fits(&self, seconds: f64) -> bool {
        let fps = match self.po.resolution {
            418 | 48 => 25,
            417 | 24 => 30,
            92 => 50,
            23 => 60,
            _ => return false,
        };
        link::x6::freeframe_denominator(seconds).is_some_and(|d| d >= fps)
    }

    fn single_rate(&self, mode: &str, value: &str, cut: bool) -> bool {
        use pb::Param as P;
        if mode == "VIDEO_SUPER"
            && self.po.video_exposure.is_some_and(|e| {
                matches!(e.program, 2 | 3)
                    && !value
                        .rsplit('_')
                        .next()
                        .and_then(|v| v.parse::<u32>().ok())
                        .is_some_and(|fps| e.shutter <= 1. / f64::from(fps) + 0.5e-9)
            })
        {
            return false;
        }
        if self.x5_usb {
            // The X5 uses the same rates for portrait and landscape.
            // Keep these bounded even if a newer configuration adds rates.
            let Some((size, fps)) = value.rsplit_once('_') else {
                return false;
            };
            let low = matches!(fps, "24" | "25" | "30");
            let regular = low || matches!(fps, "50" | "60");
            if mode == "VIDEO_SUPER" {
                return match size {
                    "3840_2160" | "2160_3840" | "4000_3000" | "3000_4000" | "3840_3840" => low,
                    "2720_1530" | "1530_2720" | "1920_1080" | "1080_1920" | "2720_2040"
                    | "2040_2720" | "1920_1440" | "1440_1920" | "2720_2720" | "1920_1920" => {
                        regular
                    }
                    _ => false,
                };
            }
            let hd = matches!(size, "1920_1080" | "1080_1920");
            if !hd && !matches!(size, "3840_2160" | "2160_3840" | "2720_1530" | "1530_2720") {
                return false;
            }
            return match mode {
                "VIDEO_PURE" => low,
                "VIDEO_NORMAL" | "VIDEO_LOOPRECORDING" => {
                    regular || hd && matches!(fps, "100" | "120")
                }
                _ => false,
            };
        }
        if mode == "VIDEO_SUPER" {
            return self.freeframe_profile(value)
                && (!cut || link::x6::freeframe_cut(self.po.resolution));
        }
        if x6_single_rate(mode, value) {
            return true;
        }
        if mode != "VIDEO_NORMAL"
            || self.conf.as_ref().is_none_or(|c| c.version != 37)
            || self.po.horizon != 0
            || ![P::Horizon, P::Resolution, P::ColorMode]
                .iter()
                .all(|&k| self.param_keys.contains(&(k as i32)))
        {
            return false;
        }
        match value {
            "3840_2160_100" | "3840_2160_120" => self.po.color_mode == Some(2),
            "2160_3840_24" | "2160_3840_25" | "2160_3840_30" | "2160_3840_50" | "2160_3840_60"
            | "3840_2880_24" | "3840_2880_25" | "3840_2880_30" => {
                self.po.color_mode == Some(2) || (!cut && self.po.color_mode == Some(5))
            }
            _ => false,
        }
    }

    /// Keep existing controls and add only profiles with saved record-10 marks.
    pub fn highlights(&self, m: &str) -> bool {
        use pb::{CaptureState as C, Lens};
        if conf::marks(m) && (!self.x6 || self.both && m == "VIDEO_NORMAL") {
            return true;
        }
        if self.mode.as_deref() != Some(m)
            || self.vals != self.mode
            || self.o.stitching
            || !conf::active(&self.o, m, self.x6)
        {
            return false;
        }
        match (
            self.x6,
            self.x5_usb,
            m,
            self.both,
            self.o.lens(),
            self.po.resolution,
        ) {
            (false, true, "VIDEO_PURE", true, Lens::Both, 167) => {
                self.cap == 0 || self.cap == C::PureRecording as i32
            }
            (true, false, "VIDEO_SUPER", false, Lens::Front, 418)
            | (true, false, "VIDEO_SUPER", false, Lens::Front | Lens::Rear, 24 | 48) => {
                self.o.model == "Insta360 X6"
                    && self.o.firmware == "v1.4.165"
                    && (self.cap == 0 || self.cap == C::SuperRecording as i32)
            }
            _ => false,
        }
    }

    /// Only the tested USB paths can select sensors. Other X5 transports
    /// retain their existing controls.
    pub fn sensor_controls(&self) -> bool {
        self.x6 || self.x5_usb || self.x4_usb
    }

    pub fn can_select_sensor(&self) -> bool {
        self.sensor_controls()
            && self.mode.as_deref().is_some_and(|m| {
                matches!(m, "VIDEO_NORMAL" | "PHOTO_SINGLE") && conf::active(&self.o, m, self.x6)
            })
    }

    /// A switch within the current clip requires support for this exact
    /// mode and resolution. Never use the default list for unknown inputs.
    pub fn recording_lens(&self) -> Option<pb::Lens> {
        use pb::{
            CaptureState as C,
            Lens::{Front, Rear},
        };
        let m = self.mode.as_deref()?;
        if self.x4_usb
            || self.saving_freeframe_still()
            || !self.sensor_controls()
            || self.both
            || self.vals != self.mode
            || !conf::active(&self.o, m, self.x6)
        {
            return None;
        }
        let x6_freeframe = self.x6 && m == "VIDEO_SUPER";
        if (self.x5_usb || x6_freeframe)
            && (!self.param_keys.contains(&(pb::Param::Resolution as i32))
                || self
                    .since
                    .is_none_or(|t| t.elapsed() < Duration::from_secs(3)))
        {
            return None;
        }
        let state = match m {
            "VIDEO_NORMAL" => C::Recording,
            "VIDEO_PURE" => C::PureRecording,
            "VIDEO_LOOPRECORDING" => C::LoopRecording,
            "VIDEO_SUPER" if self.x5_usb || x6_freeframe => C::SuperRecording,
            _ => return None,
        };
        if self.cap != state as i32 {
            return None;
        }
        let md = self.conf.as_ref()?.block(false)?.mode(m)?;
        let cur = |k: &str| self.cur(md, k);
        let rate = cur("record_resolution")?;
        // These profiles omit recording_switch_lens. Require a tested
        // rate and honor any explicit denial from the camera.
        let extra = x6_freeframe
            || (self.x5_usb && matches!(m, "VIDEO_PURE" | "VIDEO_LOOPRECORDING" | "VIDEO_SUPER"));
        if !self.single_rate(m, &rate, true) {
            return None;
        }
        match md.keys.iter().find(|k| k.name == "recording_switch_lens") {
            Some(key)
                if key.dep.iter().any(|k| cur(k).is_none())
                    || !key.allowed(&cur).iter().any(|v| v == "true") =>
            {
                return None;
            }
            None if !extra && !x6_freeframe => return None,
            _ => {}
        }
        match self.o.lens() {
            Rear => Some(Front),
            Front => Some(Rear),
            _ => None,
        }
    }

    /// The current value of setting `k` of mode `m` as `/CONF` spells it, if the camera reported it.
    pub fn cur(&self, m: &conf::Mode, k: &str) -> Option<String> {
        let photo = self.mode.as_deref().is_some_and(conf::photo);
        // 4K30 panoramic is wire value zero, also the protobuf default.
        if self.sensor_controls()
            && m.name == "VIDEO_NORMAL"
            && k == "record_resolution"
            && self.po.resolution == 0
            && !self.param_keys.contains(&(pb::Param::Resolution as i32))
        {
            return None;
        }
        if self.x6 && m.name == "VIDEO_NORMAL" {
            use VideoOption::*;
            match k {
                "iq_3a_mode" => {
                    return Some(
                        match self.video_option(Pro(true))? {
                            Pro(false) => "NORMAL",
                            Pro(true) => "PRO",
                            _ => return None,
                        }
                        .into(),
                    );
                }
                "iq_color_mode" => {
                    return Some(
                        match self.video_option(Normal)? {
                            Normal => "NORMAL",
                            ILog => "LOG",
                            DolbyVision => "DOLBY",
                            _ => return None,
                        }
                        .into(),
                    );
                }
                _ => {}
            }
        }
        if self.x5_usb
            && !self.both
            && m.name == "VIDEO_NORMAL"
            && self.po.resolution == 24
            && k == "is_horizon_screen"
            && self.param_keys.contains(&(pb::Param::Horizon as i32))
            && self.po.horizon == 0
        {
            return Some("false".into());
        }
        let sl = conf::slot(k)?;
        let x = conf::get(sl, &self.po, self.o.stitching, photo);
        if (self.x6 || self.x5_usb && m.name == "VIDEO_SUPER")
            && sl == conf::Slot::IsoTop
            && x == 0.0
            && m.keys.iter().any(|q| q.name == k)
        {
            return Some("0".into());
        }
        m.keys
            .iter()
            .find(|q| q.name == k)?
            .all()
            .into_iter()
            .find(|v| conf::val(sl, v).is_some_and(|y| conf::same(x, y)))
            .map(Into::into)
    }

    /// The values `/CONF` allows setting `k` of the current mode now, given the current values of those it depends on
    /// (what the screen offers); none without `/CONF`, a mode or that setting.
    pub fn allowed(&self, k: &str) -> Vec<String> {
        let md = (|| {
            self.conf
                .as_ref()?
                .block(self.both)?
                .mode(self.mode.as_ref()?)
        })();
        let Some(md) = md else { return vec![] };
        let key = md.keys.iter().find(|x| x.name == k);
        key.map_or(vec![], |x| self.choices(md, x))
    }

    /// Parameter 29 is the loop retention setting. Its meaning in other
    /// modes is unverified even though they may return the same key.
    pub fn loop_duration_available(&self) -> bool {
        use pb::{Lens::*, Param as P};
        self.sensor_controls()
            && (!self.is_x4() || self.x4_usb)
            && self.cap == 0
            && self.mode.as_deref() == Some("VIDEO_LOOPRECORDING")
            && self.mode == self.vals
            && conf::active(&self.o, "VIDEO_LOOPRECORDING", self.x6)
            && self.conf.as_ref().is_some_and(|c| {
                c.version
                    == if self.x4_usb {
                        46
                    } else if self.x6 {
                        37
                    } else {
                        71
                    }
            })
            && match (self.o.lens(), self.both) {
                (Both, true) => self.po.resolution == if self.x6 { 167 } else { 10 },
                (Front | Rear, false) => self.po.resolution == 24,
                _ => false,
            }
            && [P::Resolution, P::Duration]
                .iter()
                .all(|&p| self.param_keys.contains(&(p as i32)))
    }

    /// Apply camera-specific write restrictions to the choices advertised by /CONF.
    pub fn choices(&self, md: &conf::Mode, key: &conf::Key) -> Vec<String> {
        if !self.x6 && self.both {
            match (md.name.as_str(), key.name.as_str()) {
                // X5 1.14.21 accepts the panoramic value but changes wide-angle 4K to 1080p.
                ("VIDEO_GIMBAL", "record_resolution") => return vec![],
                // Manual Starlapse acknowledges EV changes but retains the original bias.
                ("PHOTO_STARLAPSE", "exposure_bias")
                    if self.cur(md, "exposure_program").as_deref() == Some("MANUAL") =>
                {
                    return vec![];
                }
                _ => {}
            }
        }
        // On X5 the HDR preference survives a change to a profile that
        // cannot use it. Only offer it at an explicitly reported HDR rate.
        if self.x5_usb && self.both && md.name == "VIDEO_NORMAL" && key.name == "hdr_switch" {
            let cur = |k: &str| self.cur(md, k);
            let supported = [pb::Param::Resolution, pb::Param::Hdr]
                .iter()
                .all(|&k| self.param_keys.contains(&(k as i32)))
                && cur("record_resolution").is_some_and(|rate| {
                    md.keys
                        .iter()
                        .find(|k| k.name == "hdr_support")
                        .is_some_and(|k| k.allowed(&cur).contains(&rate))
                });
            if !supported {
                return vec![];
            }
        }
        let mut values = key.allowed(&|d| self.cur(md, d)).to_vec();
        if self.is_x4() {
            // Spacing uses the separate lapse options RPC, never SetParams.
            if key.name == "lapse_time"
                && self.both
                && self.x4_active(&self.o, &md.name)
                && matches!(md.name.as_str(), "PHOTO_INTERVAL" | "VIDEO_TIMELAPSE")
            {
                return values;
            }
            if !self.x4_control(&md.name, &key.name) {
                return vec![];
            }
            values.retain(|value| match key.name.as_str() {
                "fov_type" => matches!(value.as_str(), "ULTRAWIDE" | "DEWARP"),
                "color_mode" => matches!(value.as_str(), "STANDARD" | "VIVID"),
                "raw_capture_type" => matches!(value.as_str(), "PURESHOT" | "PURESHOT_RAW"),
                "record_duration" => matches!(value.as_str(), "60" | "180"),
                "burst_capture_params" => matches!(value.as_str(), "5/1" | "15/1"),
                "accelerate_frequency" => matches!(value.as_str(), "0" | "10"),
                "video_iso_top_limit" => matches!(value.as_str(), "800" | "1600" | "3200"),
                "exposure_program" => {
                    matches!(value.as_str(), "FULL_AUTO" | "MANUAL")
                        || (md.name == "VIDEO_NORMAL" && value == "SHUTTER_PRIORITY")
                }
                "record_resolution" => {
                    let fps = if md.name == "VIDEO_SUPER" {
                        x4::freeframe_rate(value)
                    } else {
                        x4::rate(self.both, value)
                    };
                    fps.is_some_and(|fps| {
                        self.po.video_exposure.is_none_or(|e| {
                            !matches!(e.program, 2 | 3) || e.shutter * fps <= 1.000001
                        })
                    })
                }
                "exposure_shutter_speed" => {
                    conf::val(conf::Slot::Shutter, value).is_some_and(|time| {
                        time > 0.
                            && (conf::photo(&md.name)
                                || self
                                    .cur(md, "record_resolution")
                                    .and_then(|r| x4::rate(self.both, &r))
                                    .is_some_and(|fps| time * fps <= 1.000001))
                    })
                }
                _ => true,
            });
            return values;
        }
        if self.sensor_controls() && md.name == "PHOTO_INTERVAL" && key.name == "photo_resolution" {
            use pb::Param as P;
            let sizes = if self.x6 {
                ["15520_7760", "7776_3888"]
            } else {
                ["11968_5984", "5952_2976"]
            };
            if !self.both
                || self.cap != 0
                || self.mode.as_ref() != Some(&md.name)
                || self.mode != self.vals
                || self.o.lens() != pb::Lens::Both
                || self.o.stitching
                || !conf::active(&self.o, &md.name, self.x6)
                || self.o.firmware != if self.x6 { "v1.4.165" } else { "v1.14.21" }
                || self.po.format != 3
                || self.po.photo_hdr != 0
                || ![P::PhotoResolution, P::Format, P::PhotoHdr]
                    .iter()
                    .all(|&p| self.param_keys.contains(&(p as i32)))
                || !sizes.iter().all(|v| values.iter().any(|x| x == v))
                || !self
                    .cur(md, &key.name)
                    .is_some_and(|x| sizes.contains(&x.as_str()))
            {
                return vec![];
            }
            values.retain(|v| sizes.contains(&v.as_str()));
        }
        if (self.x6 || self.x5_usb)
            && md.name == "VIDEO_SUPER"
            && matches!(
                key.name.as_str(),
                "white_balance"
                    | "exposure_bias"
                    | "video_iso_top_limit"
                    | "exposure_program"
                    | "exposure_iso"
                    | "exposure_shutter_speed"
            )
        {
            if !self.freeframe_exposure_controls() {
                return vec![];
            }
            let program = self.po.video_exposure.map(|e| e.program);
            let priority = self.po.resolution == 24 && matches!(program, Some(1 | 2));
            let has = |k: pb::Param| self.param_keys.contains(&(k as i32));
            if key.name == "video_iso_top_limit"
                && !values.is_empty()
                && !values.iter().any(|v| v == "0")
            {
                values.insert(0, "0".into());
            }
            values.retain(|v| match key.name.as_str() {
                "white_balance" => {
                    has(pb::Param::WhiteBalance)
                        && (priority || matches!(program, Some(0 | 3)))
                        && link::x6::freeframe_wb(self.po.white_balance)
                        && v.parse().is_ok_and(link::x6::freeframe_wb)
                }
                "exposure_bias" => {
                    has(pb::Param::Ev)
                        && (priority || program == Some(0))
                        && link::x6::freeframe_ev(self.po.ev)
                        && v.parse::<f64>().is_ok_and(|n| {
                            let tenths = (10. * n).round() as i32;
                            n == f64::from(tenths) / 10. && link::x6::freeframe_ev(tenths)
                        })
                }
                "video_iso_top_limit" => {
                    has(pb::Param::IsoMax)
                        && program == Some(0)
                        && link::x6::freeframe_iso_limit(self.po.iso_max)
                        && v.parse().is_ok_and(link::x6::freeframe_iso_limit)
                }
                "exposure_iso" => {
                    matches!(program, Some(1 | 3)) && v.parse().is_ok_and(link::x6::freeframe_iso)
                }
                "exposure_shutter_speed" => {
                    matches!(program, Some(2 | 3))
                        && conf::val(conf::Slot::Shutter, v)
                            .is_some_and(|seconds| self.shutter_fits(seconds))
                }
                _ => {
                    matches!(
                        v.as_str(),
                        "AUTO" | "ISO_PRIORITY" | "SHUTTER_PRIORITY" | "MANUAL"
                    ) || (self.x5_usb && v == "FULL_AUTO")
                }
            });
            return values;
        }
        if self.x5_usb && !self.both && md.name == "VIDEO_NORMAL" && self.po.resolution == 24 {
            let program = self.po.video_exposure.map(|e| e.program);
            match key.name.as_str() {
                "fov_type" => values.retain(|v| {
                    matches!(v.as_str(), "MEGA_VIEW" | "ULTRAWIDE" | "LINEAR" | "DEWARP")
                }),
                "exposure_iso" if !matches!(program, Some(1 | 3)) => values.clear(),
                "exposure_shutter_speed" if !matches!(program, Some(2 | 3)) => values.clear(),
                _ => {}
            }
        }
        if (self.x6 && conf::x6_control(self.both, &md.name, &key.name))
            || (self.x5_usb && md.name == "VIDEO_LOOPRECORDING" && key.name == "record_duration")
        {
            if md.name == "VIDEO_NORMAL"
                && matches!(
                    key.name.as_str(),
                    "exposure_program"
                        | "exposure_iso"
                        | "exposure_shutter_speed"
                        | "white_balance"
                )
                && ((!self.both
                    && self.video_option(VideoOption::Pro(true)) != Some(VideoOption::Pro(true)))
                    || self.po.exposure_control == Some(1))
            {
                return vec![];
            }
            let program = || self.cur(md, "exposure_program");
            match key.name.as_str() {
                "fov_type" if md.name == "VIDEO_SUPER" => {
                    if self
                        .cur(md, "record_resolution")
                        .is_some_and(|rate| self.freeframe_profile(&rate))
                    {
                        values.retain(|v| {
                            matches!(
                                v.as_str(),
                                "MAX_VIEW"
                                    | "ACTION_VIEW"
                                    | "ULTRAWIDE"
                                    | "MEGA_VIEW"
                                    | "DEWARP"
                                    | "LINEAR"
                            )
                        });
                    } else {
                        values.clear();
                    }
                }
                "record_duration" => {
                    values.retain(|v| {
                        matches!(
                            v.as_str(),
                            "0" | "60" | "180" | "300" | "600" | "900" | "1200" | "1500" | "1800"
                        )
                    });
                    if !self.loop_duration_available()
                        || !values.contains(&self.po.duration.to_string())
                    {
                        values.clear();
                    }
                }
                "hdr_photo_mode" if !self.both => {
                    values.retain(|v| matches!(v.as_str(), "OFF" | "ON"))
                }
                "record_resolution" if !self.both => {
                    // Allow reversible changes only when the original rate is also supported.
                    let tested = |v: &str| self.single_rate(&md.name, v, false);
                    if self
                        .cur(md, "record_resolution")
                        .as_deref()
                        .is_some_and(tested)
                    {
                        values.retain(|v| tested(v))
                    } else {
                        values.clear()
                    }
                }
                "record_resolution" if md.name == "VIDEO_SLOW_MOTION" => {
                    let tested =
                        |s: &str| matches!(s, "3840_1920_100" | "3840_1920_120" | "3840_1920_200");
                    if self
                        .cur(md, "record_resolution")
                        .as_deref()
                        .is_some_and(tested)
                    {
                        values.retain(|v| tested(v))
                    } else {
                        values.clear()
                    }
                }
                "record_resolution" => {
                    let tested = |v: &str| {
                        matches!(
                            v,
                            "7680_3840_24"
                                | "7680_3840_25"
                                | "7680_3840_30"
                                | "7680_3840_50"
                                | "3840_1920_24"
                                | "3840_1920_25"
                                | "3840_1920_30"
                                | "3840_1920_48"
                                | "3840_1920_50"
                                | "3840_1920_60"
                        )
                    };
                    if self
                        .cur(md, "record_resolution")
                        .as_deref()
                        .is_some_and(tested)
                    {
                        values.retain(|v| tested(v));
                    } else {
                        values.clear();
                    }
                }
                "exposure_program" => values.retain(|v| {
                    matches!(
                        v.as_str(),
                        "AUTO" | "MANUAL" | "ISO_PRIORITY" | "SHUTTER_PRIORITY"
                    )
                }),
                "exposure_iso"
                    if !matches!(program().as_deref(), Some("MANUAL" | "ISO_PRIORITY")) =>
                {
                    values.clear()
                }
                "exposure_shutter_speed"
                    if !matches!(program().as_deref(), Some("MANUAL" | "SHUTTER_PRIORITY")) =>
                {
                    values.clear()
                }
                "exposure_bias" if program().as_deref() == Some("MANUAL") => values.clear(),
                "video_iso_top_limit"
                    if matches!(program().as_deref(), Some("MANUAL" | "ISO_PRIORITY")) =>
                {
                    values.clear()
                }
                // The camera returns zero for the default limit and accepts it on restore.
                "video_iso_top_limit" if !values.is_empty() && !values.iter().any(|v| v == "0") => {
                    values.insert(0, "0".into())
                }
                _ => {}
            }
        }
        values
    }
}

/// Capture states with a running clip (`camera::rec`'s video states plus the timelapse ones): the shutter stops them.
pub fn running(s: i32) -> bool {
    use pb::CaptureState as C;
    !matches!(
        C::try_from(s).unwrap_or(C::Idle),
        C::Idle
            | C::TakingPhoto
            | C::TakingHdrPhoto
            | C::SelfTimer
            | C::ApplyingSettings
            | C::TakingBurst
            | C::TakingNightPhoto
            | C::TakingPano
            | C::TakingHdrPano
            | C::PreRecording
            | C::PreRecordingStopped
    )
}

/// The worker's thread: commands go in through `tx` (a session first, [`Cmd::Cam`]), its state comes out of `rx` after
/// each command and status poll, with the session it belongs to. Dropping it ends the thread (the preview stopped).
pub struct Worker {
    pub tx: Sender<Cmd>,
    pub rx: Receiver<(u32, St)>,
    th: Option<JoinHandle<()>>,
}

impl Worker {
    /// `wake`: a report arrived.
    pub fn spawn(wake: impl Fn() + Send + 'static) -> Worker {
        let (tx, crx) = mpsc::channel();
        let (utx, rx) = mpsc::channel();
        let w = W {
            cam: None,
            sid: 0,
            st: St::default(),
            up: utx,
            wake: Box::new(wake),
            bad: false,
            retry: None,
            tees: Tees::default(),
        };
        let th = thread::Builder::new()
            .name("x5-capture".into())
            .spawn(move || w.run(crx))
            .expect("capture thread");
        Worker {
            tx,
            rx,
            th: Some(th),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Quit);
        if let Some(t) = self.th.take() {
            let _ = t.join();
        }
    }
}

struct W {
    cam: Option<Camera>,
    /// the session `cam` belongs to: its reports carry it
    sid: u32,
    st: St,
    up: Sender<(u32, St)>,
    wake: Box<dyn Fn() + Send>,
    /// the session's `/CONF` did not parse: not fetched again in it
    bad: bool,
    /// a load failed: the poll's next try not before then
    retry: Option<Instant>,
    /// copies of every report ([`Cmd::Tee`])
    tees: Tees<(u32, St)>,
}

impl W {
    /// The report, to the tees too.
    fn send(&mut self) {
        let r = (self.sid, self.st.clone());
        self.tees.send(&r);
        let _ = self.up.send(r);
        (self.wake)()
    }

    fn note(&mut self, s: impl Into<String>, err: bool) {
        let s = s.into();
        if err {
            eprintln!("x5desk: capture: {s}");
        }
        self.st.note = Some((s, err));
    }

    fn run(mut self, rx: Receiver<Cmd>) {
        // the status every T on its own clock: a camera sending notifications all along still gets polled
        let mut next = Instant::now() + T;
        loop {
            let now = Instant::now();
            if let Some(timer) = self.st.stop_timer
                && timer.due <= now
            {
                self.finish_timed(timer);
                self.send();
                continue;
            }
            let wake = self.st.stop_timer.map_or(next, |timer| next.min(timer.due));
            match rx.recv_timeout(wake.saturating_duration_since(now)) {
                Ok(Cmd::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(c) => {
                    self.cmd(c);
                    if self.st.sensor_controls() || self.st.stop_timer.is_some() {
                        next = next.min(Instant::now() + Duration::from_secs(3));
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if self
                        .st
                        .stop_timer
                        .is_some_and(|timer| timer.due <= Instant::now())
                    {
                        continue;
                    }
                    self.status();
                    next = Instant::now()
                        + if self.st.sensor_controls() || self.st.stop_timer.is_some() {
                            Duration::from_secs(3)
                        } else {
                            T
                        };
                }
            }
            self.send();
        }
        if let (Some(c), true) = (&self.cam, self.st.live) {
            let _ = c.live_stop().wait();
        }
    }

    fn cmd(&mut self, c: Cmd) {
        match c {
            // the session it has, or an older one (sent before a later session's `Cam` came)
            Cmd::Follow(s, _) if s <= self.sid => {}
            Cmd::Cam(s, c) | Cmd::Follow(s, c) => {
                (self.bad, self.retry) = (false, None);
                let x6 = c.as_ref().is_some_and(Camera::is_x6);
                let (on, out) = (c.is_some(), self.st.out.take());
                (self.sid, self.cam, self.st) = (
                    s,
                    c,
                    St {
                        on,
                        x6,
                        out,
                        ..Default::default()
                    },
                );
                self.load()
            }
            Cmd::Ask { n, c, seen } => {
                let o = self.ask(*c, seen);
                self.st.out = Some((n, o))
            }
            // the report after every command reaches it first
            Cmd::Tee(t) => self.tees.add(t),
            c => drop(self.act(c)),
        }
    }

    /// An asked command, refused when the camera is not as the caller saw it when it checked it (another mode, lens
    /// or sub-mode since).
    fn ask(&mut self, c: Cmd, seen: Option<Seen>) -> Out {
        if self.cam.is_none() {
            return Out::No("no camera session".into());
        }
        if let Some(w) = seen
            && Seen::of(&self.st).as_ref() != Some(&w)
        {
            let now = self.st.mode.as_deref().unwrap_or("a mode not known");
            return Out::No(match self.st.mode.as_ref() == Some(&w.mode) {
                true => format!("the camera's lens or sub-mode changed in {now}: check again"),
                false => format!("the camera is in {now} now, not {mode}", mode = w.mode),
            });
        }
        match c {
            Cmd::Cam(..)
            | Cmd::Follow(..)
            | Cmd::Tee(_)
            | Cmd::Ask { .. }
            | Cmd::Note(_)
            | Cmd::Quit => Out::No("not a command to ask for".into()),
            c => self.act(c),
        }
    }

    /// A command on the session, and what it came to; a failure noted (the screen shows it).
    fn act(&mut self, c: Cmd) -> Out {
        let Some(cam) = self.cam.clone() else {
            return Out::No("no camera session".into());
        };
        let sent = Out::Sent(None);
        let r: link::Result<Out> = match c {
            Cmd::Live(true) => self.live(&cam).map(|_| sent),
            Cmd::Live(false) => cam.live_stop().wait().map(|_| {
                self.st.live = false;
                sent
            }),
            Cmd::Mode(m) => self.mode(&cam, &m),
            Cmd::Lens(sid, target) | Cmd::RecordingLens(sid, _, target) => {
                let result = if let Cmd::RecordingLens(_, state, _) = c {
                    let since = self.st.since;
                    let result = self.recording_lens(&cam, sid, state, target);
                    if result.is_err() {
                        self.load()
                    }
                    if matches!(result, Ok(Out::Sent(_))) {
                        // Keep sub-second highlight timing through the profile refresh.
                        self.st.since = since;
                    }
                    result
                } else {
                    self.lens(&cam, sid, target)
                };
                self.st.lens_revision = self.st.lens_revision.wrapping_add(1);
                if let Ok(Out::No(why)) = &result {
                    self.note(why.clone(), true)
                }
                result
            }
            Cmd::LapseSpacing(sid, mode, before, ms) => self.spacing(&cam, sid, mode, before, ms),
            Cmd::VideoOption(sid, lens, before, target) => {
                self.video_option(&cam, sid, lens, before, target)
            }
            Cmd::Set(k, v) => self.set(&cam, &k, &v),
            Cmd::Preset(sid, before, values) => self.preset(&cam, sid, before, values),
            Cmd::Shoot => self.shoot(&cam),
            Cmd::VideoPhoto(sid, lens, started) => self.video_photo(&cam, sid, lens, started),
            Cmd::Start => self.rec(&cam, true, None),
            Cmd::StartTimed(sid, mode, secs) => self.start_timed(&cam, sid, mode, secs),
            Cmd::Stop => self.rec(&cam, false, None),
            Cmd::Mark => {
                let ms = self.st.since.map_or(0, |t| t.elapsed().as_millis() as u64);
                cam.highlight(ms).wait().map(|_| {
                    // Firmware chooses the saved frame, even when we send a timestamp.
                    self.note("highlight request accepted", false);
                    sent
                })
            }
            Cmd::Note(n) => {
                self.on(n);
                Ok(sent)
            }
            Cmd::Cam(..) | Cmd::Follow(..) | Cmd::Tee(_) | Cmd::Ask { .. } | Cmd::Quit => Ok(sent),
        };
        r.unwrap_or_else(|e| {
            self.note(format!("{e}"), true);
            Out::Failed(e.to_string())
        })
    }

    /// The camera's capture state read before a command (a stale one would let a change in under a recording): the
    /// state, or the refusal's words when it cannot be read (nothing sent).
    fn status_first(&mut self, c: &Camera) -> Result<pb::CaptureStatus, Out> {
        c.capture_status().wait().map_err(|e| {
            let n = format!("the camera's capture state could not be read ({e}): nothing sent");
            self.note(n.clone(), true);
            Out::No(n)
        })
    }

    /// The refusal's words when the camera captures (its state read first, [`W::status_first`]).
    fn idle(&mut self, c: &Camera, what: &str) -> link::Result<Option<Out>> {
        let x = match self.status_first(c) {
            Ok(x) => x,
            Err(no) => return Ok(Some(no)),
        };
        self.cap(x.state, x.elapsed as u64);
        Ok(
            (running(x.state) || (c.is_x6() || self.st.x5_usb) && x.state != 0).then(|| {
                let n = format!("the camera captures: no {what} until it stops");
                self.note(n.clone(), true);
                Out::No(n)
            }),
        )
    }

    /// Preserve the preview and the recording. Send exactly one selection,
    /// then check both lens indicators and the advancing capture clock.
    fn recording_lens(
        &mut self,
        c: &Camera,
        sid: u32,
        state: i32,
        target: pb::Lens,
    ) -> link::Result<Out> {
        let valid = |s: &St| s.cap == state && s.recording_lens() == Some(target);
        let refuse = || Out::No("Check the current recording mode and lens.".into());
        if !self.st.sensor_controls() || self.sid != sid || !valid(&self.st) {
            return Ok(refuse());
        }
        let original = self.st.o.lens;
        self.load();
        if !valid(&self.st) || c.active_sensor().wait()?.device != original {
            return Ok(refuse());
        }
        let before = c.capture_status().wait()?;
        if before.state != state || self.st.x5_usb && before.elapsed < 3 {
            self.load();
            return Ok(refuse());
        }
        let sent = c.set_active_sensor(target).wait();
        if !matches!(sent, Ok(()) | Err(link::Error::Timeout)) {
            sent?;
        }
        for _ in 0..3 {
            thread::sleep(Duration::from_millis(250));
            let o = c
                .settings(&[
                    pb::Setting::Lens,
                    pb::Setting::VideoMode,
                    pb::Setting::PhotoMode,
                ])
                .wait()?;
            let now = c.capture_status().wait()?;
            if now.state != state
                || now.elapsed < before.elapsed
                || !self
                    .st
                    .mode
                    .as_deref()
                    .is_some_and(|m| conf::active(&o, m, self.st.x6))
            {
                break;
            }
            self.cap(now.state, now.elapsed as u64);
            if o.lens() == target && c.active_sensor().wait()?.device == o.lens {
                self.st.o.lens = o.lens;
                self.note(format!("Recording with the {target:?} lens"), false);
                return Ok(Out::Sent(None));
            }
        }
        self.load();
        Ok(Out::No(
            "Camera did not confirm the lens change during recording.".into(),
        ))
    }

    /// Sensor selection is independent of the ordinary settings write.
    /// Switching between sphere and single-lens streams requires a new decoder.
    fn lens(&mut self, c: &Camera, sid: u32, target: pb::Lens) -> link::Result<Out> {
        use pb::Lens::{Both, Front, Rear};
        if !self.st.can_select_sensor()
            || sid != self.sid
            || self.st.live
            || !matches!(target, Front | Rear | Both)
        {
            return Ok(Out::No("Lens change unavailable in this session".into()));
        }
        let mode = self.st.mode.clone().unwrap_or_default();
        if !matches!(mode.as_str(), "PHOTO_SINGLE" | "VIDEO_NORMAL") {
            return Ok(Out::No(
                "Select Photo or Video before changing lenses".into(),
            ));
        }
        let previous = self.st.o.lens;
        self.load();
        if !self.st.can_select_sensor()
            || self.st.cap != 0
            || self.st.o.lens != previous
            || !conf::active(&self.st.o, &mode, self.st.x6)
            || self.st.vals != self.st.mode
            || c.active_sensor().wait()?.device != previous
        {
            return Ok(Out::No("Check the current lens and mode".into()));
        }
        if previous == target as i32 {
            return Ok(Out::Sent(None));
        }
        // The preview pipeline can still be draining after STOP_PREVIEW.
        if self.st.cal.is_some() {
            thread::sleep(Duration::from_millis(650));
        }
        for step in 0..2 {
            if let Some(no) = self.idle(c, "lens change")? {
                return Ok(no);
            }
            self.st.cal = None;
            self.st.params = None;
            let sent = c.set_active_sensor(target).wait();
            let acknowledged = sent.is_ok();
            if !matches!(sent, Ok(()) | Err(link::Error::Timeout)) {
                self.load();
                sent?;
            }
            let mut confirmed = false;
            for attempt in 0..3 {
                thread::sleep(Duration::from_millis(950));
                self.load();
                let s = &self.st;
                if s.can_select_sensor()
                    && s.cap == 0
                    && s.vals.as_deref() == Some(&mode)
                    && conf::active(&s.o, &mode, s.x6)
                    && c.active_sensor().wait().is_ok_and(|a| a.device == s.o.lens)
                {
                    if s.o.lens() == target {
                        self.note(format!("Active lens: {target:?}"), false);
                        return Ok(Out::Sent(None));
                    }
                    // Leaving 360 can restore the previous single sensor.
                    // A second selection is allowed only after a fresh, idle
                    // read of both indicators. Wait out unchanged readings.
                    if step == 0
                        && ((previous == Both as i32 && matches!(s.o.lens(), Front | Rear))
                            || (attempt == 2 && s.o.lens == previous && acknowledged))
                    {
                        confirmed = true;
                        break;
                    }
                }
            }
            if !confirmed {
                break;
            }
        }
        let why = "Camera did not confirm the requested lens. Check the current lens and mode.";
        Ok(Out::No(why.into()))
    }

    /// Switches to mode `m`, not while the camera captures (its stop would then take the new mode's way); the mode's
    /// values then.
    fn mode(&mut self, c: &Camera, m: &str) -> link::Result<Out> {
        let Some(s) = conf::sub(m) else {
            return Ok(Out::No(format!("{m}: no mode the camera has")));
        };
        if let Some(no) = self.idle(c, "mode change")? {
            return Ok(no);
        }
        let both = self.st.both;
        let x4 = self.st.is_x4();
        if x4
            && (!self.st.x4_mode(m)
                || c.settings(&[pb::Setting::Lens]).wait()?.lens != self.st.o.lens
                || c.active_sensor().wait()?.device != self.st.o.lens)
        {
            return Ok(Out::No("Check X4 firmware, mode and lens".into()));
        }
        let single_x5 = self.st.x5_usb && !both;
        let lens = self.st.o.lens;
        if c.is_x6() || single_x5 {
            use pb::Setting::*;
            let o = c.settings(&[Lens, PhotoMode, VideoMode]).wait()?;
            if o.lens != self.st.o.lens
                || !self
                    .st
                    .mode
                    .as_deref()
                    .is_some_and(|cur| conf::active(&o, cur, self.st.x6))
                || if single_x5 {
                    !conf::X5_SINGLE.contains(&m) || c.active_sensor().wait()?.device != lens
                } else {
                    conf::x6_lens(both, m).is_none()
                }
            {
                self.load();
                return Ok(Out::No("Check the lens and mode before switching".into()));
            }
        }
        c.set_mode(s).wait()?;
        let sent = Instant::now();
        self.load();
        if c.is_x6() || single_x5 || x4 {
            for attempt in 0..2 {
                if attempt != 0 {
                    std::thread::sleep(Duration::from_millis(500));
                    self.load();
                }
                if self.st.mode.as_deref() == Some(m)
                    && self.st.cap_at.is_some_and(|t| t >= sent)
                    && self.st.both == both
                    && (if x4 {
                        self.st.x4_active(&self.st.o, m)
                            && self.st.o.lens == lens
                            && c.active_sensor().wait()?.device == lens
                    } else {
                        conf::active(&self.st.o, m, self.st.x6)
                    })
                    && (!single_x5
                        || self.st.x5_usb
                            && self.st.o.lens == lens
                            && c.active_sensor().wait()?.device == lens)
                    && (self.st.vals == self.st.mode || conf::func(m).is_none())
                {
                    return Ok(Out::Sent(None));
                }
            }
            let why = format!(
                "Camera did not confirm the switch to {}. Check the active lens and mode.",
                conf::label(m)
            );
            self.note(why.clone(), true);
            return Ok(Out::No(why));
        }
        Ok(Out::Sent(None))
    }

    /// The mode, its values and the status; `/CONF` once per session.
    fn load(&mut self) {
        let Some(c) = self.cam.clone() else { return };
        self.st.x5_usb = false;
        self.st.x4_usb = false;
        self.st.vals = None;
        self.st.lapse = None;
        self.st.video_times.clear();
        self.st.photo_counts.clear();
        let mut read = || {
            use pb::Setting::*;
            let mut keys = vec![
                PhotoMode, VideoMode, Lens, Battery, Storage, VideoLeft, PhotosLeft, Stitching,
                Temp,
            ];
            if c.is_x6() {
                keys.extend([Storages, Model, Firmware]);
            }
            if c.is_x5_usb() {
                keys.extend([Model, Firmware]);
            }
            let o = c.settings(&keys).wait()?;
            let s = &mut self.st;
            s.both = if s.x6 {
                o.lens() == pb::Lens::Both
            } else {
                !matches!(o.lens(), pb::Lens::Front | pb::Lens::Rear)
            };
            let previous_mode = s.mode.take();
            s.mode = conf::current_for(&o, s.x6);
            s.o = o;
            // a camera already recording: the elapsed time and highlight marks count from its capture time (s)
            let x = c.capture_status().wait()?;
            let same_run = previous_mode == s.mode && s.cap == x.state;
            if !same_run {
                s.freeframe_still = None;
                s.x4_still_restore = None;
                s.stop_timer = None;
            }
            // Interval field 2 cycles between shots. Preserve the desktop clock
            // on refresh, even if the camera reports a smaller value.
            if x.state == pb::CaptureState::IntervalPhotos as i32 && (s.x6 || c.is_x5_usb()) {
                if !same_run || s.since.is_none() {
                    s.since = Some(Instant::now());
                }
            } else {
                s.since = running(x.state)
                    .then(|| Instant::now() - Duration::from_secs(x.elapsed as u64));
            }
            (s.cap, s.cap_at) = (x.state, Some(Instant::now()));
            if s.conf.is_none() && !self.bad {
                let (v, b) = c.conf().wait()?;
                match Conf::parse(v, &b) {
                    Ok(x) => s.conf = Some(Arc::new(x)),
                    Err(e) => {
                        self.bad = true;
                        self.note(e, true)
                    }
                }
            }
            self.values(&c)
        };
        // Retry a timed-out snapshot as a unit. A late profile reply must not be
        // combined with the previous mode, and no shutter or write is replayed.
        let r = match read() {
            Err(link::Error::Timeout) if c.is_x6() => read(),
            result => result,
        };
        // a session closed meanwhile (its release, a lost link the session reports) is no failure of the camera's
        match r {
            Ok(()) | Err(link::Error::Closed) => {}
            Err(e) => self.note(format!("camera state: {e}"), true),
        }
    }

    const PHOTO_SIZE_KEYS: [pb::Param; 3] = [
        pb::Param::PhotoResolution,
        pb::Param::Format,
        pb::Param::PhotoHdr,
    ];

    /// The current mode's parameters and remaining capacity.
    fn values(&mut self, c: &Camera) -> link::Result<()> {
        let s = &mut self.st;
        let (Some(m), Some(cf)) = (&s.mode, &s.conf) else {
            return Ok(());
        };
        s.x4_usb = c.is_x5_usb()
            && s.o.model == "Insta360 X4"
            && s.o.firmware == "v1.9.21"
            && !s.o.stitching
            && cf.version == 46
            && cf.block(true).is_some_and(|b| b.name == "Sphere586")
            && cf.block(false).is_some_and(|b| b.name == "Fisheyes586");
        let Some(fm) = conf::func(m) else {
            return Ok(());
        };
        s.x5_usb = c.is_x5_usb()
            && s.o.model == "Insta360 X5"
            && s.o.firmware == "v1.14.21"
            && cf.version == 71
            && !s.o.stitching;
        let p = conf::photo(m);
        let mut ts = vec![pb::Param::TimeLeft];
        if let Some(md) = cf.block(s.both).and_then(|b| b.mode(m)) {
            for k in &md.keys {
                for &t in conf::slot(&k.name).map_or(&[][..], |x| conf::types(x, p)) {
                    if !ts.contains(&t) {
                        ts.push(t)
                    }
                }
            }
        }
        if s.x4_usb
            && (p
                || !s.both
                    && matches!(
                        m.as_str(),
                        "VIDEO_NORMAL" | "VIDEO_LOOPRECORDING" | "VIDEO_SUPER"
                    ))
            && !ts.contains(&pb::Param::Format)
        {
            ts.push(pb::Param::Format);
        }
        if s.x5_usb && !s.both && m == "VIDEO_NORMAL" && !ts.contains(&pb::Param::Horizon) {
            ts.push(pb::Param::Horizon);
        }
        if m == "VIDEO_GIMBAL" && s.sensor_controls() {
            use pb::Param::*;
            for k in [Resolution, ViewAngle, Zoom, Fov, Horizon] {
                if !ts.contains(&k) {
                    ts.push(k);
                }
            }
        }
        if s.sensor_controls() && m == "PHOTO_INTERVAL" {
            use pb::Param::*;
            for k in [PhotoResolution, Format, PhotoHdr] {
                if !ts.contains(&k) {
                    ts.push(k);
                }
            }
        }
        if s.x6 && m == "VIDEO_SUPER" {
            for k in [
                pb::Param::ExposureControl,
                pb::Param::Horizon,
                pb::Param::ColorMode,
            ] {
                if !ts.contains(&k) {
                    ts.push(k);
                }
            }
        }
        if s.x6 && m == "VIDEO_NORMAL" {
            for k in [
                pb::Param::Sharpness,
                pb::Param::Hdr,
                pb::Param::ViewAngle,
                pb::Param::Zoom,
                pb::Param::ExposureControl,
                pb::Param::DarkEis,
                pb::Param::ColorMode,
                pb::Param::Horizon,
            ] {
                if !ts.contains(&k) {
                    ts.push(k)
                }
            }
        }
        let response = if let Some(profile) = s.capacity_profile(false) {
            let (r, times) = link::x6::profile_video_params(c, &ts, profile)?;
            s.video_times = times;
            r
        } else if let Some(profile) = s.capacity_profile(true) {
            for k in Self::PHOTO_SIZE_KEYS {
                if !ts.contains(&k) {
                    ts.push(k);
                }
            }
            let (r, counts) = link::x6::photo_params(c, &ts, profile)?;
            if Self::PHOTO_SIZE_KEYS
                .iter()
                .all(|k| r.keys.contains(&(*k as i32)))
            {
                s.photo_counts = counts;
            }
            r
        } else {
            c.params(&ts, fm).wait()?
        };
        s.param_keys = response.keys;
        s.po = if s.sensor_controls() {
            response.params.ok_or(link::Error::Desync)?
        } else {
            response.params.unwrap_or_default()
        };
        if s.sensor_controls()
            && s.both
            && s.cap == 0
            && matches!(m.as_str(), "VIDEO_TIMELAPSE" | "PHOTO_INTERVAL")
            && let Shot::Lapse(mode) = conf::shot(m)
        {
            s.lapse = c
                .call::<pb::ReadLapseReply>(
                    code::READ_LAPSE,
                    &pb::ReadLapse { mode: mode as i32 },
                    T,
                )
                .wait()
                .ok()
                .and_then(|r| r.options);
        }
        s.vals = Some(m.clone());
        Ok(())
    }

    /// Battery, storage, remaining time and temperature (every 10 s without anything else to do); the clock again
    /// while the preview runs.
    fn status(&mut self) {
        let Some(c) = self.cam.clone() else { return };
        match self.st.live.then(|| self.sync(&c)) {
            Some(Err(link::Error::Closed)) | Some(Ok(())) | None => {}
            Some(Err(e)) => self.note(format!("camera clock: {e}"), true),
        }
        use pb::Setting::*;
        let mut ts = vec![Battery, Storage, VideoLeft, PhotosLeft, Temp];
        if c.is_x6() {
            ts.extend([Storages, PhotoMode, VideoMode, Lens]);
            self.st.video_times.clear();
            self.st.photo_counts.clear();
        }
        let mut same_profile = false;
        if let Ok(o) = c.settings(&ts).wait() {
            let x = &mut self.st.o;
            same_profile =
                (o.photo_mode, o.video_mode, o.lens) == (x.photo_mode, x.video_mode, x.lens);
            x.battery = o.battery.or(x.battery.take());
            x.storage = if c.is_x6() {
                o.storage
            } else {
                o.storage.or(x.storage.take())
            };
            if c.is_x6() {
                x.storages = o.storages;
            }
            (x.video_left, x.photos_left, x.temp) = (o.video_left, o.photos_left, o.temp);
        }
        // the capture state too (a notification of it can be missed), and the mode's values while a load failed
        if let Ok(x) = c.capture_status().wait() {
            self.cap(x.state, x.elapsed as u64)
        }
        // Refresh only estimates, never silently combine a changed rate or
        // color profile with the previous settings snapshot.
        let s = &mut self.st;
        if same_profile
            && let Some(profile) = s.capacity_profile(false)
            && s.mode == s.vals
            && let Ok((reply, times)) = link::x6::profile_video_params(
                &c,
                &[
                    pb::Param::Resolution,
                    pb::Param::ColorMode,
                    pb::Param::TimeLeft,
                ],
                profile,
            )
            && reply.keys.contains(&(pb::Param::Resolution as i32))
            && let Some(p) = reply.params
            && p.resolution == s.po.resolution
            && p.color_mode == s.po.color_mode
        {
            s.video_times = times;
            s.po.time_left = p.time_left;
        }
        if same_profile
            && let Some(profile) = s.capacity_profile(true)
            && s.mode == s.vals
            && let Ok((reply, counts)) = link::x6::photo_params(&c, &Self::PHOTO_SIZE_KEYS, profile)
            && Self::PHOTO_SIZE_KEYS
                .iter()
                .all(|k| reply.keys.contains(&(*k as i32)))
            && let Some(p) = reply.params
            && (p.photo_resolution, p.format, p.photo_hdr)
                == (s.po.photo_resolution, s.po.format, s.po.photo_hdr)
        {
            s.photo_counts = counts;
        }
        // a failed load tried again at most once a minute (a /CONF that did not parse not fetched again)
        let m = self.st.mode.as_deref();
        let due = self.retry.is_none_or(|t| Instant::now() >= t);
        if due
            && (self.st.conf.is_none() && !self.bad
                || m.is_some_and(|m| conf::func(m).is_some()) && self.st.vals != self.st.mode)
        {
            self.load();
            self.retry =
                (self.st.vals != self.st.mode).then(|| Instant::now() + Duration::from_secs(60));
        }
    }

    /// The live calibration (`calib_v6`, else `calib_v3`, else the v1 string `calib`), the camera clock against this
    /// computer's (the fastest of 5 `media_clock` round trips), then the preview.
    fn live(&mut self, c: &Camera) -> link::Result<()> {
        use pb::Setting::*;
        let o = c.settings(&[CalibV6, CalibV3, Calib]).wait()?;
        self.st.cal = [(o.calib_v6, "v6"), (o.calib_v3, "v3"), (o.calib, "v1")]
            .into_iter()
            .find(|x| !x.0.is_empty());
        if self.st.cal.is_none() {
            self.note("the camera reported no lens calibration", true);
        }
        self.sync(c)?;
        // the camera announces the stream's size and crop in 8234 right after
        // After a sensor change a delayed preview acknowledgement can leave
        // the stream running. Stop that stream before one fresh start.
        match c.live_start().wait() {
            // Video can reject the first preview start with 500 during the
            // sensor transition. Only repeat preview, never the lens change.
            Err(link::Error::Status(500, _))
                if c.is_x6() && (self.st.lens_revision > 0 || !self.st.both) =>
            {
                thread::sleep(Duration::from_millis(1800));
                c.live_start().wait()?;
            }
            Err(link::Error::Timeout)
                if c.is_x6() && (self.st.lens_revision > 0 || !self.st.both) =>
            {
                c.live_stop().wait()?;
                thread::sleep(Duration::from_millis(500));
                c.live_start().wait()?;
            }
            r => r?,
        }
        self.st.live = true;
        self.send();
        Ok(())
    }

    /// The camera clock against this computer's: 5 `media_clock` round trips (ms since the camera booted, the stream's
    /// clock). X6 clock shifts need a fresh estimate. Keep the fastest historical sample on X5.
    fn sync(&mut self, c: &Camera) -> link::Result<()> {
        let mut best = if c.is_x6() { None } else { self.st.off };
        for _ in 0..5 {
            let t0 = mono();
            let m = c.settings(&[pb::Setting::MediaClock]).wait()?.media_clock;
            let t1 = mono();
            let rtt = (t1 - t0) as f64 * 1e-6;
            if m > 0 && best.is_none_or(|b| rtt < b.1) {
                best = Some((((t0 + t1) / 2) as i64 - m * 1_000_000, rtt));
            }
        }
        self.st.off = best;
        Ok(())
    }

    fn spacing(
        &mut self,
        c: &Camera,
        sid: u32,
        mode: pb::LapseMode,
        before: u32,
        ms: u32,
    ) -> link::Result<Out> {
        let valid = |s: &St| {
            s.mode
                .as_deref()
                .is_some_and(|m| conf::shot(m) == Shot::Lapse(mode))
                && s.spacing().contains(&ms)
                && s.lapse.is_some_and(|o| o.interval_ms == before)
        };
        if !self.st.sensor_controls() || self.sid != sid || ms == before || !valid(&self.st) {
            return Ok(Out::No("Timelapse interval unavailable".into()));
        }
        self.load();
        if !valid(&self.st) {
            return Ok(Out::No("Timelapse settings changed".into()));
        }
        if let Some(no) = self.idle(c, "timelapse interval change")? {
            return Ok(no);
        }
        let options = pb::LapseOptions {
            interval_ms: ms,
            ..Default::default()
        };
        let q = pb::WriteLapse {
            mode: mode as i32,
            options: Some(options),
        };
        let sent = c
            .call::<pb::WriteLapseReply>(code::WRITE_LAPSE, &q, T)
            .wait();
        thread::sleep(Duration::from_millis(600));
        self.load();
        if !matches!(sent, Ok(_) | Err(link::Error::Timeout)) {
            sent?;
        }
        if self
            .st
            .mode
            .as_deref()
            .is_some_and(|m| conf::shot(m) == Shot::Lapse(mode))
            && self.st.lapse == Some(options)
            && self.st.spacing().contains(&ms)
        {
            self.note("Timelapse interval confirmed", false);
            Ok(Out::Sent(None))
        } else {
            self.note("Camera did not confirm the interval.", true);
            Ok(Out::No("Interval unconfirmed".into()))
        }
    }

    fn video_option(
        &mut self,
        c: &Camera,
        sid: u32,
        lens: pb::Lens,
        before: VideoOption,
        target: VideoOption,
    ) -> link::Result<Out> {
        let valid = |s: &St| s.o.lens() == lens && s.video_option(target) == Some(before);
        let gimbal = matches!(target, VideoOption::InstaFrameAngle(_));
        if !(c.is_x6() || gimbal && c.is_x5_usb())
            || self.sid != sid
            || before == target
            || !valid(&self.st)
        {
            return Ok(Out::No("Video setting unavailable".into()));
        }
        self.load();
        if !valid(&self.st) || c.active_sensor().wait()?.device != lens as i32 {
            self.note(
                "The video settings changed. Check the current values.",
                true,
            );
            return Ok(Out::No("Video settings changed".into()));
        }
        if let Some(no) = self.idle(c, "video setting change")? {
            return Ok(no);
        }
        let (k, p) = target.value(self.st.both);
        let profile = if gimbal {
            pb::Profile::VideoGimbal
        } else if matches!(target, VideoOption::FreeFramePro(_)) {
            pb::Profile::VideoSuper
        } else {
            pb::Profile::VideoNormal
        };
        let sent = c.set_params(&[k], p, profile).wait();
        if !matches!(sent, Ok(_) | Err(link::Error::Timeout)) {
            sent?;
        }
        for _ in 0..2 {
            thread::sleep(Duration::from_millis(400));
            self.load();
            if self.st.o.lens() == lens && self.st.video_option(target) == Some(target) {
                self.note("Video setting confirmed", false);
                return Ok(Out::Sent(None));
            }
        }
        self.note("The camera did not confirm the video setting.", true);
        Ok(Out::No("Video setting unconfirmed".into()))
    }

    /// Setting `k` to `v` if `/CONF` allows it now (what the screen offers) and the camera does not capture, then the
    /// mode's values again.
    fn set(&mut self, c: &Camera, k: &str, v: &str) -> link::Result<Out> {
        let s = &self.st;
        let lens = s.o.lens;
        let Some(m) = s.mode.clone() else {
            return Ok(Out::No("the camera's mode is not known".into()));
        };
        let Some(sl) = conf::slot(k) else {
            return Ok(Out::No(format!("{k}: no setting this app knows")));
        };
        let Some(fm) = conf::func(&m) else {
            return Ok(Out::No(format!("{m}: no settings this app can write")));
        };
        // another mode's values would go out with it (the exposure options go whole): read once more first
        let interval_size = m == "PHOTO_INTERVAL" && sl == conf::Slot::PhotoRes;
        let verify_x5 = s.x5_usb
            && (!s.both
                || interval_size
                || sl == conf::Slot::Dur
                || m == "VIDEO_NORMAL" && matches!(sl, conf::Slot::Res | conf::Slot::Hdr)
                || m == "PHOTO_SINGLE"
                    && matches!(sl, conf::Slot::Raw | conf::Slot::PhotoHdr | conf::Slot::Aeb));
        let x4 = s.is_x4();
        if x4 || s.x6 || verify_x5 || s.vals.as_ref() != Some(&m) {
            self.load();
        }
        let s = &self.st;
        if s.vals.as_ref() != Some(&m) || s.mode.as_ref() != Some(&m) {
            let n = format!("{m}: its values were not read: no setting change");
            self.note(n.clone(), true);
            return Ok(Out::No(n));
        }
        if s.x6
            && (s.o.lens != lens
                || !conf::active(&s.o, &m, s.x6)
                || !conf::x6_control(s.both, &m, k))
        {
            return Ok(Out::No(format!("{m}: unsupported X6 setting {k}")));
        }
        if x4
            && (!s.x4_control(&m, k)
                || s.o.lens != lens
                || c.active_sensor().wait()?.device != lens)
        {
            return Ok(Out::No("Unsupported X4 setting or lens change".into()));
        }
        if verify_x5
            && (!s.x5_usb
                || s.o.lens != lens
                || !conf::active(&s.o, &m, false)
                || c.active_sensor().wait()?.device != lens)
        {
            return Ok(Out::No(
                "Check the X5 mode and lens before changing settings".into(),
            ));
        }
        if interval_size && s.sensor_controls() && c.active_sensor().wait()?.device != lens {
            return Ok(Out::No("Interval sensor changed".into()));
        }
        let previous_tone = (
            s.po.p3,
            s.po.video_exposure.map(|e| e.program),
            s.po.lens_exposure,
        );
        let al = s.allowed(k);
        if !al.iter().any(|x| x == v) {
            let al = if al.is_empty() {
                "none".into()
            } else {
                al.join(", ")
            };
            let n = format!("{k} = {v}: not allowed in {m} now (allowed: {al})");
            self.note(n.clone(), true);
            return Ok(Out::No(n));
        }
        let write = if sl == conf::Slot::Dur && s.loop_duration_available() {
            v.parse().ok().map(|duration| {
                Write::Photo(pb::WriteParams {
                    keys: vec![pb::Param::Duration as i32],
                    profile: fm as i32,
                    params: Some(pb::Params {
                        duration,
                        ..Default::default()
                    }),
                })
            })
        } else {
            conf::write(sl, v, &s.po, fm, conf::photo(&m))
        };
        let Some(mut w) = write else {
            let n = format!(
                "{k} = {v}: this app cannot write it (no wire value known, or the camera did not report the \
                 mode's exposure)"
            );
            self.note(n.clone(), true);
            return Ok(Out::No(n));
        };
        let standard = m == "VIDEO_NORMAL"
            && s.po.resolution == 24
            && (verify_x5
                || (s.x6
                    && s.o.firmware == "v1.4.165"
                    && s.video_option(VideoOption::Pro(true)) == Some(VideoOption::Pro(true))));
        if !s.both
            && (standard || s.freeframe_exposure_controls())
            && sl == conf::Slot::Prog
            && let Write::Photo(q) = &mut w
            && let Some(e) = q.params.as_mut().and_then(|p| p.video_exposure.as_mut())
        {
            single_lens_program(e);
        }
        // Exposure is written as a complete triple. Check both automatic
        // axes too, even if the user only changed the program. X5 FullAuto
        // reports remembered manual values, checked by freeframe_exposure_controls.
        let mut tuning = None;
        if (s.x6 || s.x5_usb)
            && m == "VIDEO_SUPER"
            && matches!(sl, conf::Slot::Ev | conf::Slot::Wb | conf::Slot::IsoTop)
            && let Write::Photo(q) = &w
            && let Some(p) = q.params
        {
            let mut t = s.po;
            match sl {
                conf::Slot::Ev => t.ev = p.ev,
                conf::Slot::Wb => t.white_balance = p.white_balance,
                _ => t.iso_max = p.iso_max,
            }
            tuning = Some(t);
        }
        // X5 acknowledges key 24 = 0 without clearing its ceiling. Reapply
        // the active Auto triple on key 21, then verify the complete profile
        // against the requested ceiling, including compensation and WB.
        if s.x5_usb && m == "VIDEO_SUPER" && sl == conf::Slot::IsoTop && v == "0" {
            if s.po.video_exposure != Some(pb::params::Exposure::default()) || tuning.is_none() {
                return Ok(Out::No("FreeFrame Auto required".into()));
            }
            w = Write::Photo(pb::WriteParams {
                keys: vec![pb::Param::VideoExposure as i32],
                profile: fm as i32,
                params: Some(pb::Params {
                    video_exposure: s.po.video_exposure,
                    ..Default::default()
                }),
            });
        }
        let expected = match &w {
            Write::Photo(q) if (s.x6 || s.x5_usb) && m == "VIDEO_SUPER" => {
                q.params.as_ref().and_then(|p| p.video_exposure)
            }
            _ => None,
        };
        if expected.is_some_and(|e| matches!(e.program, 2 | 3) && !s.shutter_fits(e.shutter)) {
            return Ok(Out::No(
                "Select a shutter speed that fits this frame rate".into(),
            ));
        }
        if (expected.is_some() || tuning.is_some())
            && (!s.freeframe_exposure_controls() || c.active_sensor().wait()?.device != lens)
        {
            return Ok(Out::No("FreeFrame exposure changed".into()));
        }
        if let Some(no) = self.idle(c, "setting change")? {
            return Ok(no);
        }
        let sent = match w {
            Write::Photo(q) => c
                .call::<pb::WriteParamsReply>(code::WRITE_PARAMS, &q, T)
                .wait()
                .map(drop),
            Write::Opts(q) => c
                .call::<pb::WriteSettingsReply>(code::WRITE_SETTINGS, &q, T)
                .wait()
                .map(drop),
        };
        if !c.is_x6() && !verify_x5 && !x4 {
            sent?;
            self.load();
            return Ok(Out::Sent(None));
        }
        // A timed-out write may already be applied. Never replay a write blindly.
        if !matches!(sent, Ok(()) | Err(link::Error::Timeout)) {
            sent?;
        }
        for n in 0..2 {
            if n > 0 {
                std::thread::sleep(Duration::from_millis(350));
            }
            self.load();
            let s = &self.st;
            if s.o.lens == lens
                && (!verify_x5 || s.x5_usb && c.active_sensor().wait()?.device == lens)
                && (!x4 || s.x4_control(&m, k) && c.active_sensor().wait()?.device == lens)
                && (!interval_size
                    || (s.allowed(k).iter().any(|x| x == v)
                        && c.active_sensor().wait()?.device == lens))
                && (tuning.is_none()
                    || (tuning == Some(s.po)
                        && s.allowed(k).iter().any(|x| x == v)
                        && c.active_sensor().wait()?.device == lens))
                && (expected.is_none()
                    || (expected.is_some_and(|e| s.freeframe_confirmed(e))
                        && s.freeframe_exposure_controls()
                        && c.active_sensor().wait()?.device == lens))
                && conf::active(&s.o, &m, s.x6)
                && s.mode.as_ref() == Some(&m)
                && s.vals == s.mode
                && let Some(md) = s.conf.as_ref().and_then(|cf| cf.block(s.both)?.mode(&m))
                && (sl != conf::Slot::Dur || s.loop_duration_available())
                && (!verify_x5
                    || !s.both
                    || sl != conf::Slot::Hdr
                    || s.allowed(k).iter().any(|x| x == v))
                && s.cur(md, k).as_deref() == Some(v)
            {
                if s.x6
                    && k == "hdr_photo_mode"
                    && v == "AEB"
                    && s.po.format != pb::Format::PureshotRaw as i32
                {
                    return self.set(c, "raw_capture_type", "PURESHOT_RAW");
                }
                if verify_x5
                    && s.both
                    && matches!(sl, conf::Slot::Res | conf::Slot::Hdr)
                    && previous_tone
                        != (
                            s.po.p3,
                            s.po.video_exposure.map(|e| e.program),
                            s.po.lens_exposure,
                        )
                {
                    self.note(
                        if sl == conf::Slot::Hdr {
                            "HDR confirmed. Check exposure and AdaptiveTone before recording."
                        } else {
                            "Rate confirmed. Check exposure and AdaptiveTone before recording."
                        },
                        false,
                    );
                }
                return Ok(Out::Sent(None));
            }
        }
        let n = format!("Camera did not confirm {k} = {v}. Check camera settings.");
        self.note(n.clone(), true);
        Ok(Out::No(n))
    }

    /// The shutter of a photo mode; a recording or timelapse needs [`Cmd::Start`] or [`Cmd::Stop`].
    fn shoot(&mut self, c: &Camera) -> link::Result<Out> {
        let Some(m) = self.st.mode.clone() else {
            return Ok(Out::No("the camera's mode is not known".into()));
        };
        if self.st.is_x4() {
            let lens = self.st.o.lens;
            self.load();
            if !self.st.x4_shutter(&m)
                || self.st.o.lens != lens
                || c.active_sensor().wait()?.device != lens
                || self.st.o.battery.as_ref().is_none_or(camera::empty)
                || !self.st.param_keys.contains(&(pb::Param::Format as i32))
                || !(matches!(self.st.po.format, 0 | 3)
                    || self.st.po.format == 4 && m == "PHOTO_SINGLE")
            {
                return Ok(Out::No("Check X4 photo mode, format and battery".into()));
            }
        }
        if c.is_x6() || self.st.x5_usb && (!self.st.both || m == "PHOTO_SINGLE") {
            use pb::Setting::*;
            let o = c.settings(&[PhotoMode, VideoMode, Lens, Battery]).wait()?;
            if m != "PHOTO_SINGLE"
                || o.photo_mode != pb::PhotoMode::PhotoSingle as i32
                || o.video_mode != pb::VideoMode::VideoNone as i32
                || o.lens != self.st.o.lens
                || !conf::active(&o, &m, self.st.x6)
                || o.battery.as_ref().is_some_and(camera::empty)
            {
                self.load();
                let why = "Check battery and select Single photo";
                self.note(why, true);
                return Ok(Out::No(why.into()));
            }
            self.load();
            let s = &self.st;
            if s.o.lens != o.lens
                || (!s.x6
                    && (!s.x5_usb
                        || !s.both && (s.po.photo_hdr != 0 || s.po.timer != 0)
                        || s.po.photo_hdr == 2 && !matches!(s.po.brackets, 3 | 5 | 7)
                        || c.active_sensor().wait()?.device != o.lens))
                || !conf::active(&s.o, &m, s.x6)
                || (!s.both && !matches!(s.po.photo_hdr, 0 | 1))
                || s.mode.as_ref() != Some(&m)
                || s.vals != s.mode
                || !matches!(s.po.format, 3 | 4)
                || (s.po.photo_hdr == 2 && s.po.format != 4)
            {
                return Ok(Out::No(
                    "Check photo format, timer and HDR settings.".into(),
                ));
            }
            if let Some(no) = self.idle(c, "photo")? {
                return Ok(no);
            }
        }
        Ok(match conf::shot(&m) {
            // the photo's raw type is the mode's: its values read (once more if a load failed)
            Shot::Photo(_)
                if self.st.vals.as_ref() != Some(&m) && {
                    self.load();
                    self.st.vals.as_ref() != Some(&m) || self.st.mode.as_ref() != Some(&m)
                } =>
            {
                let n = format!("{m}: its values were not read: no photo taken");
                self.note(n.clone(), true);
                Out::No(n)
            }
            Shot::Photo(p) => {
                let q = pb::TakePhoto {
                    kind: p as i32,
                    format: self.st.po.format,
                };
                let r = c.take_photo(q).wait()?;
                let u = r.photo.map(|i| i.uri).unwrap_or_default();
                if p == pb::take_photo::Kind::Burst && u.is_empty() {
                    self.note("Burst finished. Check the Library for the photos.", false);
                } else if c.is_x6() && u.is_empty() {
                    self.note(
                        "Photo requested. Check the Library after processing.",
                        false,
                    );
                } else {
                    self.note(format!("photo taken {u}"), false);
                }
                Out::Sent(Some(u).filter(|u| !u.is_empty()))
            }
            Shot::Rec(_) | Shot::Lapse(_) => {
                let n = format!("{m}: captures with start and stop, nothing taken");
                self.note(n.clone(), true);
                Out::No(n)
            }
            Shot::None => Out::No(format!("{m}: a live mode, no shutter")),
        })
    }

    /// Starts (`on`) or stops the current mode's recording or timelapse, after a look at the camera's capture state: a
    /// start while it captures, or a stop while it does not, sends nothing (a toggle would go the wrong way). No start
    /// at 5 % battery or less unless charging.
    fn rec(&mut self, c: &Camera, on: bool, timer: Option<StopTimer>) -> link::Result<Out> {
        let Some(m) = self.st.mode.clone() else {
            return Ok(Out::No("the camera's mode is not known".into()));
        };
        if self.st.is_x4() && on {
            let lens = self.st.o.lens;
            self.load();
            if !self.st.x4_shutter(&m)
                || self.st.o.lens != lens
                || c.active_sensor().wait()?.device != lens
                || self.st.o.battery.is_none()
            {
                return Ok(Out::No("Check X4 recording mode, battery and lens".into()));
            }
        }
        if c.is_x6()
            || timer.is_some()
            || self.st.timed_mode().is_some()
            || self.st.x5_usb && !self.st.both
        {
            use pb::Setting::*;
            let read = || c.settings(&[VideoMode, PhotoMode, Lens, Battery]).wait();
            let o = match read() {
                Err(link::Error::Timeout) if !on && c.is_x6() && m == "VIDEO_SUPER" => read()?,
                other => other?,
            };
            // A lens change may have succeeded despite a lost reply. Allow
            // Stop on the other single lens in the same recording mode.
            let flipped = !on
                && running(self.st.cap)
                && (matches!(
                    m.as_str(),
                    "VIDEO_NORMAL" | "VIDEO_PURE" | "VIDEO_LOOPRECORDING"
                ) || (self.st.sensor_controls() && m == "VIDEO_SUPER"))
                && matches!(self.st.o.lens(), pb::Lens::Front | pb::Lens::Rear)
                && matches!(o.lens(), pb::Lens::Front | pb::Lens::Rear);
            if (o.lens != self.st.o.lens && !flipped)
                || on
                    && self.st.x5_usb
                    && !self.st.both
                    && c.active_sensor().wait()?.device != o.lens
                || !conf::active(&o, &m, self.st.x6)
            {
                self.load();
                let why = "Check the selected lens and capture mode";
                self.note(why, true);
                return Ok(Out::No(why.into()));
            }
            self.st.o.lens = o.lens;
            self.st.o.battery = o.battery;
        }
        let shot = conf::shot(&m);
        if !matches!(shot, Shot::Rec(_) | Shot::Lapse(_)) {
            let n = format!("{m}: no recording or timelapse mode");
            self.note(n.clone(), true);
            return Ok(Out::No(n));
        }
        let x = match self.status_first(c) {
            Ok(x) => x,
            Err(no) => return Ok(no),
        };
        self.cap(x.state, x.elapsed as u64);
        if let Some(timer) = timer
            && !timer.matches(self.sid, &self.st, &x)
        {
            return Ok(Out::No("Camera capture changed".into()));
        }
        let no = match (running(x.state), on) {
            _ if (c.is_x6() || self.st.x5_usb || self.st.x4_usb)
                && on
                && x.state != pb::CaptureState::Idle as i32 =>
            {
                Some("Camera is busy: nothing started")
            }
            (true, true) => Some("the camera captures already: nothing started"),
            (false, false) => Some("the camera does not capture: nothing to stop"),
            (false, true) if self.st.o.battery.as_ref().is_some_and(camera::empty) => {
                Some("battery at 5 % or less: charge the camera to record")
            }
            _ => None,
        };
        if let Some(n) = no {
            self.note(n, true);
            return Ok(Out::No(n.into()));
        }
        if on {
            self.st.stop_timer = None;
        }
        // a start the camera answered with an error did not begin (a timeout may have)
        let started = |r: link::Result<()>, me: &mut W| match r {
            Ok(()) => Ok(Out::Sent(None)),
            Err(e @ link::Error::Status(..)) => {
                let n = format!("the camera refused the start: {e}");
                me.note(n.clone(), true);
                Ok(Out::No(n))
            }
            Err(e) => Err(e),
        };
        let v = match (shot, on) {
            (Shot::Rec(x), true) => return started(c.start_capture(x).wait(), self),
            (Shot::Lapse(x), true) => return started(c.start_timelapse(x).wait(), self),
            (Shot::Rec(mode), false) => match c.stop_capture(mode).wait() {
                // X6 Loop and FreeFrame can still be recording after a stop
                // timeout. Retry once only on a fresh, advancing status.
                Err(link::Error::Timeout)
                    if c.is_x6()
                        && matches!(
                            mode,
                            pb::RecordMode::Looprecording | pb::RecordMode::Super
                        ) =>
                {
                    let now = c.capture_status().wait()?;
                    self.cap(now.state, now.elapsed as u64);
                    if !retry_x6_stop(mode, &x, &now) {
                        return Err(link::Error::Timeout);
                    }
                    c.stop_capture(mode).wait()?
                }
                result => result?,
            },
            (Shot::Lapse(x), false) => c.stop_timelapse(x).wait()?,
            _ => return Ok(Out::No(format!("{m}: no recording or timelapse mode"))),
        };
        self.st.stop_timer = None;
        // an interval's or starlapse's stop may name no file
        match v.uri.is_empty() {
            true => self.note(
                format!(
                    "{} stopped. Check the Library for the files.",
                    conf::label(&m)
                ),
                false,
            ),
            false => self.note(format!("recorded {uri}", uri = v.uri), false),
        }
        if let Some(original) = self.st.x4_still_restore.take()
            && !self.restore_x4_still(c, &m, original).unwrap_or(false)
        {
            self.note("Recording stopped. Check the X4 video photo format. Restoration was not confirmed.", true);
        }
        Ok(Out::Sent(Some(v.uri).filter(|u| !u.is_empty())))
    }

    /// A capture state the camera reported: the capture's start (its capture time ago, s) when one begins.
    fn cap(&mut self, state: i32, secs: u64) {
        let s = &mut self.st;
        let (was, now) = (running(s.cap), running(state));
        if was && s.cap != state {
            s.freeframe_still = None;
            s.x4_still_restore = None;
            s.stop_timer = None;
        }
        (s.cap, s.cap_at) = (state, Some(Instant::now()));
        if now && !was {
            // Interval photo field 2 can cycle between shots.
            let elapsed = if s.sensor_controls() && state == pb::CaptureState::IntervalPhotos as i32
            {
                0
            } else {
                secs
            };
            s.since = Some(Instant::now() - Duration::from_secs(elapsed));
        } else if !now {
            s.since = None;
        }
    }

    fn on(&mut self, n: Note) {
        let s = &mut self.st;
        s.notes += 1;
        s.last = format!("{n:?}").chars().take(80).collect();
        match n {
            Note::Battery(b) | Note::BatteryLow(b) => s.o.battery = Some(b),
            Note::Capture(x) => self.cap(x.state, x.elapsed as u64),
            Note::Temp(t) => s.temp = Some(t),
            Note::Live(p) => s.params = Some(p),
            Note::PhotoStage(p) => {
                let x = format!("photo: {:?}", p.stage());
                self.note(x, false);
            }
            Note::Stopped(x) => {
                let e = x.cause();
                self.note(format!("capture stopped: {e:?}"), true);
                self.load();
            }
            Note::Shutdown(x) => self.note(
                format!("the camera shuts down: {cause:?}", cause = x.cause()),
                true,
            ),
            Note::CardFull => self.note("the SD card is full", true),
            Note::Photo(r) if s.x6 => {
                if let Some(photo) = r.photo.filter(|p| !p.uri.is_empty()) {
                    self.note(format!("photo taken {}", photo.uri), false);
                }
                self.load()
            }
            Note::Card(_) | Note::Mode(_) | Note::Params(_) | Note::Photo(_) => self.load(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
