//! Read-only X6 control session. Do not expose the full X5 command set:
//! the camera worker would set the clock and start album and preview jobs.
use crate::{Camera, Error, Event, Result, pb, start, usb};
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
        let (camera, events) = start(usb::Usb::open_x6, None).wait()?;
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
