//! X6 command subset and read-only status handle. The desktop uses Camera::x6_usb directly.
use crate::{Camera, Error, Event, Result, pb};
use std::sync::mpsc::Receiver;

pub struct Session {
    camera: Camera,
    pub events: Receiver<Event>,
    pub model: String,
    pub firmware: String,
}

impl Session {
    /// A validated settings response with the request ID proves the camera is
    /// listening. Old heartbeats can be queued when the USB interface reopens.
    pub fn open() -> Result<Self> {
        let (camera, events) = Camera::x6_usb().wait()?;
        let s = camera
            .settings(&[pb::Setting::Model, pb::Setting::Firmware])
            .wait()?;
        if s.model != "Insta360 X6" {
            return Err(Error::Desync);
        }
        Ok(Self {
            camera,
            events,
            model: s.model,
            firmware: s.firmware,
        })
    }

    pub fn status(&self) -> Result<(pb::Settings, pb::CaptureStatus)> {
        let s = self
            .camera
            .settings(&[pb::Setting::Battery, pb::Setting::Storage])
            .wait()?;
        Ok((s, self.camera.capture_status().wait()?))
    }

    pub fn close(self) -> Result<()> {
        self.camera.close().wait()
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

/// Keep unverified commands, notably clock sync and storage changes, off X6 USB.
pub(crate) fn supported(method: u16, body: &[u8]) -> bool {
    use crate::code::*;
    match method {
        READ_SETTINGS | CAPTURE_STATUS | START_PREVIEW | STOP_PREVIEW => true,
        START_RECORDING => body == [8, 1],
        STOP_RECORDING => body == [16, 1],
        // Unpacked key and empty Settings message: both supported modes
        // (single photo and normal video) have value zero. Reject extra fields.
        WRITE_SETTINGS => matches!(body, [8, 40 | 41, 18, 0]),
        _ => false,
    }
}

#[test]
fn control_subset() {
    use crate::code::*;
    assert!(supported(WRITE_SETTINGS, &[8, 41, 18, 0]));
    assert!(supported(WRITE_SETTINGS, &[8, 40, 18, 0]));
    assert!(!supported(WRITE_SETTINGS, &[8, 41, 18, 0, 24, 1]));
    assert!(!supported(WRITE_SETTINGS, &[8, 12, 18, 0]));
    assert!(supported(START_RECORDING, &[8, 1]));
    assert!(supported(STOP_RECORDING, &[16, 1]));
    assert!(!supported(START_RECORDING, &[8, 11]));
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
