//! A desktop deadline for the capture we started, scoped to a USB session.
//! Do not reuse a deadline after a disconnect, early stop or replacement clip.
use super::*;

#[derive(Clone, Copy, Debug)]
pub struct StopTimer {
    pub due: Instant,
    sid: u32,
    mode: pb::LapseMode,
    seconds: u32,
}
impl StopTimer {
    pub const CHOICES: &'static [(u32, &'static str)] = &[
        (0, "Off"),
        (30, "30 s"),
        (60, "1 min"),
        (180, "3 min"),
        (300, "5 min"),
        (600, "10 min"),
        (1800, "30 min"),
    ];

    pub(super) fn matches(self, sid: u32, s: &St, x: &pb::CaptureStatus) -> bool {
        let expected = match self.mode {
            pb::LapseMode::Video => pb::CaptureState::TimelapseRecording,
            pb::LapseMode::Interval => pb::CaptureState::IntervalPhotos,
            _ => return false,
        };
        // Allow integer rounding and the normal camera startup delay. A
        // substantially younger capture may have been restarted elsewhere.
        self.sid == sid
            && s.timed_mode() == Some(self.mode)
            && x.state == expected as i32
            && if self.mode == pb::LapseMode::Interval {
                // IntervalPhotos does not report wall seconds. Require the
                // worker to have observed this run continuously since startup.
                s.since
                    .is_some_and(|at| at.elapsed().as_secs().abs_diff(self.seconds.into()) <= 6)
            } else {
                x.elapsed.abs_diff(self.seconds) <= 6
            }
    }
}

impl St {
    pub fn timed_mode(&self) -> Option<pb::LapseMode> {
        let m = self.mode.as_deref()?;
        if !self.sensor_controls()
            || !self.both
            || self.o.lens() != pb::Lens::Both
            || !conf::active(&self.o, m, self.x6)
        {
            return None;
        }
        match m {
            "VIDEO_TIMELAPSE" => Some(pb::LapseMode::Video),
            "PHOTO_INTERVAL" => Some(pb::LapseMode::Interval),
            _ => None,
        }
    }
}

impl W {
    pub(super) fn start_timed(
        &mut self,
        c: &Camera,
        sid: u32,
        mode: pb::LapseMode,
        seconds: u32,
    ) -> link::Result<Out> {
        if self.sid != sid
            || self.st.timed_mode() != Some(mode)
            || self.st.cap != 0
            || !(c.is_x6() || c.is_x5_usb() && (self.st.x5_usb || self.st.x4_usb))
            || seconds == 0
            || !StopTimer::CHOICES.iter().any(|&(n, _)| n == seconds)
        {
            return Ok(Out::No("Timed capture unavailable".into()));
        }
        let result = self.rec(c, true, None)?;
        if matches!(result, Out::Sent(_)) {
            self.st.stop_timer = Some(StopTimer {
                due: Instant::now() + Duration::from_secs(seconds.into()),
                sid,
                mode,
                seconds,
            });
            self.st.note = None;
        }
        Ok(result)
    }

    pub(super) fn finish_timed(&mut self, timer: StopTimer) {
        self.st.stop_timer = None;
        let Some(c) = self.cam.clone() else { return };
        if self.sid != timer.sid || self.st.timed_mode() != Some(timer.mode) {
            return;
        }
        if !matches!(self.rec(&c, false, Some(timer)), Ok(Out::Sent(_))) {
            self.note(
                "Desktop stop unconfirmed. Check the camera and stop manually if needed.",
                true,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interval_uses_observed_run_time() {
        let mut s = St {
            x6: true,
            both: true,
            mode: Some("PHOTO_INTERVAL".into()),
            ..Default::default()
        };
        s.o.lens = pb::Lens::Both as i32;
        s.o.photo_mode = pb::PhotoMode::PhotoInterval as i32;
        s.o.video_mode = pb::VideoMode::VideoNone as i32;
        let t = StopTimer {
            due: Instant::now(),
            sid: 5,
            mode: pb::LapseMode::Interval,
            seconds: 30,
        };
        let x = pb::CaptureStatus {
            state: pb::CaptureState::IntervalPhotos as i32,
            elapsed: 2,
        };
        assert!(!t.matches(5, &s, &x));
        s.since = Some(Instant::now());
        assert!(!t.matches(5, &s, &x));
        s.since = Some(Instant::now() - Duration::from_secs(29));
        assert!(t.matches(5, &s, &x));
    }

    #[test]
    fn deadline_requires_same_capture() {
        let mut s = St {
            x6: true,
            both: true,
            mode: Some("VIDEO_TIMELAPSE".into()),
            ..Default::default()
        };
        s.o.lens = pb::Lens::Both as i32;
        s.o.photo_mode = pb::PhotoMode::PhotoNone as i32;
        s.o.video_mode = pb::VideoMode::VideoTimelapse as i32;
        let t = StopTimer {
            due: Instant::now(),
            sid: 5,
            mode: pb::LapseMode::Video,
            seconds: 30,
        };
        let mut x = pb::CaptureStatus {
            state: pb::CaptureState::TimelapseRecording as i32,
            elapsed: 29,
        };
        assert!(t.matches(5, &s, &x));
        assert!(!t.matches(6, &s, &x));
        x.elapsed = 4;
        assert!(!t.matches(5, &s, &x));
        x.elapsed = 30;
        x.state = pb::CaptureState::Recording as i32;
        assert!(!t.matches(5, &s, &x));
        x.state = pb::CaptureState::TimelapseRecording as i32;
        s.o.lens = pb::Lens::Front as i32;
        assert!(!t.matches(5, &s, &x));
    }
}
