//! X4 and X5 single-lens still capture without stopping an active video.
use super::*;

impl St {
    pub(super) fn saving_freeframe_still(&self) -> bool {
        (self.x5_usb || self.x4_usb)
            && self.cap == pb::CaptureState::SuperRecording as i32
            && self
                .freeframe_still
                .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
    }

    pub(super) fn still_rate(&self, mode: &str, rate: &str) -> bool {
        if self.is_x4() {
            return self.x4_usb
                && !self.both
                && matches!(
                    (mode, rate),
                    ("VIDEO_NORMAL" | "VIDEO_LOOPRECORDING", "3840_2160_30")
                        | ("VIDEO_SUPER", "1920_1080_30")
                );
        }
        if !self.x5_usb || !self.single_rate(mode, rate, false) {
            return false;
        }
        match mode {
            "VIDEO_NORMAL" | "VIDEO_LOOPRECORDING" => {
                matches!(rate.rsplit_once('_'), Some((_, "24" | "25" | "30")))
            }
            "VIDEO_SUPER" => true,
            _ => false,
        }
    }

    /// Require an explicit capability for the reported rate. A queued
    /// request belongs to the exact capture the operator saw.
    pub fn video_photo(&self) -> Option<(pb::Lens, Instant)> {
        let m = self.mode.as_deref()?;
        let lens = self.o.lens();
        let started = self.since?;
        let expected = match m {
            "VIDEO_NORMAL" => pb::CaptureState::Recording,
            "VIDEO_LOOPRECORDING" => pb::CaptureState::LoopRecording,
            "VIDEO_SUPER" => pb::CaptureState::SuperRecording,
            _ => return None,
        };
        if !(self.x5_usb || self.x4_usb && self.x4_active(&self.o, m))
            || self.saving_freeframe_still()
            || self.both
            || self.vals != self.mode
            || !matches!(lens, pb::Lens::Front | pb::Lens::Rear)
            || self.cap != expected as i32
            || !conf::active(&self.o, m, false)
            || !self.param_keys.contains(&(pb::Param::Resolution as i32))
            || started.elapsed() < Duration::from_secs(3)
            || !self.o.battery.as_ref().is_some_and(|b| !camera::empty(b))
            || !self
                .o
                .storage
                .as_ref()
                .is_some_and(|v| v.card == pb::Card::Ok as i32 && v.free > 0)
        {
            return None;
        }
        let mode = self.conf.as_ref()?.block(false)?.mode(m)?;
        let key = mode.keys.iter().find(|k| k.name == "shoot_on_video")?;
        let current = |k: &str| self.cur(mode, k);
        let rate = current("record_resolution")?;
        if !self.still_rate(m, &rate)
            || key.dep.iter().any(|k| current(k).is_none())
            || !key.allowed(&current).iter().any(|v| v == "true")
        {
            return None;
        }
        Some((lens, started))
    }
}

impl W {
    pub(super) fn video_photo(
        &mut self,
        c: &Camera,
        sid: u32,
        lens: pb::Lens,
        started: Instant,
    ) -> link::Result<Out> {
        let refuse =
            || Out::No("Check the recording and selected lens before taking a photo.".into());
        if self.sid != sid || self.st.video_photo() != Some((lens, started)) {
            return Ok(refuse());
        }
        let cap = self.st.cap;
        self.load();
        if self.st.cap != cap
            || self.st.video_photo().is_none_or(|(l, now)| {
                l != lens
                    || now
                        .elapsed()
                        .as_secs()
                        .abs_diff(started.elapsed().as_secs())
                        > 2
            })
            || c.active_sensor().wait()?.device != lens as i32
        {
            return Ok(refuse());
        }
        let before = c.capture_status().wait()?;
        if before.state != cap || before.elapsed < 3 {
            return Ok(refuse());
        }
        if self.st.x4_usb
            && self.st.po.format == 5
            && self.st.param_keys.contains(&(pb::Param::Format as i32))
            && let Some(profile) = self.st.mode.as_deref().and_then(conf::func)
        {
            self.st.x4_still_restore = Some((profile, lens as i32, self.st.po.resolution));
        }
        // X5 can return an empty URI even when it saves a still. Never
        // repeat the shutter. Avoid listing the whole card on the Stop path.
        let result = c
            .call::<pb::TakePhotoReply>(
                code::TAKE_PHOTO,
                &pb::TakePhoto {
                    kind: pb::take_photo::Kind::Single as i32,
                    format: pb::Format::Plain as i32,
                },
                Duration::from_secs(4),
            )
            .wait();
        // Even a timed-out request can save an image. Keep Stop available
        // throughout the settling window, without sleeping in the worker.
        let freeframe = cap == pb::CaptureState::SuperRecording as i32;
        if freeframe {
            self.st.freeframe_still = Some(Instant::now());
        }
        let after = c.capture_status().wait()?;
        self.cap(after.state, after.elapsed as u64);
        if after.state != cap || after.elapsed < before.elapsed {
            self.note("Recording changed. Check the camera and Library.", true);
            return Ok(Out::Failed(
                "Recording changed after the photo request".into(),
            ));
        }
        match result {
            Ok(_) => {
                let message = if freeframe {
                    "INSP requested. Allow five seconds before switching lenses. Check the Library after recording."
                } else {
                    "Photo requested. Check the Library after recording."
                };
                self.note(message, false);
                Ok(Out::Sent(None))
            }
            Err(link::Error::Timeout) => {
                self.note(
                    "Photo unconfirmed. Check the Library after recording.",
                    true,
                );
                Ok(Out::Failed("Photo request timed out".into()))
            }
            Err(e) => Err(e),
        }
    }
}
