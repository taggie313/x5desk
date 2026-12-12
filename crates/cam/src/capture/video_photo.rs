//! X5 single-lens still capture without stopping an active video.
use super::*;

impl St {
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
        if !self.x5_usb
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
        if !self.single_rate(m, &rate, false)
            || !matches!(rate.rsplit_once('_'), Some((_, "24" | "25" | "30")))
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
                self.note("Photo requested. Check the Library after recording.", false);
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
