//! Desktop-timed USB Single Photo sequences. Never catch up by firing a burst.
use super::*;
use cam::capture::{Out, Seen};

struct Run {
    seen: Seen,
    sid: u32,
    remaining: u32,
    due: Instant,
    pending: Option<u64>,
    _awake: cam::awake::Keep,
}

pub(super) struct Sequence {
    count: u32,
    gap: u32,
    serial: u64,
    run: Option<Run>,
    pub(super) sent: u32,
}

impl Default for Sequence {
    fn default() -> Self {
        Self {
            count: 3,
            gap: 15,
            serial: 0,
            run: None,
            sent: 0,
        }
    }
}

impl Sequence {
    pub(super) fn active(&self) -> bool {
        self.run.is_some()
    }
    fn eligible(s: &St) -> bool {
        s.sensor_controls()
            && s.on
            && (s.x6
                || s.po.format == 3
                    && s.po.photo_hdr == 0
                    && matches!(s.po.timer, 0 | 5)
                    && conf::active(&s.o, "PHOTO_SINGLE", false))
            && s.both
            && s.mode.as_deref() == Some("PHOTO_SINGLE")
            && s.vals == s.mode
            && s.cap == 0
            && conf::known(&s.o)
            && matches!(s.po.format, 3 | 4)
            && s.o.battery.as_ref().is_some_and(|b| !cam::camera::empty(b))
    }
    fn start(&mut self, s: &St, sid: u32) {
        if !Self::eligible(s) || self.active() {
            return;
        }
        self.sent = 0;
        self.run = Some(Run {
            seen: Seen::of(s).unwrap(),
            sid,
            remaining: self.count,
            due: Instant::now() + Duration::from_secs(desktop_timer(s, "PHOTO_SINGLE") as u64),
            pending: None,
            _awake: cam::awake::keep(),
        });
    }
    pub(super) fn ui(&mut self, ui: &mut Ui, s: &St, sid: u32, timer: bool) {
        if self.active() {
            if ui.button(t("Cancel sequence")).clicked() {
                self.run = None
            }
        } else {
            ui.collapsing(t("Photo sequence"), |ui| {
                ui.horizontal(|ui| {
                    ui.label(t("Shots"));
                    ui.add(egui::DragValue::new(&mut self.count).range(2..=100));
                    ui.label(t("Gap"));
                    ui.add(
                        egui::DragValue::new(&mut self.gap)
                            .range(10..=3600)
                            .suffix(" s"),
                    );
                });
                ui.label(t(if s.x6 || s.x4_usb {
                    "Keep the app open and camera connected. The camera applies the timer to every shot."
                } else {
                    "Keep the app open and camera connected. Self-timer applies to the first shot."
                }));
                if s.x5_usb
                    && (s.po.format != 3 || s.po.photo_hdr != 0 || !matches!(s.po.timer, 0 | 5))
                {
                    ui.label(t("Use PureShot with HDR off and a 0 or 5 second timer."));
                }
                if ui
                    .add_enabled(
                        !timer && Self::eligible(s),
                        egui::Button::new(t("Start sequence")),
                    )
                    .clicked()
                {
                    self.start(s, sid);
                }
            });
        }
        if self.sent > 0 {
            ui.label(tr!("Shutter requests accepted: {n}", n = self.sent));
        }
    }
    pub(super) fn tick(&mut self, s: &St, sid: u32, tx: &mpsc::Sender<Cmd>) {
        let Some(r) = &mut self.run else { return };
        if sid != r.sid || !s.on || !s.sensor_controls() || Seen::of(s).as_ref() != Some(&r.seen) {
            self.run = None;
            return;
        }
        let now = Instant::now();
        if let Some(n) = r.pending {
            if let Some((id, out)) = &s.out
                && *id == n
            {
                if !matches!(out, Out::Sent(_)) {
                    self.run = None;
                    return;
                }
                self.sent += 1;
                r.remaining -= 1;
                if r.remaining == 0 {
                    self.run = None;
                    return;
                }
                r.pending = None;
                r.due = now + Duration::from_secs(self.gap as u64);
            } else if now >= r.due {
                self.run = None;
            }
            return;
        }
        if now < r.due {
            return;
        }
        // Acknowledgement precedes writing the file. Give the camera time to finish.
        if s.cap != 0 && now.duration_since(r.due) < Duration::from_secs(60) {
            return;
        }
        if !Self::eligible(s) {
            self.run = None;
            return;
        }
        self.serial = self.serial.wrapping_add(1);
        let n = self.serial;
        if tx
            .send(Cmd::Ask {
                n,
                c: Box::new(Cmd::Shoot),
                seen: Some(r.seen.clone()),
            })
            .is_err()
        {
            self.run = None;
            return;
        }
        r.pending = Some(n);
        r.due = now + Duration::from_secs(90);
    }
    #[cfg(test)]
    pub(super) fn live_pair(&mut self, s: &St, sid: u32) {
        self.count = 2;
        self.gap = 10;
        self.start(s, sid);
        assert!(self.active());
    }
}

#[test]
fn no_replay_after_busy_or_disconnect() {
    let (tx, rx) = mpsc::channel();
    let mut s = St {
        x6: true,
        on: true,
        both: true,
        mode: Some("PHOTO_SINGLE".into()),
        vals: Some("PHOTO_SINGLE".into()),
        ..Default::default()
    };
    s.o.video_mode = pb::VideoMode::VideoNone as i32;
    s.o.battery = Some(pb::Battery {
        level: 90,
        scale: 0,
        ..Default::default()
    });
    s.po.format = 3;
    let mut seq = Sequence::default();
    seq.live_pair(&s, 4);
    seq.tick(&s, 4, &tx);
    let Cmd::Ask { n, .. } = rx.try_recv().unwrap() else {
        panic!()
    };
    seq.tick(&s, 4, &tx);
    assert!(rx.try_recv().is_err());
    s.out = Some((n, Out::Sent(None)));
    seq.tick(&s, 4, &tx);
    seq.run.as_mut().unwrap().due = Instant::now();
    s.cap = 4;
    seq.tick(&s, 4, &tx);
    assert!(seq.active() && rx.try_recv().is_err());
    s.cap = 0;
    seq.tick(&s, 5, &tx);
    assert!(!seq.active() && rx.try_recv().is_err());
}

#[test]
fn x5_sequence_checks_photo_settings() {
    let mut s = St {
        on: true,
        x5_usb: true,
        both: true,
        mode: Some("PHOTO_SINGLE".into()),
        vals: Some("PHOTO_SINGLE".into()),
        ..Default::default()
    };
    s.o.lens = pb::Lens::Both as i32;
    s.o.video_mode = pb::VideoMode::VideoNone as i32;
    s.o.battery = Some(pb::Battery {
        level: 90,
        ..Default::default()
    });
    s.po.format = 3;
    s.po.timer = 5;
    assert!(Sequence::eligible(&s));
    s.po.photo_hdr = 1;
    assert!(!Sequence::eligible(&s));
    s.po.photo_hdr = 0;
    s.po.timer = 10;
    assert!(!Sequence::eligible(&s));
    s.po.timer = 0;
    assert!(Sequence::eligible(&s));
    s.x5_usb = false;
    assert!(!Sequence::eligible(&s));
}

#[test]
fn countdown_runs_once_on_the_responsible_device() {
    let mut s = St {
        x6: true,
        on: true,
        both: true,
        mode: Some("PHOTO_SINGLE".into()),
        vals: Some("PHOTO_SINGLE".into()),
        ..Default::default()
    };
    s.o.video_mode = pb::VideoMode::VideoNone as i32;
    s.o.lens = pb::Lens::Both as i32;
    s.o.battery = Some(pb::Battery {
        level: 90,
        ..Default::default()
    });
    s.po.timer = 5;
    s.po.format = 3;
    for x6 in [true, false] {
        s.x6 = x6;
        s.x5_usb = !x6;
        let mut seq = Sequence::default();
        let (tx, rx) = mpsc::channel();
        assert_eq!(desktop_timer(&s, "PHOTO_SINGLE"), if x6 { 0 } else { 5 });
        seq.live_pair(&s, 7);
        seq.tick(&s, 7, &tx);
        if !x6 {
            assert!(rx.try_recv().is_err());
            seq.run.as_mut().unwrap().due = Instant::now();
            seq.tick(&s, 7, &tx);
        }
        assert!(matches!(rx.try_recv(), Ok(Cmd::Ask { .. })));
        seq.tick(&s, 7, &tx);
        assert!(rx.try_recv().is_err());
    }
    assert_eq!(desktop_timer(&s, "PHOTO_INTERVAL"), 0);
    s.vals = Some("PHOTO_INTERVAL".into());
    s.x6 = true;
    assert_eq!(desktop_timer(&s, "PHOTO_INTERVAL"), 5);
}
