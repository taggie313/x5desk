//! Keep X6 read-only sessions separate from the X5 capture and clock-sync worker.
use super::*;

struct Reading {
    firmware: String,
    battery: Option<pb::Battery>,
    storage: Option<pb::Storage>,
    capture: pb::CaptureStatus,
}

pub(super) struct Monitor {
    // Dropping the sender wakes the worker on disconnect, unplug or app exit.
    _stop: mpsc::Sender<()>,
    rx: Receiver<link::Result<Reading>>,
    latest: Option<Reading>,
}

impl Monitor {
    pub(super) fn start(ctx: egui::Context) -> Self {
        let (stop, cancel) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let run = || -> link::Result<()> {
                let session = link::x6::Session::open()?;
                loop {
                    let (s, capture) = session.status()?;
                    let reading = Reading {
                        firmware: session.firmware.clone(),
                        battery: s.battery,
                        storage: s.storage,
                        capture,
                    };
                    if tx.send(Ok(reading)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                    if !matches!(
                        cancel.recv_timeout(Duration::from_secs(3)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                    // Notifications may have accumulated between snapshots.
                    for event in session.events.try_iter() {
                        if let link::Event::Closed(e) = event {
                            return Err(e);
                        }
                    }
                }
                session.close()
            };
            if let Err(e) = run() {
                let _ = tx.send(Err(e));
                ctx.request_repaint();
            }
        });
        Self {
            _stop: stop,
            rx,
            latest: None,
        }
    }

    pub(super) fn poll(&mut self) -> link::Result<()> {
        loop {
            match self.rx.try_recv() {
                Ok(r) => self.latest = Some(r?),
                Err(mpsc::TryRecvError::Empty) => return Ok(()),
                Err(mpsc::TryRecvError::Disconnected) => return Err(link::Error::Closed),
            }
        }
    }

    pub(super) fn ready(&self) -> bool {
        self.latest.is_some()
    }

    pub(super) fn line(&self) -> String {
        match &self.latest {
            None => t("Connecting…").into(),
            Some(r) => tr!(
                "USB · firmware {firmware} · read-only",
                firmware = r.firmware
            ),
        }
    }

    pub(super) fn show(&self, ui: &mut egui::Ui) {
        let Some(r) = &self.latest else { return };
        if let Some(b) = &r.battery {
            kv(ui, "Battery", &battery(b), TEXT);
        }
        if let Some(s) = &r.storage {
            kv(ui, "Storage", &storage(s), TEXT);
        }
        let state = pb::CaptureState::try_from(r.capture.state)
            .map(|s| s.as_str_name().replace('_', " ").to_lowercase())
            .unwrap_or_else(|_| format!("Unknown ({})", r.capture.state));
        kv(ui, "Capture", &state, TEXT);
    }
}

/// Opt in with X6_USB=1 on a Mac or Linux machine with an X6 in Control with Android mode.
#[test]
fn live_monitor() {
    if std::env::var_os("X6_USB").is_none() {
        return;
    }
    let ctx = egui::Context::default();
    let mut m = Monitor::start(ctx.clone());
    for _ in 0..2 {
        let reading = m.rx.recv_timeout(Duration::from_secs(15)).unwrap().unwrap();
        assert!(!reading.firmware.is_empty());
        assert!(reading.battery.is_some());
        m.latest = Some(reading);
        assert!(m.ready());
        let mut out = ctx.run_ui(Default::default(), |ui| m.show(ui));
        out.textures_delta.clear();
        assert!(!out.shapes.is_empty());
    }
}
