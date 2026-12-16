//! The capture worker: the notifications its state follows, and its guards against link's simulated camera, a camera
//! with a small `/CONF`, a capture state and a battery of the test's: settings only to values `/CONF` allows, the
//! shutter's explicit start and stop, no start at 5 % battery.

use super::*;
use link::Sim;
use prost::Message;
use std::sync::Mutex;

/// The notifications the status shows: capture state and time, battery (low), temperature, a stopped capture.
#[test]
fn notes() {
    use pb::CaptureState as C;
    let (tx, _rx) = mpsc::channel();
    let mut w = W {
        cam: None,
        sid: 0,
        st: St::default(),
        up: tx,
        wake: Box::new(|| {}),
        bad: false,
        retry: None,
        tees: Tees::default(),
    };
    let cap = |s: C, t| {
        Note::Capture(pb::CaptureNote {
            state: s as i32,
            elapsed: t,
        })
    };
    w.on(cap(C::Recording, 12));
    let s = w.st.since.unwrap().elapsed().as_secs_f64();
    assert!(running(w.st.cap) && (12.0..12.5).contains(&s), "{s}");
    w.on(Note::Battery(pb::Battery {
        level: 9,
        ..Default::default()
    }));
    assert!(camera::low(w.st.o.battery.as_ref().unwrap()));
    let t = pb::TempNote {
        level: pb::Temp::High as i32,
        celsius: 61,
    };
    w.on(Note::Temp(t));
    assert_eq!(w.st.temp, Some(t));
    w.on(cap(C::Idle, 0));
    assert!(!running(w.st.cap) && w.st.since.is_none());
    w.on(Note::Stopped(pb::StoppedNote {
        cause: pb::stopped_note::Cause::BatteryLow as i32,
    }));
    let (n, e) = w.st.note.clone().unwrap();
    assert!(e && n.contains("BatteryLow"), "{n}");
    assert_eq!(w.st.notes, 5);
    // photos and the self-timer leave the files alone; timelapses run until stopped
    assert!(!running(C::TakingPhoto as i32) && running(C::TimelapseRecording as i32));
}

/// A reload after the session closed (a release racing a notification's reload) notes nothing.
#[test]
fn closed_quietly() {
    let f = fake();
    let (w, c, _sim) = rig(&f);
    let st = run(&w, &f, Cmd::Note(Note::Temp(Default::default())), &[]).0;
    assert!(st.vals.is_some());
    c.close().wait().unwrap();
    let st = run(&w, &f, Cmd::Note(Note::Mode(Default::default())), &[]).0;
    // the reload ran (its values dropped first) and failed
    assert!(st.vals.is_none() && st.note.is_none(), "{:?}", st.note);
}

/// A `/CONF` of three modes: ISO depends on the exposure program (Auto only in FULL_AUTO), EV does not.
const CONF: &str = r#"{"Sphere06C": {
    "photo_sub_mode": ["PHOTO_SINGLE"],
    "video_sub_mode": ["VIDEO_NORMAL", "VIDEO_TIMELAPSE"],
    "live_sub_mode": [],
    "PHOTO_SINGLE": {},
    "VIDEO_NORMAL": {
        "exposure_program": {"depend_on": [], "list": {"default": ["FULL_AUTO", "MANUAL"]}},
        "exposure_iso": {"depend_on": ["exposure_program"],
            "list": {"FULL_AUTO": ["0"], "MANUAL": ["100", "400", "800"]}},
        "exposure_bias": {"depend_on": [], "list": {"default": ["-0.3", "0", "0.3"]}}
    },
    "VIDEO_TIMELAPSE": {}
}}"#;

/// The simulated camera's state: its mode (a video sub-mode, `None`: PHOTO_SINGLE), exposure program, capture state
/// (a start or stop changes it), battery, and every request.
struct Fake {
    video: Option<pb::VideoMode>,
    prog: pb::params::exposure::Program,
    state: pb::CaptureState,
    battery: pb::Battery,
    log: Vec<(u16, Vec<u8>)>,
    /// requests answered with status 500, or with bytes that do not decode
    refuse: Vec<u16>,
    junk: Vec<u16>,
}

type Shared = Arc<Mutex<Fake>>;

fn fake() -> Shared {
    Arc::new(Mutex::new(Fake {
        video: Some(pb::VideoMode::VideoNormal),
        prog: pb::params::exposure::Program::FullAuto,
        state: pb::CaptureState::Idle,
        battery: pb::Battery {
            level: 80,
            ..Default::default()
        },
        log: vec![],
        refuse: vec![],
        junk: vec![],
    }))
}

fn ok(m: impl Message) -> (u16, Vec<u8>) {
    (200, m.encode_to_vec())
}

/// The fake camera, and a capture worker on its session (its first report, with `/CONF` and the mode, taken).
fn rig(f: &Shared) -> (Worker, Camera, Sim) {
    let f2 = f.clone();
    let req = move |code: u16, b: &[u8]| {
        let mut f = f2.lock().unwrap();
        f.log.push((code, b.to_vec()));
        use pb::CaptureState as C;
        if f.refuse.contains(&code) {
            return (500, vec![]);
        }
        if f.junk.contains(&code) {
            return (200, vec![0xff; 3]);
        }
        match code {
            code::READ_SETTINGS => ok(pb::ReadSettingsReply {
                keys: vec![],
                settings: Some(pb::Settings {
                    video_mode: f.video.unwrap_or(pb::VideoMode::VideoNone) as i32,
                    lens: pb::Lens::Both as i32,
                    battery: Some(f.battery),
                    ..Default::default()
                }),
            }),
            code::CAPTURE_STATUS => ok(pb::CaptureStatusReply {
                status: Some(pb::CaptureStatus {
                    state: f.state as i32,
                    ..Default::default()
                }),
            }),
            code::READ_PARAMS => ok(pb::ReadParamsReply {
                keys: vec![],
                params: Some(pb::Params {
                    video_exposure: Some(pb::params::Exposure {
                        program: f.prog as i32,
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
            }),
            code::LOCATE_FILE => ok(pb::LocateFileReply {
                uri: "/CONF".into(),
                version: 71,
            }),
            code::START_RECORDING => {
                f.state = C::Recording;
                (200, vec![])
            }
            code::START_LAPSE => {
                f.state = C::TimelapseRecording;
                (200, vec![])
            }
            code::TAKE_PHOTO => ok(pb::TakePhotoReply {
                photo: Some(pb::PhotoFile {
                    uri: "/DCIM/Camera01/IMG_20261104_120000_00_002.insp".into(),
                    ..Default::default()
                }),
            }),
            code::STOP_RECORDING | code::STOP_LAPSE => {
                f.state = C::Idle;
                ok(pb::StopRecordingReply {
                    file: Some(pb::VideoFile {
                        uri: "/DCIM/Camera01/VID_20261104_120000_00_001.insv".into(),
                    }),
                })
            }
            _ => (200, vec![]),
        }
    };
    let files = |u: &str| (u == "/CONF").then(|| Arc::new(CONF.as_bytes().to_vec()));
    let (c, _ev, sim) = Camera::sim(req, files, 50_000_000).unwrap();
    let w = Worker::spawn(|| {});
    w.tx.send(Cmd::Cam(1, Some(c.clone()))).unwrap();
    let st = next(&w);
    assert!(st.conf.is_some() && st.mode.is_some(), "{:?}", st.note);
    (w, c, sim)
}

/// The worker's next report: the one after the command sent last.
fn next(w: &Worker) -> St {
    w.rx.recv_timeout(Duration::from_secs(10))
        .expect("no report")
        .1
}

/// `c` sent, the worker's report after it, and the requests of `codes` it made meanwhile.
fn run(w: &Worker, f: &Shared, c: Cmd, codes: &[u16]) -> (St, Vec<(u16, Vec<u8>)>) {
    let n = f.lock().unwrap().log.len();
    w.tx.send(c).unwrap();
    let st = next(w);
    let l = f.lock().unwrap().log[n..].to_vec();
    (st, l.into_iter().filter(|l| codes.contains(&l.0)).collect())
}

const WRITES: [u16; 2] = [code::WRITE_PARAMS, code::WRITE_SETTINGS];

/// A setting goes out only with a value its `/CONF` list allows given the values it depends on, as the screen offers
/// them: an allowed EV is written; an EV the list lacks, ISO 400 in FULL_AUTO (Auto only) and a mode the camera is
/// not in send nothing and say why; ISO 400 once the camera is in MANUAL is written.
#[test]
fn set_allowed() {
    let f = fake();
    let (w, c, _sim) = rig(&f);
    let (st, l) = run(
        &w,
        &f,
        Cmd::Set("exposure_bias".into(), "-0.3".into()),
        &WRITES,
    );
    let po = pb::Params {
        video_exposure: Some(pb::params::Exposure {
            program: 5,
            ..Default::default()
        }),
        ..Default::default()
    };
    let fm = pb::Profile::VideoNormal;
    let want = |s, v| match conf::write(s, v, &po, fm, false).unwrap() {
        Write::Photo(m) => m.encode_to_vec(),
        Write::Opts(m) => m.encode_to_vec(),
    };
    assert_eq!(l, [(code::WRITE_PARAMS, want(conf::Slot::Ev, "-0.3"))]);
    assert!(st.note.is_none(), "{:?}", st.note);
    assert_eq!(st.allowed("exposure_iso"), ["0"]);
    for (k, v) in [("exposure_bias", "-0.7"), ("exposure_iso", "400")] {
        let (st, l) = run(&w, &f, Cmd::Set(k.into(), v.into()), &WRITES);
        let (n, e) = st.note.clone().unwrap();
        println!("{k} {v}: {n}");
        assert!(l.is_empty() && e && n.contains("not allowed"), "{l:?} {n}");
    }
    // the camera switched to MANUAL (another client, its own buttons): the mode's values read again
    f.lock().unwrap().prog = pb::params::exposure::Program::Manual;
    w.tx.send(Cmd::Cam(1, Some(c.clone()))).unwrap();
    assert_eq!(next(&w).allowed("exposure_iso"), ["100", "400", "800"]);
    let (_, l) = run(
        &w,
        &f,
        Cmd::Set("exposure_iso".into(), "400".into()),
        &WRITES,
    );
    let q = pb::WriteParams::decode(&l[0].1[..]).unwrap();
    assert_eq!(q.params.unwrap().video_exposure.unwrap().iso, 400);
    // a mode without that setting (TIMELAPSE has none here)
    f.lock().unwrap().video = Some(pb::VideoMode::VideoTimelapse);
    w.tx.send(Cmd::Cam(1, Some(c.clone()))).unwrap();
    assert_eq!(next(&w).mode.as_deref(), Some("VIDEO_TIMELAPSE"));
    let (st, l) = run(
        &w,
        &f,
        Cmd::Set("exposure_bias".into(), "0".into()),
        &WRITES,
    );
    assert!(l.is_empty() && st.note.is_some_and(|n| n.1), "{l:?}");
    drop(w);
    c.close().wait().unwrap();
}

const SHUTTER: [u16; 5] = [
    code::TAKE_PHOTO,
    code::START_RECORDING,
    code::STOP_RECORDING,
    code::START_LAPSE,
    code::STOP_LAPSE,
];

/// The shutter says what it means and the worker looks at the camera's capture state first: a stop while it does not
/// record and a start while it does send nothing (a toggle would have gone the wrong way), the start and the stop
/// otherwise go out, the stop's clip noted; a photo in a video mode sends nothing; the same for a timelapse.
#[test]
fn start_stop() {
    let f = fake();
    let (w, c, _sim) = rig(&f);
    let codes = |l: Vec<(u16, Vec<u8>)>| l.into_iter().map(|x| x.0).collect::<Vec<_>>();
    // what went out, and the refusal's note (a note stays until the next one)
    let step = |cmd, want: &[u16], no: Option<&str>| {
        let (st, l) = run(&w, &f, cmd, &SHUTTER);
        let n = st.note.clone();
        println!("{:?} → {n:?}", codes(l.clone()));
        assert_eq!(codes(l), want);
        if let Some(s) = no {
            assert!(n.is_some_and(|n| n.1 && n.0.contains(s)), "{s}");
        }
        st
    };
    let (rec, stop) = (Some("captures already"), Some("nothing to stop"));
    step(Cmd::Stop, &[], stop);
    // the state follows the camera's notifications, which this one does not send: the worker asks it first
    step(Cmd::Start, &[code::START_RECORDING], None);
    step(Cmd::Start, &[], rec);
    step(Cmd::Shoot, &[], Some("nothing taken"));
    let st = step(Cmd::Stop, &[code::STOP_RECORDING], None);
    assert!(st.note.unwrap().0.starts_with("recorded /DCIM/"));
    // the camera started recording by itself (its button): a Start the screen sent before it knew sends nothing,
    // and the state shows the recording
    f.lock().unwrap().state = pb::CaptureState::Recording;
    let st = step(Cmd::Start, &[], rec);
    assert!(running(st.cap) && st.since.is_some());
    step(Cmd::Stop, &[code::STOP_RECORDING], None);
    step(Cmd::Stop, &[], stop);
    f.lock().unwrap().video = Some(pb::VideoMode::VideoTimelapse);
    w.tx.send(Cmd::Cam(1, Some(c.clone()))).unwrap();
    assert_eq!(next(&w).mode.as_deref(), Some("VIDEO_TIMELAPSE"));
    step(Cmd::Start, &[code::START_LAPSE], None);
    step(Cmd::Start, &[], rec);
    step(Cmd::Stop, &[code::STOP_LAPSE], None);
    step(Cmd::Stop, &[], stop);
    // a photo mode: the shutter takes one, start and stop send nothing
    f.lock().unwrap().video = None;
    w.tx.send(Cmd::Cam(1, Some(c.clone()))).unwrap();
    assert_eq!(next(&w).mode.as_deref(), Some("PHOTO_SINGLE"));
    step(Cmd::Start, &[], Some("no recording or timelapse mode"));
    step(Cmd::Shoot, &[code::TAKE_PHOTO], None);
    drop(w);
    c.close().wait().unwrap();
}

/// No recording or timelapse starts at 5 % battery or less unless the camera charges (the screen's Start disabled): the
/// level as the battery notification reports it, as the screen has it. A stop still goes out.
#[test]
fn battery_start() {
    use pb::battery::Power::{self, *};
    let f = fake();
    let (w, c, _sim) = rig(&f);
    let bat = |l: u32, p: Power| {
        let b = pb::Battery {
            level: l,
            power: p as i32,
            ..Default::default()
        };
        f.lock().unwrap().battery = b;
        w.tx.send(Cmd::Note(Note::Battery(b))).unwrap();
        assert!(next(&w).o.battery == Some(b));
    };
    for (l, p, ok) in [
        (5, Battery, false),
        (0, Battery, false),
        (6, Battery, true),
        (5, Adapter, true),
    ] {
        bat(l, p);
        assert_eq!(camera::empty(&f.lock().unwrap().battery), !ok);
        let (st, s) = run(&w, &f, Cmd::Start, &SHUTTER);
        println!("{l} % {p:?}: {:?}", st.note);
        assert_eq!(s.len(), ok as usize, "{l} % {p:?}");
        if ok {
            run(&w, &f, Cmd::Stop, &SHUTTER);
        } else {
            assert!(st.note.is_some_and(|n| n.1 && n.0.contains("5 %")));
        }
    }
    // a recording that runs at 5 % stops
    f.lock().unwrap().state = pb::CaptureState::Recording;
    bat(5, Battery);
    let (_, s) = run(&w, &f, Cmd::Stop, &SHUTTER);
    assert_eq!(s.len(), 1);
    // a timelapse is held to the same rule
    f.lock().unwrap().video = Some(pb::VideoMode::VideoTimelapse);
    w.tx.send(Cmd::Cam(1, Some(c.clone()))).unwrap();
    next(&w);
    let (_, s) = run(&w, &f, Cmd::Start, &SHUTTER);
    assert!(s.is_empty());
    drop(w);
    c.close().wait().unwrap();
}

/// An asked command's outcome comes in the report after it under its number, kept across sessions: a write sent, a
/// value refused, a mode, lens or sub-mode other than the one checked refused, a shutter refused or its photo or clip
/// named, a start; a mode or setting change while the camera captures sends nothing; a start sends nothing when the
/// capture state cannot be read, and one the camera refuses did not begin; an answer that does not decode a failure.
/// No session: nothing sent. The mode's values loaded name their mode.
#[test]
fn asked() {
    let f = fake();
    let (w, c, _sim) = rig(&f);
    let seen = |m: &str| {
        Some(Seen {
            mode: m.into(),
            both: true,
            known: true,
        })
    };
    let ask = |n, c: Cmd, s: Option<Seen>| {
        let (st, l) = run(
            &w,
            &f,
            Cmd::Ask {
                n,
                c: Box::new(c),
                seen: s,
            },
            &[WRITES.as_slice(), &SHUTTER, &[code::WRITE_SETTINGS]].concat(),
        );
        let (k, o) = st.out.clone().expect("an outcome");
        assert_eq!(k, n);
        println!("{n}: {o:?} {:?}", l.iter().map(|x| x.0).collect::<Vec<_>>());
        (st, o, l.len())
    };
    let no = |o: &Out, w: &str| matches!(o, Out::No(t) if t.contains(w));
    let (st, ..) = ask(0, Cmd::Mark, seen("PHOTO_SINGLE"));
    assert_eq!(st.vals.as_deref(), Some("VIDEO_NORMAL"));
    let set = || Cmd::Set("exposure_bias".into(), "0.3".into());
    assert_eq!(ask(1, set(), seen("VIDEO_NORMAL")).1, Out::Sent(None));
    let (_, o, n) = ask(2, Cmd::Set("exposure_bias".into(), "9".into()), None);
    assert!(no(&o, "not allowed") && n == 0, "{o:?}");
    let (_, o, n) = ask(3, set(), seen("PHOTO_SINGLE"));
    assert!(no(&o, "in VIDEO_NORMAL now") && n == 0, "{o:?}");
    let lens = Seen {
        both: false,
        ..seen("VIDEO_NORMAL").unwrap()
    };
    let (_, o, n) = ask(4, set(), Some(lens));
    assert!(no(&o, "lens or sub-mode") && n == 0, "{o:?}");
    let (_, o, n) = ask(5, Cmd::Shoot, None);
    assert!(no(&o, "nothing taken") && n == 0, "{o:?}");
    let (_, o, n) = ask(6, Cmd::Mode("VIDEO_NOSUCH".into()), None);
    assert!(matches!(&o, Out::No(_)) && n == 0, "{o:?}");
    // a start: its capture state unreadable, or refused by the camera: nothing began
    f.lock().unwrap().refuse = vec![code::CAPTURE_STATUS];
    let (_, o, n) = ask(7, Cmd::Start, None);
    assert!(no(&o, "nothing sent") && n == 0, "{o:?}");
    f.lock().unwrap().refuse = vec![code::START_RECORDING];
    let (st, o, _) = ask(8, Cmd::Start, None);
    assert!(no(&o, "refused the start") && !running(st.cap), "{o:?}");
    f.lock().unwrap().refuse.clear();
    assert_eq!(ask(9, Cmd::Start, None).1, Out::Sent(None));
    // capturing: no mode or setting change goes out, the camera's state read first
    for (k, c) in [(10, Cmd::Mode("VIDEO_TIMELAPSE".into())), (11, set())] {
        let (st, o, n) = ask(k, c, None);
        assert!(no(&o, "captures") && n == 0, "{o:?}");
        assert!(running(st.cap));
    }
    let (_, o, _) = ask(12, Cmd::Stop, None);
    assert!(
        matches!(&o, Out::Sent(Some(u)) if u.ends_with("_00_001.insv")),
        "{o:?}"
    );
    // kept across a session
    w.tx.send(Cmd::Cam(1, Some(c.clone()))).unwrap();
    assert_eq!(next(&w).out.map(|x| x.0), Some(12));
    // a photo mode: its photo named; an answer that does not decode a failure
    f.lock().unwrap().video = None;
    w.tx.send(Cmd::Cam(1, Some(c.clone()))).unwrap();
    next(&w);
    let (_, o, _) = ask(13, Cmd::Shoot, seen("PHOTO_SINGLE"));
    let u = "/DCIM/Camera01/IMG_20261104_120000_00_002.insp";
    assert_eq!(o, Out::Sent(Some(u.into())));
    f.lock().unwrap().junk = vec![code::TAKE_PHOTO];
    assert!(matches!(ask(14, Cmd::Shoot, None).1, Out::Failed(_)));
    drop(w);
    c.close().wait().unwrap();
    // no session
    let w = Worker::spawn(|| {});
    let c = Cmd::Ask {
        n: 15,
        c: Box::new(Cmd::Start),
        seen: None,
    };
    w.tx.send(c).unwrap();
    assert_eq!(
        next(&w).out,
        Some((15, Out::No("no camera session".into())))
    );
}

/// Explicitly opt in by naming the X5 modes. Creates real files and leaves them on the card.
/// Use the same command path as the desktop, then independently check status and the album.
#[test]
fn real_x5_shutters() {
    let Ok(selection) = std::env::var("X5_SHUTTERS") else {
        return;
    };
    check_shutters(&selection, false);
}

#[test]
fn real_x6_shutters() {
    if let Ok(selection) = std::env::var("X6_SHUTTERS") {
        check_shutters(&selection, true);
    }
}

fn check_shutters(selection: &str, x6: bool) {
    let modes: Vec<_> = selection.split(',').collect();
    let single = x6 && std::env::var("X6_REAR").as_deref() == Ok("1");
    let allowed: &[&str] = if single {
        &conf::X6_SINGLE
    } else if x6 {
        &conf::X6_SHOT
    } else {
        &conf::SWITCHED
    };
    assert!(modes.iter().all(|m| allowed.contains(m)));
    let (c, _events) = if x6 { Camera::x6_usb() } else { Camera::usb() }
        .wait()
        .unwrap();
    let id = c
        .settings(&[pb::Setting::Model, pb::Setting::Firmware])
        .wait()
        .unwrap();
    assert_eq!(id.model, if x6 { "Insta360 X6" } else { "Insta360 X5" });
    let (tx, _rx) = mpsc::channel();
    let mut w = W {
        tees: Default::default(),
        cam: None,
        sid: 0,
        st: St::default(),
        up: tx,
        wake: Box::new(|| {}),
        bad: false,
        retry: None,
    };
    w.cmd(Cmd::Cam(1, Some(c.clone())));
    let original = w.st.mode.clone().unwrap();
    assert!(conf::known(&w.st.o) && allowed.contains(&original.as_str()));
    let check = |s: &St| {
        assert_eq!(s.cap, 0);
        assert_eq!(
            s.o.lens(),
            if single {
                conf::x6_lens(false, s.mode.as_deref().unwrap()).unwrap()
            } else {
                pb::Lens::Both
            }
        );
        let b = s.o.battery.as_ref().unwrap();
        let card = s.o.storage.as_ref().unwrap();
        eprintln!(
            "{} {:?} battery {} free {} temp {}",
            id.firmware,
            s.mode,
            camera::battery(b),
            card.free,
            s.o.temp
        );
        assert!(b.level > 15 && card.card == pb::Card::Ok as i32 && card.free > 10_000_000_000);
    };
    check(&w.st);
    let list = || {
        c.files(pb::Media::VideoPhoto, pb::Volume::Camera)
            .wait()
            .unwrap()
    };
    let mut failed = vec![];
    for m in modes {
        assert!(
            w.st.conf
                .as_ref()
                .unwrap()
                .block(!single)
                .unwrap()
                .mode(m)
                .is_some()
        );
        let before = list();
        let mut started = false;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if m != original {
                assert!(matches!(w.act(Cmd::Mode(m.into())), Out::Sent(_)));
            }
            w.load();
            check(&w.st);
            assert_eq!(w.st.mode.as_deref(), Some(m));
            assert!(conf::known(&w.st.o));
            if conf::func(m).is_some() {
                assert_eq!(w.st.vals, w.st.mode);
            }
            let shot = conf::shot(m);
            let output = match shot {
                Shot::Photo(_) => w.act(Cmd::Shoot),
                Shot::Rec(_) | Shot::Lapse(_) => {
                    let start = w.act(Cmd::Start);
                    eprintln!("{m} start {start:?}");
                    started = matches!(start, Out::Sent(_));
                    assert!(started);
                    let secs = match m {
                        "PHOTO_STARLAPSE" => 35,
                        "VIDEO_LOOPRECORDING" | "VIDEO_DASHCAM" if x6 => 12,
                        "PHOTO_INTERVAL" | "VIDEO_TIMELAPSE" => 12,
                        _ => 4,
                    };
                    thread::sleep(Duration::from_secs(secs));
                    let status = c.capture_status().wait();
                    let stop = w.act(Cmd::Stop);
                    eprintln!("{m} status {status:?} stop {stop:?}");
                    let state = status.unwrap().state;
                    assert!(running(state));
                    if m == "VIDEO_SLOW_MOTION" {
                        assert_eq!(state, pb::CaptureState::SlowmoRecording as i32);
                    }
                    stop
                }
                Shot::None => unreachable!(),
            };
            eprintln!("{m} answer {output:?}");
            let Out::Sent(uri) = output else {
                panic!("capture refused")
            };
            for _ in 0..30 {
                thread::sleep(Duration::from_secs(1));
                // Saving an X6 loop can delay status beyond one USB timeout.
                // Only poll status again. Never repeat a shutter on this path.
                match c.capture_status().wait() {
                    Err(link::Error::Timeout) if x6 => continue,
                    Ok(x) if x.state == 0 => {}
                    Ok(_) => continue,
                    Err(e) => panic!("capture status after shutter: {e:?}"),
                }
                let after = list();
                assert!(
                    before.iter().all(|u| after.contains(u)),
                    "previous files missing"
                );
                let new: Vec<_> = after.iter().filter(|u| !before.contains(u)).collect();
                if new.is_empty() {
                    continue;
                }
                eprintln!("{m} {} new paths {:?}, idle", new.len(), new.first());
                if let Some(u) = &uri {
                    assert!(new.contains(&u))
                }
                assert!(new.iter().any(|u| !u.ends_with(".lrv")));
                return;
            }
            panic!("no saved file confirmed")
        }));
        if result.is_err() {
            failed.push(m);
            if started && running(c.capture_status().wait().unwrap().state) {
                eprintln!("cleanup {:?}", w.act(Cmd::Stop));
            }
        }
        for _ in 0..30 {
            if c.capture_status().wait().unwrap().state == 0 {
                break;
            }
            thread::sleep(Duration::from_secs(1));
        }
        assert_eq!(c.capture_status().wait().unwrap().state, 0);
        if m != original {
            assert!(matches!(w.act(Cmd::Mode(original.clone())), Out::Sent(_)))
        }
        w.load();
        assert_eq!(w.st.mode.as_ref(), Some(&original));
        check(&w.st);
        eprintln!("restored {original}");
        if !failed.is_empty() {
            break;
        }
    }
    c.close().wait().unwrap();
    assert!(failed.is_empty(), "unverified {failed:?}");
}

/// X5_CONTROL_CHECK=PHOTO_SINGLE,VIDEO_NORMAL etc. Real, reversible writes.
/// Exercise the preset command where supported. Never start a capture or modify media.
#[test]
fn real_x5_controls() {
    let Ok(selection) = std::env::var("X5_CONTROL_CHECK") else {
        return;
    };
    check_controls(&selection, false);
}

#[test]
fn real_x6_controls() {
    if let Ok(selection) = std::env::var("X6_CONTROL_CHECK") {
        check_controls(&selection, true);
    }
}

fn check_controls(selection: &str, x6: bool) {
    let modes: Vec<_> = selection.split(',').collect();
    let front = x6 && std::env::var("X6_FRONT").as_deref() == Ok("1");
    let single = front || x6 && std::env::var("X6_REAR").as_deref() == Ok("1");
    let allowed: &[&str] = if single {
        &conf::X6_SINGLE
    } else if x6 {
        &conf::X6_SWITCHED
    } else {
        &conf::SWITCHED
    };
    assert!(modes.iter().all(|m| allowed.contains(m)));
    let (c, _events) = if x6 { Camera::x6_usb() } else { Camera::usb() }
        .wait()
        .unwrap();
    let id = c
        .settings(&[pb::Setting::Model, pb::Setting::Firmware])
        .wait()
        .unwrap();
    assert_eq!(id.model, if x6 { "Insta360 X6" } else { "Insta360 X5" });
    let (tx, _rx) = mpsc::channel();
    let mut w = W {
        tees: Default::default(),
        cam: None,
        sid: 0,
        st: St::default(),
        up: tx,
        wake: Box::new(|| {}),
        bad: false,
        retry: None,
    };
    w.cmd(Cmd::Cam(1, Some(c.clone())));
    let original = w.st.mode.clone().unwrap();
    if front {
        assert_eq!(w.st.o.lens(), pb::Lens::Rear);
        assert_eq!(original, "PHOTO_SINGLE");
        assert!(matches!(w.act(Cmd::Lens(1, pb::Lens::Front)), Out::Sent(_)));
    }
    let ready = |s: &St, m: &str| {
        s.o.lens()
            == (if front {
                pb::Lens::Front
            } else if single {
                pb::Lens::Rear
            } else {
                pb::Lens::Both
            })
            && s.cap == 0
            && s.vals.as_deref() == Some(m)
            && s.mode.as_deref() == Some(m)
            && conf::known(&s.o)
    };
    assert!(ready(&w.st, &original) && allowed.contains(&original.as_str()));
    eprintln!("{} starting in {original}", id.firmware);
    let mut failures = vec![];
    let mut count = 0;
    for m in modes {
        if m != original {
            let out = w.act(Cmd::Mode(m.into()));
            eprintln!("switch {m} {out:?}");
        }
        w.load();
        let mut restored = ready(&w.st, m);
        if restored {
            let cf = w.st.conf.clone().unwrap();
            let md = cf.block(!single).unwrap().mode(m).unwrap();
            let snapshot = |s: &St| -> Values {
                conf::KEYS
                    .into_iter()
                    .filter_map(|(k, _, _)| Some((k.to_string(), s.cur(md, k)?)))
                    .collect()
            };
            let before = snapshot(&w.st);
            eprintln!("{m} {before:?}");
            if x6 && std::env::var("X6_PRO_CHECK").as_deref() == Ok("1") {
                let mut profiles = vec![
                    vec![
                        ("exposure_program", "MANUAL"),
                        ("exposure_iso", "400"),
                        ("exposure_shutter_speed", "1/100"),
                    ],
                    vec![("exposure_bias", "0.3"), ("video_iso_top_limit", "800")],
                ];
                if m == "PHOTO_SINGLE" {
                    profiles.push(vec![
                        ("photo_resolution", "7776_3888"),
                        ("hdr_photo_mode", "AEB"),
                        ("aeb_capture_num", "5"),
                        ("raw_capture_type", "PURESHOT_RAW"),
                    ]);
                }
                if m == "VIDEO_NORMAL" {
                    profiles.push(vec![("record_resolution", "7680_3840_25")]);
                }
                for changes in profiles {
                    let Some(saved) = w.st.preset() else {
                        restored = false;
                        break;
                    };
                    let target = changes
                        .into_iter()
                        .map(|(k, v)| (k.to_owned(), v.to_owned()))
                        .collect::<Values>();
                    let applied = w.act(Cmd::Preset(1, saved.clone(), target.clone()));
                    w.load();
                    let ok = matches!(applied, Out::Sent(_))
                        && target
                            .iter()
                            .all(|(k, v)| w.st.cur(md, k).as_ref() == Some(v));
                    // The camera keeps its bracket count even when HDR is off. Restore
                    // it before leaving AEB, while the control is still available.
                    if target.contains_key("aeb_capture_num")
                        && let Some(n) = before.get("aeb_capture_num")
                    {
                        eprintln!(
                            "brackets {:?}",
                            w.act(Cmd::Set("aeb_capture_num".into(), n.clone()))
                        );
                    }
                    if let Some(now) = w.st.preset() {
                        let undo = w.act(Cmd::Preset(1, now, saved.values));
                        eprintln!("restore {undo:?}");
                    }
                    w.load();
                    restored = ready(&w.st, m) && snapshot(&w.st) == before;
                    eprintln!("pro {m} {target:?} {applied:?} ok={ok} restored={restored}");
                    if !ok || !restored {
                        failures.push(format!("{m} {target:?}"));
                    }
                    if !restored {
                        eprintln!("after {:?}", snapshot(&w.st));
                        break;
                    }
                    count += 1;
                }
            }
            let extra = std::env::var("X5_CONTROL_EXTRA").as_deref() == Ok("1");
            let keys: &[&str] =
                if !restored || (x6 && std::env::var("X6_PRO_CHECK").as_deref() == Ok("1")) {
                    &[]
                } else if single {
                    match m {
                        "PHOTO_SINGLE" => &[
                            "photography_self_timer",
                            "hdr_photo_mode",
                            "raw_capture_type",
                            "exposure_bias",
                            "video_iso_top_limit",
                        ],
                        "VIDEO_NORMAL" => {
                            &["exposure_bias", "video_iso_top_limit", "record_resolution"]
                        }
                        "VIDEO_PURE" => &["white_balance"],
                        _ => &[],
                    }
                } else if x6 {
                    &["white_balance", "photography_self_timer"]
                } else if extra {
                    match m {
                        "PHOTO_STARLAPSE" => {
                            &["exposure_iso", "exposure_shutter_speed", "exposure_bias"]
                        }
                        "PHOTO_SINGLE" => &["photo_resolution", "hdr_photo_mode"],
                        "VIDEO_NORMAL" => &[
                            "hdr_switch",
                            "p3_switch",
                            "i_log_switch",
                            "record_resolution",
                        ],
                        _ => &[],
                    }
                } else {
                    &[
                        "white_balance",
                        "photography_self_timer",
                        "exposure_bias",
                        "color_mode",
                        "video_iso_top_limit",
                        "accelerate_frequency",
                        "burst_capture_params",
                    ]
                };
            for &key in keys {
                if !ready(&w.st, m) || w.st.o.battery.as_ref().is_none_or(|b| b.level < 15) {
                    failures.push(format!("not ready in {m}"));
                    break;
                }
                let Some(old) = before.get(key) else { continue };
                let values = w.st.allowed(key);
                if !values.contains(old) {
                    continue;
                }
                let valid = |v: &str| {
                    conf::write(
                        conf::slot(key).unwrap(),
                        v,
                        &w.st.po,
                        conf::func(m).unwrap(),
                        conf::photo(m),
                    )
                    .is_some()
                };
                if !valid(old) {
                    continue;
                }
                let Some(new) = values
                    .iter()
                    .filter(|v| *v != old && valid(v))
                    .min_by_key(|v| {
                        let target = match key {
                            "white_balance" => 5000.,
                            "exposure_bias" if extra => -0.3,
                            "exposure_bias" => 0.3,
                            "exposure_iso" => 800.,
                            "exposure_shutter_speed" => 15.,
                            "photography_self_timer" => 2.,
                            "video_iso_top_limit" => 800.,
                            _ => 0.,
                        };
                        ((v.parse::<f64>().unwrap_or_default() - target).abs() * 100.) as u32
                    })
                else {
                    continue;
                };
                let preset = w.st.preset().filter(|p| p.values.contains_key(key));
                let apply = |w: &mut W, value: &String| {
                    if let Some(p) = &preset {
                        let mut target = p.values.clone();
                        target.insert(key.into(), value.clone());
                        if let Some(now) = w.st.preset() {
                            return w.act(Cmd::Preset(1, now, target));
                        }
                    }
                    w.act(Cmd::Set(key.into(), value.clone()))
                };
                let sent = apply(&mut w, new);
                w.load();
                if w.st.cur(md, key).as_ref() != Some(new) {
                    thread::sleep(Duration::from_millis(650));
                    w.load();
                }
                let got = w.st.cur(md, key);
                let changed = matches!(sent, Out::Sent(_)) && got.as_ref() == Some(new);
                if ready(&w.st, m) && snapshot(&w.st) != before {
                    let undo = apply(&mut w, old);
                    eprintln!("restore {key} {undo:?}");
                }
                w.load();
                // A timed-out X6 write can leave the changed value in place. Retry
                // restoration only after confirming the same idle mode and test value.
                if x6 && ready(&w.st, m) && w.st.cur(md, key).as_ref() == Some(new) {
                    thread::sleep(Duration::from_millis(800));
                    w.load();
                    if ready(&w.st, m) && w.st.cur(md, key).as_ref() == Some(new) {
                        eprintln!("retry restore {key} {:?}", apply(&mut w, old));
                        w.load();
                    }
                }
                restored = ready(&w.st, m) && snapshot(&w.st) == before;
                eprintln!(
                    "checked {m} {key} {old} -> {new} read {got:?} sent {sent:?} preset={} restored={restored}",
                    preset.is_some()
                );
                if !changed || !restored {
                    failures.push(format!("{m}/{key}"))
                } else {
                    count += 1
                }
                if !restored {
                    eprintln!("after {:?}", snapshot(&w.st));
                    break;
                }
            }
        }
        if c.capture_status().wait().unwrap().state == 0 && w.st.mode.as_ref() != Some(&original) {
            let _ = w.act(Cmd::Mode(original.clone()));
        }
        w.load();
        assert!(ready(&w.st, &original), "original mode not restored");
        if !restored {
            failures.push(format!("check {m}"));
            break;
        }
    }
    if front {
        assert!(matches!(w.act(Cmd::Lens(1, pb::Lens::Rear)), Out::Sent(_)));
        assert_eq!(w.st.o.lens(), pb::Lens::Rear);
    }
    eprintln!("{count} round trips, final mode {original}, idle");
    c.close().wait().unwrap();
    assert!(failures.is_empty() && count > 0, "{failures:?}");
}

#[test]
fn instaframe_resolution_guard() {
    let key = conf::Key {
        name: "record_resolution".into(),
        dep: vec![],
        list: vec![("default".into(), vec!["5760_2880_30_plus".into()])],
    };
    let mut md = conf::Mode {
        name: "VIDEO_GIMBAL".into(),
        keys: vec![key],
    };
    let mut st = St {
        both: true,
        ..Default::default()
    };
    assert!(st.choices(&md, &md.keys[0]).is_empty());
    st.x6 = true;
    assert_eq!(st.choices(&md, &md.keys[0]).len(), 1);
    st.x6 = false;
    md.name = "VIDEO_NORMAL".into();
    assert_eq!(st.choices(&md, &md.keys[0]).len(), 1);
}

#[test]
fn x6_stop_retry_requires_mode_and_progress() {
    use pb::{CaptureState as C, RecordMode as R};
    let status = |state: C, elapsed| pb::CaptureStatus {
        state: state as i32,
        elapsed,
    };
    for (mode, state) in [
        (R::Looprecording, C::LoopRecording),
        (R::Super, C::SuperRecording),
    ] {
        let before = status(state, 3);
        assert!(retry_x6_stop(mode, &before, &status(state, 14)));
        for after in [
            status(state, 3),
            status(state, 1),
            status(C::Idle, 0),
            status(C::Recording, 14),
        ] {
            assert!(!retry_x6_stop(mode, &before, &after));
        }
        assert!(!retry_x6_stop(R::Normal, &before, &status(state, 14)));
    }
    assert!(!retry_x6_stop(
        R::Super,
        &status(C::LoopRecording, 3),
        &status(C::LoopRecording, 14)
    ));
}

#[test]
fn x6_single_lens_guards() {
    use pb::{Lens::*, PhotoMode, VideoMode};
    let mut o = pb::Settings {
        lens: Rear as i32,
        photo_mode: PhotoMode::PhotoNone as i32,
        video_mode: VideoMode::VideoNormal as i32,
        ..Default::default()
    };
    assert!(conf::x6_active(&o, "VIDEO_NORMAL"));
    assert!(!conf::x6_active(&o, "VIDEO_PURE"));
    o.photo_mode = 0;
    assert!(!conf::x6_active(&o, "VIDEO_NORMAL"));
    o.video_mode = VideoMode::VideoNone as i32;
    assert!(conf::x6_active(&o, "PHOTO_SINGLE"));
    o.lens = Front as i32;
    assert!(conf::x6_active(&o, "PHOTO_SINGLE"));
    o.photo_mode = PhotoMode::PhotoNone as i32;
    o.video_mode = VideoMode::VideoGimbal as i32;
    assert!(conf::x6_active(&o, "VIDEO_GIMBAL"));
    for lens in [Both as i32, Rear as i32, 999] {
        o.lens = lens;
        assert!(!conf::x6_active(&o, "VIDEO_GIMBAL"));
    }
    assert!(conf::x6_control(false, "VIDEO_PURE", "white_balance"));
    assert!(conf::x6_control(false, "PHOTO_SINGLE", "raw_capture_type"));
    for m in conf::X6_SINGLE {
        for key in [
            "exposure_program",
            "exposure_iso",
            "exposure_shutter_speed",
            "iq_color_mode",
            "sharpness_level",
        ] {
            assert_eq!(
                conf::x6_control(false, m, key),
                matches!(m, "VIDEO_NORMAL" | "VIDEO_SUPER")
                    && matches!(
                        key,
                        "exposure_program" | "exposure_iso" | "exposure_shutter_speed"
                    )
            );
        }
    }
    assert!(conf::x6_lens(false, "VIDEO_DASHCAM").is_none());
    assert!(conf::x6_lens(true, "VIDEO_SUPER").is_none());
}

#[test]
fn x6_reversible_resolutions_and_hdr() {
    let mut st = St {
        x6: true,
        both: false,
        mode: Some("VIDEO_NORMAL".into()),
        ..Default::default()
    };
    let key = conf::Key {
        name: "record_resolution".into(),
        dep: vec![],
        list: vec![(
            "default".into(),
            [
                "3840_2160_24",
                "3840_2160_25",
                "3840_2160_30",
                "3840_2160_48",
                "3840_2160_50",
                "3840_2160_60",
                "3840_2160_120",
                "7680_3840_50",
            ]
            .map(str::to_owned)
            .to_vec(),
        )],
    };
    let md = conf::Mode {
        name: "VIDEO_NORMAL".into(),
        keys: vec![key],
    };
    st.po.resolution = 402;
    assert!(st.choices(&md, &md.keys[0]).is_empty());
    for code in [23, 24, 48, 49, 92] {
        st.po.resolution = code;
        let choices = st.choices(&md, &md.keys[0]);
        assert_eq!(
            choices,
            [
                "3840_2160_24",
                "3840_2160_25",
                "3840_2160_30",
                "3840_2160_50",
                "3840_2160_60"
            ]
        );
        assert!(choices.contains(&st.cur(&md, "record_resolution").unwrap()));
    }
    st.both = true;
    assert!(st.choices(&md, &md.keys[0]).is_empty());
    st.po.resolution = 402;
    assert_eq!(st.choices(&md, &md.keys[0]), ["7680_3840_50"]);
    let mut md = md;
    md.keys[0].list[0].1.push("3840_1920_30".into());
    st.po.resolution = 0;
    assert!(st.choices(&md, &md.keys[0]).is_empty());
    st.param_keys.push(pb::Param::Resolution as i32);
    assert_eq!(
        st.choices(&md, &md.keys[0]),
        ["7680_3840_50", "3840_1920_30"]
    );
    st.both = false;
    st.mode = Some("PHOTO_SINGLE".into());
    let key = conf::Key {
        name: "hdr_photo_mode".into(),
        dep: vec![],
        list: vec![(
            "default".into(),
            ["OFF", "ON", "AEB"].map(str::to_owned).to_vec(),
        )],
    };
    let md = conf::Mode {
        name: "PHOTO_SINGLE".into(),
        keys: vec![key],
    };
    assert_eq!(st.choices(&md, &md.keys[0]), ["OFF", "ON"]);
}

#[test]
fn x6_recording_lens_requires_matching_profile_and_permission() {
    use pb::{CaptureState as C, Lens::*};
    let profile = |permission: &str| {
        let json=r#"{"Fisheyes01F":{"video_sub_mode":["VIDEO_NORMAL"],"VIDEO_NORMAL":{"record_resolution":{"list":{"default":["3840_2160_24","3840_2160_25","3840_2160_30","3840_2160_50","3840_2160_60","3840_2160_120","3840_2160_100","2160_3840_30","3840_2880_25"]}},"recording_switch_lens":{"depend_on":["record_resolution"],"list":{"default":["true"],"3840_2160_30":["ALLOW"]}}}}}"#.replace("ALLOW",permission);
        Some(Arc::new(Conf::parse(37, json.as_bytes()).unwrap()))
    };
    let mut s = St {
        x6: true,
        both: false,
        mode: Some("VIDEO_NORMAL".into()),
        vals: Some("VIDEO_NORMAL".into()),
        cap: C::Recording as i32,
        conf: profile("true"),
        ..Default::default()
    };
    s.o.photo_mode = pb::PhotoMode::PhotoNone as i32;
    s.o.video_mode = pb::VideoMode::VideoNormal as i32;
    s.o.lens = Rear as i32;
    s.po.resolution = 24;
    assert_eq!(s.recording_lens(), Some(Front));
    s.o.lens = Front as i32;
    assert_eq!(s.recording_lens(), Some(Rear));
    for l in [Both as i32, 999] {
        s.o.lens = l;
        assert_eq!(s.recording_lens(), None);
    }
    s.o.lens = Rear as i32;
    for state in [C::Idle, C::PureRecording, C::LoopRecording] {
        s.cap = state as i32;
        assert_eq!(s.recording_lens(), None);
    }
    s.cap = C::Recording as i32;
    for res in [49, 48, 24, 92, 23] {
        s.po.resolution = res;
        assert_eq!(s.recording_lens(), Some(Front));
    }
    s.param_keys = vec![
        pb::Param::Horizon as i32,
        pb::Param::Resolution as i32,
        pb::Param::ColorMode as i32,
    ];
    for (code, value) in [
        (124, "2160_3840_30"),
        (204, "3840_2880_25"),
        (214, "3840_2160_120"),
        (220, "3840_2160_100"),
    ] {
        s.po.resolution = code;
        s.po.color_mode = Some(2);
        assert_eq!(s.recording_lens(), Some(Front));
        assert!(s.allowed("record_resolution").iter().any(|v| v == value));
        s.po.horizon = 1;
        assert_eq!(s.recording_lens(), None);
        s.po.horizon = 0;
        s.po.color_mode = Some(5);
        assert_eq!(s.recording_lens(), None);
        assert_eq!(
            s.allowed("record_resolution").iter().any(|v| v == value),
            code < 214
        );
    }
    s.po.color_mode = Some(2);
    s.param_keys.clear();
    for res in [214, 402, 999] {
        s.po.resolution = res;
        assert_eq!(s.recording_lens(), None);
    }
    s.po.resolution = 24;
    s.vals = None;
    assert_eq!(s.recording_lens(), None);
    s.vals = s.mode.clone();
    s.conf = profile("false");
    assert_eq!(s.recording_lens(), None);
    s.conf = None;
    assert_eq!(s.recording_lens(), None);
}

#[test]
fn x6_video_options_require_current_reported_fields() {
    use VideoOption::*;
    use pb::{Lens::*, Param as P};
    let mut s = St {
        x6: true,
        mode: Some("VIDEO_NORMAL".into()),
        vals: Some("VIDEO_NORMAL".into()),
        conf: Some(Arc::new(Conf {
            version: 37,
            ..Default::default()
        })),
        ..Default::default()
    };
    s.o.photo_mode = pb::PhotoMode::PhotoNone as i32;
    s.o.lens = Rear as i32;
    s.po.resolution = 24;
    s.po.zoom = 1.2000000476837158;
    assert_eq!(s.video_option(Zoom(10)), None);
    s.param_keys = vec![
        P::Zoom as i32,
        P::Resolution as i32,
        P::Sharpness as i32,
        P::Hdr as i32,
    ];
    assert_eq!(s.video_option(Zoom(10)), Some(Zoom(12)));
    assert_eq!(s.video_option(Zoom(11)), None);
    s.po.exposure_control = Some(1);
    s.po.dark_eis = Some(false);
    s.po.video_exposure = Some(pb::params::Exposure {
        program: 5,
        ..Default::default()
    });
    assert_eq!(s.video_option(Pro(true)), None);
    s.param_keys.extend([
        P::VideoExposure as i32,
        P::ExposureControl as i32,
        P::DarkEis as i32,
    ]);
    assert_eq!(s.video_option(Pro(true)), Some(Pro(false)));
    assert_eq!(s.video_option(DarkEis(true)), Some(DarkEis(false)));
    s.po.exposure_control = Some(2);
    assert_eq!(s.video_option(Pro(false)), None);
    s.po.video_exposure.as_mut().unwrap().program = 3;
    assert_eq!(s.video_option(Pro(false)), Some(Pro(true)));
    assert_eq!(s.video_option(DarkEis(true)), None);
    s.po.resolution = 23;
    assert_eq!(s.video_option(Pro(false)), None);
    s.po.resolution = 24;
    s.po.color_mode = Some(2);
    assert_eq!(s.video_option(DolbyVision), None);
    s.param_keys.push(P::ColorMode as i32);
    assert_eq!(s.video_option(DolbyVision), None);
    s.param_keys.push(P::Horizon as i32);
    assert_eq!(s.video_option(DolbyVision), Some(Normal));
    assert_eq!(s.video_option(ILog), None);
    assert_eq!(Normal.value(false).1.color_mode, Some(2));
    s.po.zoom = 1.;
    s.po.view_angle = Some(110);
    assert_eq!(s.video_option(Angle(88)), None);
    s.param_keys.push(P::ViewAngle as i32);
    assert_eq!(s.video_option(Angle(88)), Some(Angle(110)));
    assert_eq!(s.video_option(Angle(90)), None);
    assert_eq!(s.video_option(Horizon(true)), Some(Horizon(false)));
    s.po.horizon = 1;
    assert_eq!(s.video_option(Angle(154)), None);
    assert_eq!(s.video_option(Horizon(false)), Some(Horizon(true)));
    s.po.horizon = 0;
    s.po.view_angle = Some(88);
    assert_eq!(s.video_option(Horizon(true)), None);
    s.po.zoom = 1.2;
    assert_eq!(s.video_option(Angle(110)), None);
    s.po.color_mode = Some(1);
    assert_eq!(s.video_option(DolbyVision), None);
    s.po.color_mode = Some(5);
    s.cap = 1;
    assert_eq!(s.video_option(Normal), None);

    assert_eq!(s.video_option(Zoom(10)), None);
    s.cap = 0;
    s.o.lens = Front as i32;
    assert_eq!(s.video_option(Normal), Some(DolbyVision));
    for r in [23, 24, 48, 49, 92, 122, 123, 124, 125, 126, 203, 204, 205] {
        s.po.resolution = r;
        assert_eq!(s.video_option(Normal), Some(DolbyVision));
        assert_eq!(s.video_option(ILog), None);
    }
    s.po.horizon = 1;
    assert_eq!(s.video_option(Normal), None);
    s.po.horizon = 0;
    s.po.resolution = 214;
    assert_eq!(s.video_option(Normal), None);
    s.po.resolution = 24;
    assert_eq!(s.video_option(Zoom(10)), None);
    s.o.lens = Both as i32;
    s.both = true;
    assert_eq!(s.video_option(Normal), None);
    assert_eq!(s.video_option(Hdr(true)), None);
    s.po.resolution = 402;
    for res in [0, 11, 12, 97, 98, 165, 166, 167, 208, 402] {
        s.po.resolution = res;
        for (option, id) in [(Normal, 1), (ILog, 2), (DolbyVision, 5)] {
            s.po.color_mode = Some(id);
            assert_eq!(s.video_option(Normal), Some(option));
            assert_eq!(option.value(true).1.color_mode, Some(id));
        }
    }
    s.o.firmware = "v1.4.165".into();
    for res in [0, 167] {
        s.po.resolution = res;
        s.po.color_mode = Some(1);
        assert_eq!(s.video_option(Hdr(true)), Some(Hdr(false)));
        s.po.hdr = true;
        assert_eq!(s.video_option(Hdr(false)), Some(Hdr(true)));
        s.po.hdr = false;
        for key in [P::ColorMode, P::Resolution, P::Hdr] {
            s.param_keys.retain(|&v| v != key as i32);
            assert_eq!(s.video_option(Hdr(true)), None);
            s.param_keys.push(key as i32);
        }
        for color in [None, Some(2), Some(5)] {
            s.po.color_mode = color;
            assert_eq!(s.video_option(Hdr(true)), None);
        }
    }
    s.po.resolution = 402;
    s.po.color_mode = None;
    assert_eq!(s.video_option(ILog), None);
    assert_eq!(s.video_option(Hdr(true)), Some(Hdr(false)));
    assert_eq!(s.video_option(Sharpness(2)), None);
    s.po.video_exposure = Some(Default::default());
    assert_eq!(s.video_option(Sharpness(2)), Some(Sharpness(0)));
    s.vals = None;
    assert_eq!(s.video_option(Hdr(true)), None);
}

#[test]
fn real_x6_color() {
    let sphere = std::env::var("X6_COLOR").as_deref() == Ok("360");
    if !sphere && std::env::var("X6_COLOR").as_deref() != Ok("1") {
        return;
    }
    use VideoOption::{DolbyVision, ILog, Normal};
    use pb::Lens::{Front, Rear};
    let (c, _events) = Camera::x6_usb().wait().unwrap();
    let (up, _rx) = mpsc::channel();
    let mut w = W {
        tees: Default::default(),
        cam: None,
        sid: 0,
        st: St::default(),
        up,
        wake: Box::new(|| {}),
        bad: false,
        retry: None,
    };
    w.cmd(Cmd::Cam(1, Some(c.clone())));
    let start = w.st.o.lens();
    if sphere {
        assert_eq!(start, pb::Lens::Both);
        let initial = w.st.video_option(Normal).unwrap();
        let mut ok = true;
        for next in [Normal, ILog, DolbyVision, initial] {
            let Some(old) = w.st.video_option(Normal) else {
                ok = false;
                break;
            };
            if old == next {
                continue;
            }
            let result = w.act(Cmd::VideoOption(1, start, old, next));
            w.load();
            eprintln!("{next:?} {result:?} read {:?}", w.st.po.color_mode);
            ok &= matches!(result, Out::Sent(_)) && w.st.video_option(next) == Some(next);
        }
        c.close().wait().unwrap();
        assert!(ok);
        return;
    }
    assert!(matches!(start, Front | Rear));
    assert_eq!(w.st.video_option(DolbyVision), Some(Normal));
    let mut ok = true;
    for lens in [start, if start == Rear { Front } else { Rear }] {
        if lens != start && !matches!(w.act(Cmd::Lens(1, lens)), Out::Sent(_)) {
            ok = false;
            break;
        }
        if w.st.video_option(DolbyVision) != Some(Normal) {
            ok = false;
            break;
        }
        for (old, new) in [(Normal, DolbyVision), (DolbyVision, Normal)] {
            let result = w.act(Cmd::VideoOption(1, lens, old, new));
            w.load();
            eprintln!(
                "{lens:?} profile={new:?} {result:?} read {:?}",
                w.st.po.color_mode
            );
            ok &= matches!(result, Out::Sent(_)) && w.st.video_option(new) == Some(new);
        }
        if !ok {
            break;
        }
    }
    if w.st.o.lens() != start {
        w.act(Cmd::Lens(1, start));
    }
    w.load();
    ok &= w.st.o.lens() == start && w.st.video_option(Normal) == Some(Normal);
    c.close().wait().unwrap();
    assert!(ok);
}

#[test]
fn real_x6_video_options() {
    if std::env::var("X6_VIDEO_OPTIONS").as_deref() != Ok("1") {
        return;
    }
    use VideoOption::*;
    use pb::Lens::{Both, Rear};
    let (c, _events) = Camera::x6_usb().wait().unwrap();
    let (up, _rx) = mpsc::channel();
    let mut w = W {
        tees: Default::default(),
        cam: None,
        sid: 0,
        st: St::default(),
        up,
        wake: Box::new(|| {}),
        bad: false,
        retry: None,
    };
    w.cmd(Cmd::Cam(1, Some(c.clone())));
    assert!(
        w.st.x6
            && w.st.cap == 0
            && w.st.o.lens() == Rear
            && w.st.mode.as_deref() == Some("PHOTO_SINGLE")
    );
    let mut ok = true;
    for (lens, options) in [
        (Rear, &[Zoom(12)][..]),
        (Both, &[Sharpness(0), Sharpness(2), Hdr(true)][..]),
    ] {
        if w.st.o.lens() != lens {
            assert!(matches!(w.act(Cmd::Lens(1, lens)), Out::Sent(_)))
        }
        assert!(matches!(
            w.act(Cmd::Mode("VIDEO_NORMAL".into())),
            Out::Sent(_)
        ));
        for &target in options {
            let Some(old) = w.st.video_option(target) else {
                ok = false;
                break;
            };
            let sent = w.act(Cmd::VideoOption(1, lens, old, target));
            w.load();
            let changed = w.st.video_option(target) == Some(target);
            if changed {
                w.act(Cmd::VideoOption(1, lens, target, old));
            }
            w.load();
            let restored = w.st.video_option(target) == Some(old);
            eprintln!("{lens:?} {target:?} {sent:?} changed={changed} restored={restored}");
            ok &= changed && restored && matches!(sent, Out::Sent(_));
            if !restored {
                break;
            }
        }
        assert!(matches!(
            w.act(Cmd::Mode("PHOTO_SINGLE".into())),
            Out::Sent(_)
        ));
        if !ok {
            break;
        }
    }
    if w.st.o.lens() != Rear {
        assert!(matches!(w.act(Cmd::Lens(1, Rear)), Out::Sent(_)))
    }
    assert!(w.st.cap == 0 && w.st.o.lens() == Rear && w.st.mode.as_deref() == Some("PHOTO_SINGLE"));
    c.close().wait().unwrap();
    assert!(ok);
}

#[test]
fn real_x6_rates_and_intervals() {
    if std::env::var("X6_INTERVAL_TEST").as_deref() != Ok("1") {
        return;
    }
    use pb::Lens::{Both, Rear};
    let (c, _events) = Camera::x6_usb().wait().unwrap();
    let (up, _rx) = mpsc::channel();
    let mut w = W {
        tees: Default::default(),
        cam: None,
        sid: 0,
        st: St::default(),
        up,
        wake: Box::new(|| {}),
        bad: false,
        retry: None,
    };
    w.cmd(Cmd::Cam(1, Some(c.clone())));
    assert!(
        w.st.x6
            && w.st.cap == 0
            && w.st.o.lens() == Rear
            && w.st.mode.as_deref() == Some("PHOTO_SINGLE")
    );
    let mut ok = true;
    for (m, lens) in [
        ("VIDEO_PURE", Rear),
        ("VIDEO_LOOPRECORDING", Rear),
        ("VIDEO_SLOW_MOTION", Both),
        ("PHOTO_INTERVAL", Both),
        ("VIDEO_TIMELAPSE", Both),
    ] {
        if w.st.o.lens() != lens {
            assert!(matches!(w.act(Cmd::Lens(1, lens)), Out::Sent(_)))
        }
        assert!(matches!(w.act(Cmd::Mode(m.into())), Out::Sent(_)));
        if let Shot::Lapse(mode) = conf::shot(m) {
            let options = w.st.spacing();
            eprintln!("{m} {options:?} {:?}", w.st.lapse);
            let old = w.st.lapse.unwrap();
            ok &= options.len() >= 3;
            for ms in options {
                if ms == old.interval_ms {
                    continue;
                }
                let sent = w.act(Cmd::LapseSpacing(1, mode, old.interval_ms, ms));
                w.load();
                let changed = w.st.lapse.is_some_and(|x| x.interval_ms == ms);
                if changed {
                    w.act(Cmd::LapseSpacing(1, mode, ms, old.interval_ms));
                }
                w.load();
                eprintln!("{m} {ms} {sent:?} restored={}", w.st.lapse == Some(old));
                ok &= changed && matches!(sent, Out::Sent(_)) && w.st.lapse == Some(old);
                if !ok {
                    break;
                }
            }
        } else {
            let md =
                w.st.conf
                    .as_ref()
                    .unwrap()
                    .block(lens == Both)
                    .unwrap()
                    .mode(m)
                    .unwrap()
                    .clone();
            let key = "record_resolution";
            let old = w.st.cur(&md, key).unwrap();
            let choices = w.st.allowed(key);
            eprintln!("{m} {choices:?}");
            ok &= choices.len() >= 3;
            for value in choices {
                if old == value {
                    continue;
                }
                let out = w.act(Cmd::Set(key.into(), value.clone()));
                w.load();
                let changed = w.st.cur(&md, key) == Some(value.clone());
                if changed {
                    w.act(Cmd::Set(key.into(), old.clone()));
                }
                w.load();
                let restored = w.st.cur(&md, key) == Some(old.clone());
                eprintln!("{m} {value} {out:?} restored={restored}");
                ok &= changed && restored && matches!(out, Out::Sent(_));
                if !ok {
                    break;
                }
            }
        }
        assert!(matches!(
            w.act(Cmd::Mode("PHOTO_SINGLE".into())),
            Out::Sent(_)
        ));
        if !ok {
            break;
        }
    }
    if w.st.o.lens() != Rear {
        assert!(matches!(w.act(Cmd::Lens(1, Rear)), Out::Sent(_)))
    }
    assert!(w.st.cap == 0 && w.st.o.lens() == Rear && w.st.mode.as_deref() == Some("PHOTO_SINGLE"));
    c.close().wait().unwrap();
    assert!(ok)
}

#[test]
fn x6_per_volume_counts_require_current_media() {
    use pb::{
        Volume::{Internal, Sd},
        video_times_reply::Estimate,
    };
    let mut s = St {
        x6: true,
        both: true,
        mode: Some("VIDEO_NORMAL".into()),
        vals: Some("VIDEO_NORMAL".into()),
        conf: Some(Arc::new(Conf {
            version: 37,
            ..Default::default()
        })),
        ..Default::default()
    };
    s.o.lens = pb::Lens::Both as i32;
    s.o.photo_mode = pb::PhotoMode::PhotoNone as i32;
    s.o.storages = vec![
        pb::Storage {
            volume: Sd as i32,
            total: 511801556992,
            ..Default::default()
        },
        pb::Storage {
            volume: Internal as i32,
            total: 50658672640,
            ..Default::default()
        },
    ];
    s.video_times = vec![
        Estimate {
            volume: 2,
            seconds: Some(2986),
        },
        Estimate {
            volume: 3,
            seconds: Some(18233),
        },
        Estimate {
            volume: 1,
            seconds: Some(0),
        },
    ];
    s.o.storage = Some(s.o.storages[0].clone());
    s.o.video_left = 121;
    s.po.time_left = 99999;
    assert_eq!(s.video_seconds(), 18233);
    s.o.storage = None;
    assert_eq!(s.video_seconds(), 121);
    s.o.storage = Some(s.o.storages[0].clone());
    assert_eq!(s.remaining_video(Sd), Some(18233));
    assert_eq!(s.remaining_video(Internal), Some(2986));
    s.video_times[1].seconds = Some(0);
    assert_eq!(s.remaining_video(Sd), Some(0));
    assert_eq!(s.video_seconds(), 0);
    s.video_times[1].seconds = None;
    assert_eq!(s.remaining_video(Sd), None);
    s.o.storages[1].card = pb::Card::Missing as i32;
    assert_eq!(s.remaining_video(Internal), None);
    s.o.storages[1].card = 0;
    s.vals = None;
    assert_eq!(s.remaining_video(Internal), None);
    s.vals = s.mode.clone();
    s.x6 = false;
    assert_eq!(s.remaining_video(Internal), None);
    s.x6 = true;
    s.mode = Some("VIDEO_SUPER".into());
    s.vals = s.mode.clone();
    assert_eq!(s.remaining_video(Internal), None);
    s.o.video_mode = pb::VideoMode::VideoSuper as i32;
    s.o.lens = pb::Lens::Front as i32;
    s.both = false;
    s.po.resolution = 418;
    s.video_times[0].seconds = Some(2668);
    s.video_times[1].seconds = Some(14122);
    assert_eq!(s.remaining_video(Internal), Some(2668));
    assert_eq!(s.video_seconds(), 14122);
    s.o.storages.push(s.o.storages[0].clone());
    assert_eq!(s.remaining_video(Sd), None);
    assert_eq!(s.video_seconds(), 121);
    s.o.storages.pop();
    s.video_times.clear();
    assert_eq!(s.video_seconds(), 121);
    s.photo_counts = vec![pb::photo_counts_reply::Estimate {
        volume: Sd as i32,
        images: Some(34148),
    }];
    assert_eq!(s.remaining_photos(Sd), None);
    s.mode = Some("PHOTO_SINGLE".into());
    s.vals = s.mode.clone();
    assert_eq!(s.remaining_photos(Sd), None);
    s.o.video_mode = pb::VideoMode::VideoNone as i32;
    s.o.photo_mode = pb::PhotoMode::PhotoSingle as i32;
    assert_eq!(s.photo_capacity(), 34148);
    assert_eq!(s.remaining_photos(Internal), None);
    assert_eq!(s.video_seconds(), 121);
    s.photo_counts[0].images = Some(0);
    assert_eq!(s.remaining_photos(Sd), Some(0));
    s.photo_counts.push(s.photo_counts[0]);
    assert_eq!(s.remaining_photos(Sd), None);
    s.o.video_mode = pb::VideoMode::VideoSuper as i32;
    s.o.photo_mode = pb::PhotoMode::PhotoNone as i32;
    s.mode = Some("VIDEO_SUPER".into());
    s.vals = s.mode.clone();
    s.video_times = vec![
        Estimate {
            volume: 2,
            seconds: Some(2668)
        };
        2
    ];
    assert_eq!(s.remaining_video(Internal), None);
}

#[test]
fn real_x6_volume_times() {
    let photo = std::env::var("X6_PHOTO_COUNTS").as_deref() == Ok("1");
    if !photo && std::env::var("X6_VOLUME_TIMES").as_deref() != Ok("1") {
        return;
    }
    let (c, _events) = Camera::x6_usb().wait().unwrap();
    let (up, _rx) = mpsc::channel();
    let mut w = W {
        tees: Default::default(),
        cam: None,
        sid: 0,
        st: St::default(),
        up,
        wake: Box::new(|| {}),
        bad: false,
        retry: None,
    };
    w.cmd(Cmd::Cam(1, Some(c.clone())));
    for i in 0..2 {
        if i == 1 {
            w.status();
        }
        let s = &w.st;
        assert!(s.x6 && s.cap == 0);
        eprintln!(
            "volume estimates {:?}, field 41 {}",
            s.video_times, s.po.time_left
        );
        for v in [pb::Volume::Internal, pb::Volume::Sd] {
            if photo {
                eprintln!("photo estimate {v:?} {:?}", s.remaining_photos(v));
                assert!(s.remaining_photos(v).is_some_and(|t| t > 0));
                assert_eq!(s.remaining_video(v), None);
            } else {
                assert!(s.remaining_video(v).is_some_and(|t| t > 0));
                assert_eq!(s.remaining_photos(v), None);
            }
        }
    }
    c.close().wait().unwrap();
}

#[test]
fn real_x6_exposure_controls() {
    if std::env::var("X6_PRO").as_deref() != Ok("1") {
        return;
    }
    use VideoOption::*;
    use pb::Lens::{Both, Front, Rear};
    let (c, _events) = Camera::x6_usb().wait().unwrap();
    let (up, _rx) = mpsc::channel();
    let mut w = W {
        tees: Default::default(),
        cam: None,
        sid: 0,
        st: St::default(),
        up,
        wake: Box::new(|| {}),
        bad: false,
        retry: None,
    };
    w.cmd(Cmd::Cam(1, Some(c.clone())));
    assert_eq!(w.st.o.lens(), Both);
    let mut ok = true;
    for lens in [Both, Rear, Front] {
        if lens != Both && !matches!(w.act(Cmd::Lens(1, lens)), Out::Sent(_)) {
            ok = false;
            break;
        }
        w.load();
        let pro = Pro(lens == Both);
        let initial = w.st.po;
        if w.st.o.lens() != lens
            || w.st.video_option(pro) != Some(pro)
            || w.st.video_option(DarkEis(true)) != Some(DarkEis(false))
        {
            eprintln!(
                "{lens:?} unexpected starting profile {:?} {:?}",
                w.st.po.exposure_control, w.st.po.dark_eis
            );
            ok = false;
            break;
        }
        let mut targets = vec![DarkEis(true), DarkEis(false), Pro(lens != Both), pro];
        if lens != Both && std::env::var("X6_VIEW").as_deref() == Ok("1") {
            if w.st.video_option(Angle(88)) != Some(Angle(110))
                || w.st.video_option(Horizon(true)) != Some(Horizon(false))
            {
                ok = false;
                break;
            }
            targets.extend([
                Angle(154),
                Angle(88),
                Angle(110),
                Horizon(true),
                Horizon(false),
            ]);
        }
        for target in targets {
            let Some(before) = w.st.video_option(target) else {
                ok = false;
                continue;
            };
            if before == target {
                continue;
            }
            let r = w.act(Cmd::VideoOption(1, lens, before, target));
            w.load();
            eprintln!("{lens:?} {target:?} {r:?} {:?}", w.st.po.video_exposure);
            ok &= matches!(r, Out::Sent(_)) && w.st.video_option(target) == Some(target);
            if let Pro(enabled) = target {
                ok &=
                    w.st.allowed("exposure_program")
                        .iter()
                        .any(|v| v == "MANUAL")
                        == enabled;
            }
        }
        ok &= pb::Params {
            time_left: initial.time_left,
            ..w.st.po
        } == initial;
        if !ok {
            break;
        }
    }
    if w.st.o.lens() != Both {
        w.act(Cmd::Lens(1, Both));
    }
    w.load();
    assert_eq!(w.st.o.lens(), Both);
    assert!(ok);
}

#[test]
fn loop_duration_requires_valid_current_profile() {
    use pb::{Lens::*, Param as P};
    let mut s = St {
        x6: true,
        mode: Some("VIDEO_LOOPRECORDING".into()),
        vals: Some("VIDEO_LOOPRECORDING".into()),
        conf: Some(Arc::new(Conf {
            version: 37,
            ..Default::default()
        })),
        ..Default::default()
    };
    s.o.photo_mode = pb::PhotoMode::PhotoNone as i32;
    s.o.video_mode = pb::VideoMode::VideoLooprecording as i32;
    s.o.lens = Rear as i32;
    s.po.resolution = 24;
    s.po.duration = 180;
    s.param_keys = vec![P::Resolution as i32];
    let key = conf::Key {
        name: "record_duration".into(),
        dep: vec![],
        list: vec![(
            "default".into(),
            ["60", "120", "180", "300", "0"].map(str::to_owned).to_vec(),
        )],
    };
    let m = conf::Mode {
        name: "VIDEO_LOOPRECORDING".into(),
        keys: vec![key],
    };
    let choices = |s: &St| s.choices(&m, &m.keys[0]);
    assert!(choices(&s).is_empty());
    s.param_keys.push(P::Duration as i32);
    for (lens, res) in [(Rear, 24), (Front, 24), (Both, 167)] {
        s.o.lens = lens as i32;
        s.both = lens == Both;
        s.po.resolution = res;
        assert_eq!(choices(&s), ["60", "180", "300", "0"]);
        s.cap = 18;
        assert!(choices(&s).is_empty());
        s.cap = 0;
    }
    s.po.duration = 120;
    assert!(choices(&s).is_empty());
    s.po.duration = 180;
    s.po.resolution = 24;
    assert!(choices(&s).is_empty());
    for mode in ["VIDEO_TIMELAPSE", "PHOTO_INTERVAL", "VIDEO_NORMAL"] {
        assert!(!conf::x6_control(true, mode, "record_duration"));
    }
}

/// Start idle in 360 standard Video. Checks the current loop settings on all
/// three lens selections. Does not record or change the loop resolution.
#[test]
fn real_x6_loop_duration() {
    if std::env::var("X6_LOOP_DURATION").as_deref() != Ok("1") {
        return;
    }
    use pb::Lens::{Both, Front, Rear};
    let (c, _events) = Camera::x6_usb().wait().unwrap();
    let (up, _rx) = mpsc::channel();
    let mut w = W {
        tees: Default::default(),
        cam: None,
        sid: 0,
        st: St::default(),
        up,
        wake: Box::new(|| {}),
        bad: false,
        retry: None,
    };
    w.cmd(Cmd::Cam(1, Some(c.clone())));
    assert_eq!(w.st.o.lens(), Both);

    assert_eq!(w.st.mode.as_deref(), Some("VIDEO_NORMAL"));
    let mut ok = true;
    for lens in [Both, Rear, Front] {
        if lens != Both && !matches!(w.act(Cmd::Lens(1, lens)), Out::Sent(_)) {
            ok = false;
            break;
        }
        if !matches!(w.act(Cmd::Mode("VIDEO_LOOPRECORDING".into())), Out::Sent(_)) {
            ok = false;
            break;
        }
        w.load();
        let k = "record_duration";
        let initial = w.st.po;
        let choices = w.st.allowed(k);
        if w.st.o.lens() != lens
            || !["60", "180", "300"]
                .iter()
                .all(|v| choices.iter().any(|s| s == v))
        {
            ok = false;
        } else {
            for n in [60, 300, initial.duration] {
                if w.st.po.duration == n {
                    continue;
                }
                let result = w.act(Cmd::Set(k.into(), n.to_string()));
                w.load();
                eprintln!("{lens:?} {n} {result:?} read {}", w.st.po.duration);
                ok &= matches!(result, Out::Sent(_)) && w.st.po.duration == n;
            }
            ok &= pb::Params {
                time_left: initial.time_left,
                ..w.st.po
            } == initial;
        }
        ok &= matches!(w.act(Cmd::Mode("VIDEO_NORMAL".into())), Out::Sent(_));
        if !ok {
            break;
        }
    }
    w.load();
    if w.st.mode.as_deref() == Some("VIDEO_LOOPRECORDING") {
        w.act(Cmd::Mode("VIDEO_NORMAL".into()));
    }
    if w.st.o.lens() != Both {
        w.act(Cmd::Lens(1, Both));
    }
    w.load();
    assert_eq!(w.st.mode.as_deref(), Some("VIDEO_NORMAL"));
    assert_eq!(w.st.o.lens(), Both);
    assert!(ok);
}

/// Opt-in live checks. Start in idle standard 360 Video. One 30 s capture
/// remains on the camera. A late stop fails the test even if cleanup works.
#[test]
fn real_x6_timed_capture() {
    let Ok(mode) = std::env::var("X6_TIMED") else {
        return;
    };
    check_timed(mode, true);
}

#[test]
fn real_x5_timed_capture() {
    if let Ok(mode) = std::env::var("X5_TIMED") {
        check_timed(mode, false);
    }
}

fn check_timed(mode: String, x6: bool) {
    let original = if x6 { "VIDEO_NORMAL" } else { "VIDEO_PURE" };
    let kind = match mode.as_str() {
        "VIDEO_TIMELAPSE" => pb::LapseMode::Video,
        "PHOTO_INTERVAL" => pb::LapseMode::Interval,
        _ => panic!("unsupported timer test"),
    };
    let (c, _events) = if x6 { Camera::x6_usb() } else { Camera::usb() }
        .wait()
        .unwrap();
    let w = Worker::spawn(|| {});
    w.tx.send(Cmd::Cam(1, Some(c.clone()))).unwrap();
    let st = next(&w);
    assert_eq!(st.mode.as_deref(), Some(original));
    assert!(st.both && st.cap == 0 && (st.x6 || st.x5_usb));
    assert!(st.o.battery.is_some_and(|b| b.level >= 35));
    assert!(st.o.storage.is_some_and(|s| s.free > 50_000_000_000));
    w.tx.send(Cmd::Mode(mode.clone())).unwrap();
    let s = next(&w);
    let mut ok = s.timed_mode() == Some(kind);
    if ok {
        let t = Instant::now();
        w.tx.send(Cmd::StartTimed(1, kind, 30)).unwrap();
        let mut seen = false;
        let mut active = false;
        let mut stopped = false;
        while t.elapsed().as_secs() < 46 {
            let Ok((_, s)) = w.rx.recv_timeout(Duration::from_millis(200)) else {
                continue;
            };
            seen |= s.stop_timer.is_some();
            active |= running(s.cap);
            if seen && s.stop_timer.is_none() {
                eprintln!("desktop stop at {:?} note {:?}", t.elapsed(), s.note);
                stopped = t.elapsed().as_secs() >= 30 && s.note.is_some_and(|(_, err)| !err);
                break;
            }
        }
        ok &= seen && active && stopped;
        // A saved URI may precede idle. Allow finalization before checking
        // whether the worker missed its deadline and cleanup is necessary.
        let mut idle = false;
        for _ in 0..12 {
            thread::sleep(Duration::from_millis(750));
            if c.capture_status().wait().is_ok_and(|q| q.state == 0) {
                idle = true;
                break;
            }
        }
        if !idle {
            ok = false;
            w.tx.send(Cmd::Stop).unwrap();
        }
    }
    let start = Instant::now();
    while start.elapsed().as_secs() < 25 {
        if c.capture_status().wait().is_ok_and(|s| s.state == 0) {
            break;
        }
        thread::sleep(Duration::from_secs(1));
    }
    w.tx.send(Cmd::Mode(original.into())).unwrap();
    let start = Instant::now();
    while start.elapsed().as_secs() < 25 {
        if let Ok((_, s)) = w.rx.recv_timeout(Duration::from_secs(1))
            && s.mode.as_deref() == Some(original)
            && s.both
            && s.cap == 0
            && s.stop_timer.is_none()
        {
            eprintln!("restored 360 {original}");
            assert!(ok);
            return;
        }
    }
    panic!("check active camera mode")
}

mod x5;

#[test]
fn x6_freeframe_cut_requires_observed_profile() {
    use pb::{CaptureState as C, Lens::*};
    let rates = [
        (413, "6016_4512_30"),
        (414, "6016_4512_25"),
        (393, "3840_2880_60"),
        (394, "3840_2880_50"),
        (203, "3840_2880_30"),
        (204, "3840_2880_25"),
        (417, "6016_3384_30"),
        (418, "6016_3384_25"),
        (23, "3840_2160_60"),
        (92, "3840_2160_50"),
        (24, "3840_2160_30"),
        (48, "3840_2160_25"),
        (421, "4512_6016_30"),
        (422, "4512_6016_25"),
        (397, "2880_3840_60"),
        (398, "2880_3840_50"),
        (399, "2880_3840_30"),
        (400, "2880_3840_25"),
        (425, "3384_6016_30"),
        (426, "3384_6016_25"),
        (122, "2160_3840_60"),
        (123, "2160_3840_50"),
        (124, "2160_3840_30"),
        (125, "2160_3840_25"),
        (429, "6016_6016_30"),
        (430, "6016_6016_25"),
        (401, "3840_3840_60"),
        (402, "3840_3840_50"),
        (167, "3840_3840_30"),
        (166, "3840_3840_25"),
    ];
    let cfg = |flag: &str| {
        let mut names = Vec::new();
        for (id, profile) in rates {
            assert_eq!(
                pb::Resolution::try_from(id).unwrap().as_str_name(),
                format!("RESOLUTION_{profile}")
            );
            assert!(link::x6::freeframe_rate(id));
            names.push(format!("\"{profile}\""));
        }
        names.push("\"3840_2160_24\"".to_owned());
        let json = r#"{"Fisheyes01F":{"video_sub_mode":["VIDEO_SUPER"],"VIDEO_SUPER":{
            "record_resolution":{"list":{"default":[RATES]}},
            "fov_type":{"depend_on":["record_resolution"],"list":{
                "3840_2160_30":["MAX_VIEW","ACTION_VIEW","MEGA_VIEW","ULTRAWIDE","DEWARP","LINEAR"],
                "6016_4512_30":["DEWARP","LINEAR"],
                "6016_3384_30":["MEGA_VIEW","ULTRAWIDE","DEWARP","LINEAR"],
                "6016_3384_25":["MEGA_VIEW","ULTRAWIDE","DEWARP","LINEAR"],
                "3840_2880_30":["ULTRAWIDE","DEWARP","LINEAR"],"default":["MAX_VIEW","ULTRAWIDE","DEWARP","LINEAR"]}}FLAG
        }}}"#.replace("RATES",&names.join(",")).replace("FLAG",flag);
        Some(Arc::new(Conf::parse(37, json.as_bytes()).unwrap()))
    };
    let mut s = St {
        x6: true,
        mode: Some("VIDEO_SUPER".into()),
        vals: Some("VIDEO_SUPER".into()),
        cap: C::SuperRecording as i32,
        conf: cfg(""),
        since: Some(Instant::now() - Duration::from_secs(5)),
        ..Default::default()
    };
    s.o.lens = Rear as i32;
    s.o.photo_mode = pb::PhotoMode::PhotoNone as i32;
    s.o.video_mode = pb::VideoMode::VideoSuper as i32;
    s.o.firmware = "v1.4.165".into();
    s.po.resolution = 24;
    assert_eq!(s.recording_lens(), None);
    s.param_keys.push(pb::Param::Resolution as i32);
    assert_eq!(s.recording_lens(), None);
    s.po.fov = 10;
    s.param_keys.push(pb::Param::Fov as i32);
    assert!(
        !s.allowed("record_resolution")
            .iter()
            .any(|v| v == "3840_2880_30")
    );
    assert_eq!(
        s.allowed("fov_type"),
        [
            "MAX_VIEW",
            "ACTION_VIEW",
            "MEGA_VIEW",
            "ULTRAWIDE",
            "DEWARP",
            "LINEAR"
        ]
    );
    s.po.fov = 4;
    assert_eq!(s.allowed("record_resolution"), ["3840_2160_30"]);
    assert!(
        !s.allowed("record_resolution")
            .iter()
            .any(|v| v == "6016_3384_30" || v == "6016_4512_30")
    );
    s.po.fov = 2;
    assert_eq!(s.recording_lens(), Some(Front));
    s.o.lens = Front as i32;
    assert_eq!(s.recording_lens(), Some(Rear));
    assert!(conf::x6_control(false, "VIDEO_SUPER", "record_resolution"));
    assert!(!conf::x6_control(true, "VIDEO_SUPER", "record_resolution"));
    s.po.fov = 13;
    assert_eq!(s.allowed("record_resolution").len(), 30);
    for (id, name) in rates {
        s.po.resolution = id;
        assert!(s.allowed("record_resolution").iter().any(|v| v == name));
        let six_k = name.split('_').any(|n| n == "6016");
        assert_eq!(s.recording_lens(), (!six_k).then_some(Rear), "{name}");
    }
    s.po.resolution = 413;
    assert_eq!(s.allowed("fov_type"), ["DEWARP", "LINEAR"]);
    for (id, name) in [(417, "6016_3384_30"), (418, "6016_3384_25")] {
        s.po.resolution = id;
        s.po.fov = 14;
        assert_eq!(
            s.allowed("fov_type"),
            ["MEGA_VIEW", "ULTRAWIDE", "DEWARP", "LINEAR"]
        );
        assert!(s.allowed("record_resolution").iter().any(|v| v == name));
        assert_eq!(s.recording_lens(), None);
        for fov in [4, 10] {
            s.po.fov = fov;
            assert_eq!(s.recording_lens(), None);
            assert!(s.allowed("record_resolution").is_empty());
        }
    }
    s.po.fov = 2;
    s.po.resolution = 49;
    assert_eq!(s.recording_lens(), None);
    assert!(s.allowed("record_resolution").is_empty());
    s.po.resolution = 24;
    s.conf = cfg(r#","recording_switch_lens":{"list":{"default":["false"]}}"#);
    assert_eq!(s.recording_lens(), None);
    s.conf = cfg("");
    s.o.stitching = true;
    assert!(s.allowed("record_resolution").is_empty());
    assert_eq!(s.recording_lens(), None);
    s.o.stitching = false;
    s.o.firmware.clear();
    assert!(s.allowed("record_resolution").is_empty());
    assert_eq!(s.recording_lens(), None);
}

/// X6 standard 8K50 Video, both sensors, single-lens 4K30 in Normal.
#[test]
fn real_x6_lens_presets() {
    if std::env::var("X6_LENS_PRESETS").as_deref() != Ok("1") {
        return;
    }
    use VideoOption::Pro;
    use pb::Lens::*;
    let (c, _events) = Camera::x6_usb().wait().unwrap();
    let (up, _rx) = mpsc::channel();
    let mut w = W {
        tees: Default::default(),
        cam: None,
        sid: 0,
        st: St::default(),
        up,
        wake: Box::new(|| {}),
        bad: false,
        retry: None,
    };
    w.cmd(Cmd::Cam(1, Some(c.clone())));
    let act = |w: &mut W, cmd| {
        let result = w.act(cmd);
        w.load();
        eprintln!(
            "{:?} {result:?} {:?}",
            w.st.o.lens(),
            w.st.preset().map(|p| p.values)
        );
        matches!(result, Out::Sent(_))
    };
    assert!(
        w.st.o.lens() == Both
            && w.st.po.resolution == 402
            && w.st.cap == 0
            && w.st.o.firmware == "v1.4.165"
            && w.st.mode.as_deref() == Some("VIDEO_NORMAL")
    );
    let pano = w.st.po;
    let stable = |p: pb::Params| pb::Params { time_left: 0, ..p };
    let ok = (|| {
        for (lens, wb, bias) in [(Rear, "5200", "0.3"), (Front, "5600", "-0.3")] {
            if !act(&mut w, Cmd::Lens(1, lens))
                || w.st.video_option(Pro(false)) != Some(Pro(false))
                || w.st.preset().is_some()
            {
                return false;
            }
            let original = w.st.po;
            let mut good = act(&mut w, Cmd::VideoOption(1, lens, Pro(false), Pro(true)));
            if let Some(before) = w.st.preset() {
                let mut target = before.values.clone();
                for (k, v) in [
                    ("white_balance", wb),
                    ("exposure_bias", bias),
                    ("video_iso_top_limit", "800"),
                ] {
                    target.insert(k.into(), v.into());
                }
                good &= act(&mut w, Cmd::Preset(1, before.clone(), target.clone()))
                    && w.st.preset().is_some_and(|p| p.values == target);
                if good && let Some(auto) = w.st.preset() {
                    let manual = Values::from([
                        ("exposure_program".into(), "MANUAL".into()),
                        (
                            "exposure_iso".into(),
                            if lens == Rear { "400" } else { "200" }.into(),
                        ),
                        ("exposure_shutter_speed".into(), "1/100".into()),
                        ("white_balance".into(), wb.into()),
                    ]);
                    good &= act(&mut w, Cmd::Preset(1, auto, manual.clone()))
                        && w.st.preset().is_some_and(|p| p.values == manual);
                }
                if let Some(after) = w.st.preset() {
                    good &= act(&mut w, Cmd::Preset(1, after, before.values.clone()))
                        && w.st.preset() == Some(before);
                }
            } else {
                good = false;
            }
            if w.st.video_option(Pro(true)) == Some(Pro(true)) {
                good &= act(&mut w, Cmd::VideoOption(1, lens, Pro(true), Pro(false)));
            }
            eprintln!("restored {lens:?} {}", stable(original) == stable(w.st.po));
            if !good || stable(original) != stable(w.st.po) {
                return false;
            }
        }
        true
    })();
    if w.st.o.lens() != Both {
        act(&mut w, Cmd::Lens(1, Both));
    }
    let back = w.st.o.lens() == Both && w.st.cap == 0 && stable(pano) == stable(w.st.po);
    eprintln!("panorama restored {back}");
    c.close().wait().unwrap();
    assert!(back && ok);
}

#[test]
fn x6_single_slots_require_live_pro_settings() {
    use pb::{Lens::*, Param as P};
    let cf = Conf::parse(
        37,
        br#"{"Fisheyes01F":{"video_sub_mode":["VIDEO_NORMAL"],"VIDEO_NORMAL":{
 "record_resolution":{"list":{"default":["3840_2160_30","3840_2160_25"]}},
 "exposure_program":{"list":{"default":["AUTO","MANUAL"]}},
 "white_balance":{"list":{"default":["0","5200"]}},
 "exposure_bias":{"list":{"default":["0","0.3"]}},
 "video_iso_top_limit":{"list":{"default":["800"]}}
 }}}"#,
    )
    .unwrap();
    let mut s = St {
        x6: true,
        mode: Some("VIDEO_NORMAL".into()),
        vals: Some("VIDEO_NORMAL".into()),
        conf: Some(Arc::new(cf)),
        ..Default::default()
    };
    s.o.firmware = "v1.4.165".into();
    s.o.photo_mode = pb::PhotoMode::PhotoNone as i32;
    s.po.exposure_control = Some(2);
    s.po.video_exposure = Some(Default::default());
    s.po.resolution = 24;
    s.param_keys = [
        P::VideoExposure,
        P::Resolution,
        P::ExposureControl,
        P::Ev,
        P::WhiteBalance,
        P::IsoMax,
    ]
    .map(|p| p as i32)
    .to_vec();
    for lens in [Rear, Front] {
        s.o.lens = lens as i32;
        let preset = s.preset().unwrap();
        assert_eq!(preset.lens, lens);
        assert_eq!(
            preset.values.keys().collect::<Vec<_>>(),
            [
                "exposure_bias",
                "exposure_program",
                "video_iso_top_limit",
                "white_balance"
            ]
        );
    }
    s.po.resolution = 48;
    assert!(s.preset().is_none());
    s.po.resolution = 24;
    s.cap = 1;
    assert!(s.preset().is_none());
    s.cap = 0;
    s.po.exposure_control = Some(1);
    assert!(s.preset().is_none());
    s.po.exposure_control = Some(2);
    s.param_keys.pop();
    assert!(s.preset().is_none());
}

#[test]
fn instaframe_requires_the_measured_usb_profile() {
    use VideoOption::{Angle, InstaFrameAngle as A};
    use pb::{Lens, Param::*};
    for x6 in [false, true] {
        let (version, block, model, firmware, lens, res, start) = if x6 {
            (
                37,
                "Fisheyes01F",
                "Insta360 X6",
                "v1.4.165",
                Lens::Front,
                43,
                110,
            )
        } else {
            (
                71,
                "Sphere06C",
                "Insta360 X5",
                "v1.14.21",
                Lens::Both,
                0,
                135,
            )
        };
        let fixture = r#"{"BLOCK":{"VIDEO_GIMBAL":{"fov_type_slide":{"depend_on":["record_resolution_wide_angle"],"list":{"default":["160","110","80"]}}}}}"#.replace("BLOCK", block);
        let conf = |v| Some(Arc::new(Conf::parse(v, fixture.as_bytes()).unwrap()));
        let s = St {
            x6,
            x5_usb: !x6,
            both: !x6,
            conf: conf(version),
            mode: Some("VIDEO_GIMBAL".into()),
            vals: Some("VIDEO_GIMBAL".into()),
            o: pb::Settings {
                model: model.into(),
                firmware: firmware.into(),
                lens: lens as i32,
                video_mode: pb::VideoMode::VideoGimbal as i32,
                photo_mode: pb::PhotoMode::PhotoNone as i32,
                ..Default::default()
            },
            po: pb::Params {
                resolution: res,
                fov: 14,
                horizon: if x6 { 0 } else { 2 },
                zoom: if x6 { 1. } else { 0. },
                view_angle: Some(start),
                ..Default::default()
            },
            param_keys: [Resolution, ViewAngle, Fov, Zoom, Horizon]
                .map(|k| k as i32)
                .to_vec(),
            ..Default::default()
        };
        for n in [80, 110, 160] {
            assert_eq!(s.video_option(A(n)), Some(A(start)));
        }
        assert_eq!(s.video_option(A(135)), (!x6).then_some(A(start)));
        for v in [A(88), A(154), Angle(110)] {
            assert_eq!(s.video_option(v), None);
        }
        let reject = |change: &dyn Fn(&mut St)| {
            let mut t = s.clone();
            change(&mut t);
            assert_eq!(t.video_option(A(80)), None);
        };
        reject(&|t| t.vals = None);
        reject(&|t| t.conf = conf(version + 1));
        reject(&|t| t.o.firmware.clear());
        reject(&|t| t.o.model.clear());
        reject(&|t| t.o.stitching = true);
        reject(&|t| t.cap = 1);
        reject(&|t| t.o.lens = Lens::Rear as i32);
        reject(&|t| t.po.resolution += 1);
        reject(&|t| t.po.zoom = 2.);
        reject(&|t| t.po.view_angle = Some(120));
        reject(&|t| t.o.video_mode = pb::VideoMode::VideoNormal as i32);
        for key in &s.param_keys {
            reject(&|t| t.param_keys.retain(|k| k != key));
        }
    }
}

#[test]
fn saved_highlight_profiles() {
    use pb::{CaptureState as C, Lens, VideoMode as V};
    for (x6, mode, video, lens, res, active) in [
        (
            false,
            "VIDEO_PURE",
            V::VideoPure,
            Lens::Both,
            167,
            C::PureRecording,
        ),
        (
            true,
            "VIDEO_SUPER",
            V::VideoSuper,
            Lens::Front,
            418,
            C::SuperRecording,
        ),
        (
            true,
            "VIDEO_SUPER",
            V::VideoSuper,
            Lens::Front,
            24,
            C::SuperRecording,
        ),
        (
            true,
            "VIDEO_SUPER",
            V::VideoSuper,
            Lens::Rear,
            24,
            C::SuperRecording,
        ),
    ] {
        let mut st = St {
            x6,
            x5_usb: !x6,
            both: !x6,
            mode: Some(mode.into()),
            vals: Some(mode.into()),
            o: pb::Settings {
                model: if x6 { "Insta360 X6" } else { "Insta360 X5" }.into(),
                firmware: if x6 { "v1.4.165" } else { "v1.14.21" }.into(),
                photo_mode: pb::PhotoMode::PhotoNone as i32,
                video_mode: video as i32,
                lens: lens as i32,
                ..Default::default()
            },
            po: pb::Params {
                resolution: res,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(st.highlights(mode));
        st.cap = active as i32;
        assert!(st.highlights(mode));
        let reject = |change: &dyn Fn(&mut St)| {
            let mut other = st.clone();
            change(&mut other);
            assert!(!other.highlights(mode));
        };
        reject(&|s| s.cap = C::Recording as i32);
        reject(&|s| s.vals = None);
        reject(&|s| s.o.stitching = true);
        reject(&|s| s.po.resolution += 1);
        if res == 24 {
            let mut slower = st.clone();
            slower.po.resolution = 48;
            assert!(slower.highlights(mode));
            reject(&|s| s.o.lens = Lens::Both as i32);
            reject(&|s| s.both = true);
        } else {
            reject(&|s| s.o.lens = Lens::Rear as i32);
        }
        reject(&|s| s.o.video_mode = V::VideoNormal as i32);
        if x6 {
            reject(&|s| s.o.firmware.clear());
        } else {
            reject(&|s| s.x5_usb = false);
        }
    }
    let mut st = St::default();
    assert!(st.highlights("VIDEO_SUPER"));
    st.x6 = true;
    assert!(!st.highlights("VIDEO_SUPER"));
    st.both = true;
    assert!(st.highlights("VIDEO_NORMAL"));
}

#[test]
fn freeframe_pro_requires_verified_lens_rate_and_axes() {
    use VideoOption::{FreeFramePro as Pro, Pro as Standard};
    use pb::Param::*;
    let mut s=St{
        x6:true,
        mode:Some("VIDEO_SUPER".into()),
        vals:Some("VIDEO_SUPER".into()),
        conf:Some(Arc::new(Conf::parse(37,br#"{"Fisheyes01F":{"video_sub_mode":["VIDEO_SUPER"],"VIDEO_SUPER":{
            "record_resolution":{"list":{"default":["6016_3384_25","6016_3384_30","3840_2160_30","3840_2160_25","3840_2160_50","3840_2160_60"]}},
            "fov_type":{"list":{"default":["MEGA_VIEW"]}},
            "white_balance":{"list":{"default":["0","3200","4800","4900","5000","5600","6400"]}},
            "exposure_bias":{"list":{"default":["-1","-0.9","-0.3","0","0.3","1"]}},
            "video_iso_top_limit":{"list":{"default":["400","800","1600","3200","6400"]}},
            "exposure_program":{"list":{"default":["FULL_AUTO","AUTO","ISO_PRIORITY","SHUTTER_PRIORITY","MANUAL"]}},
            "exposure_iso":{"list":{"default":["0","100","200","400","800","1600"]}},
            "exposure_shutter_speed":{"list":{"default":["0","1/400","1/200","1/100","1/50","1/25"]}}
        }}}"#).unwrap())),
        o:pb::Settings{model:"Insta360 X6".into(),firmware:"v1.4.165".into(),lens:pb::Lens::Front as i32,photo_mode:pb::PhotoMode::PhotoNone as i32,video_mode:pb::VideoMode::VideoSuper as i32,..Default::default()},
        po:pb::Params{resolution:418,horizon:1,fov:14,exposure_control:Some(1),video_exposure:Some(pb::params::Exposure{program:5,..Default::default()}),..Default::default()},
        param_keys:[Resolution,Fov,Horizon,ExposureControl,VideoExposure].map(|k|k as i32).to_vec(),
        ..Default::default()
    };
    assert_eq!(s.video_option(Pro(true)), Some(Pro(false)));
    assert_eq!(s.video_option(Standard(true)), None);
    assert!(s.allowed("exposure_program").is_empty());
    s.po.exposure_control = Some(2);
    s.po.video_exposure = Some(pb::params::Exposure {
        program: 3,
        iso: 400,
        shutter: 0.01,
    });
    assert_eq!(s.video_option(Pro(false)), Some(Pro(true)));
    assert_eq!(
        s.allowed("exposure_iso"),
        ["100", "200", "400", "800", "1600"]
    );
    assert_eq!(
        s.allowed("exposure_shutter_speed"),
        ["1/400", "1/200", "1/100", "1/50", "1/25"]
    );
    let reject = |edit: &dyn Fn(&mut St)| {
        let mut x = s.clone();
        edit(&mut x);
        assert_eq!(x.video_option(Pro(false)), None);
        assert!(x.allowed("exposure_iso").is_empty());
    };
    let mut thirty = s.clone();
    thirty.po.resolution = 417;
    assert!(thirty.freeframe_exposure_controls());
    assert!(
        !thirty
            .allowed("exposure_shutter_speed")
            .contains(&"1/25".into())
    );
    thirty.po.resolution = 24;
    assert!(thirty.freeframe_exposure_controls());
    thirty.o.lens = pb::Lens::Rear as i32;
    assert!(thirty.freeframe_exposure_controls());
    let mut slow = thirty.clone();
    slow.po.resolution = 48;
    slow.po.video_exposure.as_mut().unwrap().shutter = 0.04;
    assert!(slow.freeframe_exposure_controls());
    assert!(
        slow.allowed("exposure_shutter_speed")
            .contains(&"1/25".into())
    );
    assert!(slow.single_rate("VIDEO_SUPER", "3840_2160_25", false));
    assert!(!slow.single_rate("VIDEO_SUPER", "3840_2160_30", false));
    slow.po.resolution = 24;
    assert!(!slow.shutter_fits(0.04));
    assert!(slow.shutter_fits(0.033333333));
    for lens in [pb::Lens::Front, pb::Lens::Rear] {
        let mut fast = thirty.clone();
        fast.o.lens = lens as i32;
        for (rate, allow_50) in [(92, true), (23, false)] {
            fast.po.resolution = rate;
            assert!(fast.freeframe_exposure_controls());
            assert_eq!(
                fast.allowed("exposure_shutter_speed")
                    .contains(&"1/50".into()),
                allow_50
            );
            assert!(fast.shutter_fits(0.016666667));
            assert_eq!(fast.shutter_fits(0.02), allow_50);
            assert!(!fast.shutter_fits(0.025));
            fast.po.video_exposure.as_mut().unwrap().shutter = 0.02;
            assert!(!fast.single_rate("VIDEO_SUPER", "3840_2160_60", false));
            assert!(fast.single_rate("VIDEO_SUPER", "3840_2160_50", false));
            fast.po.video_exposure.as_mut().unwrap().shutter = 0.01;
        }
    }
    reject(&|x| x.po.resolution = 416);
    reject(&|x| x.o.lens = pb::Lens::Rear as i32);
    reject(&|x| x.o.firmware.clear());
    reject(&|x| x.po.fov = 13);
    reject(&|x| x.cap = 17);
    reject(&|x| x.o.stitching = true);
    reject(&|x| x.po.horizon = 0);
    reject(&|x| x.vals = None);
    for k in &s.param_keys {
        reject(&|x| x.param_keys.retain(|v| v != k));
    }
    check_freeframe_priority_tuning(s.clone());
    assert!(s.allowed("white_balance").is_empty());
    s.param_keys
        .extend([WhiteBalance, Ev, IsoMax].map(|k| k as i32));
    assert_eq!(
        s.allowed("white_balance"),
        ["0", "3200", "4800", "5000", "5600", "6400"]
    );
    assert!(s.allowed("exposure_bias").is_empty());
    assert!(s.allowed("video_iso_top_limit").is_empty());
    for (program, iso, shutter) in [(1, 200, 0.), (2, 0, 0.01), (0, 0, 0.)] {
        s.po.video_exposure = Some(pb::params::Exposure {
            program,
            iso,
            shutter,
        });
        assert_eq!(s.allowed("exposure_iso").is_empty(), iso == 0);
        if program == 0 {
            assert_eq!(s.allowed("exposure_bias"), ["-1", "-0.3", "0", "0.3", "1"]);
            assert_eq!(
                s.allowed("video_iso_top_limit"),
                ["0", "400", "800", "1600", "3200"]
            );
        } else {
            assert!(s.allowed("white_balance").is_empty());
            assert!(s.allowed("exposure_bias").is_empty());
            assert!(s.allowed("video_iso_top_limit").is_empty());
        }
        assert_eq!(
            s.allowed("exposure_shutter_speed").is_empty(),
            shutter == 0.
        );
    }
}

#[test]
fn x5_freeframe_keeps_dormant_axes_hidden() {
    use pb::Param::*;
    let mut s=St{
        x5_usb:true,
        mode:Some("VIDEO_SUPER".into()),
        vals:Some("VIDEO_SUPER".into()),
        conf:Some(Arc::new(Conf::parse(71,br#"{"Fisheyes06C":{"video_sub_mode":["VIDEO_SUPER"],"VIDEO_SUPER":{
            "white_balance":{"list":{"default":["0","3200","4800","4900","5000","5600","6400"]}},
            "exposure_bias":{"list":{"default":["-1","-0.9","-0.3","0","0.3","1"]}},
            "video_iso_top_limit":{"list":{"default":["400","800","1600","3200","6400"]}},
            "exposure_program":{"list":{"default":["FULL_AUTO","AUTO","MANUAL","ISO_PRIORITY","SHUTTER_PRIORITY"]}},
            "exposure_iso":{"list":{"default":["0","100","200","400","800","1600"]}},
            "exposure_shutter_speed":{"list":{"default":["0","1/400","1/200","1/100","1/50","1/25"]}}
        }}}"#).unwrap())),
        o:pb::Settings{model:"Insta360 X5".into(),firmware:"v1.14.21".into(),lens:pb::Lens::Front as i32,photo_mode:pb::PhotoMode::PhotoNone as i32,video_mode:pb::VideoMode::VideoSuper as i32,..Default::default()},
        po:pb::Params{resolution:24,horizon:1,fov:14,video_exposure:Some(pb::params::Exposure{program:5,iso:800,shutter:0.005}),..Default::default()},
        param_keys:[Resolution,Fov,Horizon,VideoExposure].map(|k|k as i32).to_vec(),
        ..Default::default()
    };
    assert_eq!(s.allowed("exposure_program").len(), 5);
    let mut auto = s.clone();
    auto.po.video_exposure = Some(Default::default());
    auto.param_keys
        .extend([WhiteBalance, Ev, IsoMax].map(|k| k as i32));
    assert_eq!(
        auto.allowed("video_iso_top_limit"),
        ["0", "400", "800", "1600", "3200"]
    );
    check_freeframe_priority_tuning(auto.clone());
    auto.param_keys.retain(|k| *k != IsoMax as i32);
    assert!(auto.allowed("video_iso_top_limit").is_empty());
    assert_eq!(
        auto.allowed("exposure_bias"),
        ["-1", "-0.3", "0", "0.3", "1"]
    );
    assert_eq!(
        auto.allowed("white_balance"),
        ["0", "3200", "4800", "5000", "5600", "6400"]
    );
    assert!(s.allowed("exposure_iso").is_empty());
    assert!(s.allowed("exposure_shutter_speed").is_empty());
    assert_eq!(s.video_option(VideoOption::FreeFramePro(true)), None);
    for key in &s.param_keys {
        let mut x = s.clone();
        x.param_keys.retain(|v| v != key);
        assert!(x.allowed("exposure_program").is_empty());
    }
    s.o.lens = pb::Lens::Rear as i32;
    assert!(s.freeframe_exposure_controls());
    s.po.video_exposure.as_mut().unwrap().program = 3;
    assert_eq!(
        s.allowed("exposure_iso"),
        ["100", "200", "400", "800", "1600"]
    );
    assert_eq!(
        s.allowed("exposure_shutter_speed"),
        ["1/400", "1/200", "1/100", "1/50"]
    );
    let mut slow = s.clone();
    slow.po.resolution = 48;
    slow.po.video_exposure.as_mut().unwrap().shutter = 0.04;
    assert!(slow.freeframe_exposure_controls());
    assert!(
        slow.allowed("exposure_shutter_speed")
            .contains(&"1/25".into())
    );
    assert!(slow.single_rate("VIDEO_SUPER", "3840_2160_25", false));
    assert!(!slow.single_rate("VIDEO_SUPER", "3840_2160_30", false));
    slow.po.resolution = 24;
    assert!(!slow.shutter_fits(0.04));
    assert!(slow.shutter_fits(0.033333333));
    for edit in [
        |x: &mut St| x.po.resolution = 418,
        |x: &mut St| x.po.resolution = 23,
        |x: &mut St| x.po.resolution = 92,
        |x: &mut St| x.o.lens = pb::Lens::Both as i32,
        |x: &mut St| x.o.firmware.clear(),
        |x: &mut St| x.vals = None,
        |x: &mut St| x.cap = 17,
        |x: &mut St| x.po.video_exposure.as_mut().unwrap().iso = 1601,
    ] {
        let mut x = s.clone();
        edit(&mut x);
        assert!(!x.freeframe_exposure_controls());
    }
}

#[test]
fn freeframe_rounding_is_specific_to_supported_x6_fractions() {
    let mut s = St {
        x6: true,
        ..Default::default()
    };
    for d in [30., 60., 120., 240.] {
        let e = pb::params::Exposure {
            program: 3,
            iso: 125,
            shutter: 1. / d,
        };
        let rounded = pb::params::Exposure {
            shutter: (e.shutter * 1e9).round() / 1e9,
            ..e
        };
        s.po.video_exposure = Some(rounded);
        assert!(s.freeframe_confirmed(e));
        assert!(!s.freeframe_confirmed(pb::params::Exposure { iso: 160, ..e }));
        assert!(!s.freeframe_confirmed(pb::params::Exposure { program: 2, ..e }));
        assert!(!s.freeframe_confirmed(pb::params::Exposure {
            shutter: rounded.shutter + 1e-9,
            ..e
        }));
        s.x6 = false;
        assert!(!s.freeframe_confirmed(e));
        s.x6 = true;
    }
}

fn check_freeframe_priority_tuning(mut s: St) {
    use pb::Param::*;
    for k in [WhiteBalance, Ev, IsoMax] {
        if !s.param_keys.contains(&(k as i32)) {
            s.param_keys.push(k as i32);
        }
    }
    for lens in [pb::Lens::Front, pb::Lens::Rear] {
        s.o.lens = lens as i32;
        for (program, iso, shutter) in [(1, 400, 0.), (2, 0, 0.01)] {
            s.po.video_exposure = Some(pb::params::Exposure {
                program,
                iso,
                shutter,
            });
            s.po.resolution = 24;
            assert!(s.allowed("white_balance").contains(&"5000".into()));
            assert!(s.allowed("exposure_bias").contains(&"-0.3".into()));
            assert!(s.allowed("video_iso_top_limit").is_empty());
            let mut missing = s.clone();
            missing
                .param_keys
                .retain(|k| *k != WhiteBalance as i32 && *k != Ev as i32);
            assert!(missing.allowed("white_balance").is_empty());
            assert!(missing.allowed("exposure_bias").is_empty());
            s.po.resolution = 48;
            assert!(s.allowed("white_balance").is_empty());
            assert!(s.allowed("exposure_bias").is_empty());
        }
    }
}

#[test]
fn interval_sizes_need_both_reversible_values() {
    use pb::Param as P;
    for x6 in [true, false] {
        let mut s = St {
            x6,
            x5_usb: !x6,
            both: true,
            mode: Some("PHOTO_INTERVAL".into()),
            vals: Some("PHOTO_INTERVAL".into()),
            ..Default::default()
        };
        s.o.firmware = if x6 { "v1.4.165" } else { "v1.14.21" }.into();
        s.o.video_mode = pb::VideoMode::VideoNone as i32;
        s.o.photo_mode = pb::PhotoMode::PhotoInterval as i32;
        s.o.lens = pb::Lens::Both as i32;
        s.param_keys = vec![
            P::PhotoResolution as i32,
            P::Format as i32,
            P::PhotoHdr as i32,
        ];
        s.po.format = 3;
        let mut md = conf::Mode {
            name: "PHOTO_INTERVAL".into(),
            keys: vec![conf::Key {
                name: "photo_resolution".into(),
                dep: vec![],
                list: vec![(
                    "default".into(),
                    ["11968_5984", "5952_2976", "15520_7760", "7776_3888"]
                        .map(str::to_owned)
                        .to_vec(),
                )],
            }],
        };
        let choices = |s: &St, m: &conf::Mode| s.choices(m, &m.keys[0]);
        for id in [11, 12, 25, 27, 0] {
            s.po.photo_resolution = id;
            let expected = match (x6, id) {
                (true, 25 | 27) => vec!["15520_7760", "7776_3888"],
                (false, 11 | 12) => vec!["11968_5984", "5952_2976"],
                _ => vec![],
            };
            assert_eq!(choices(&s, &md), expected);
        }
        s.po.photo_resolution = if x6 { 25 } else { 11 };
        s.cap = 3;
        assert!(choices(&s, &md).is_empty());
        s.cap = 0;
        s.po.photo_hdr = 1;
        assert!(choices(&s, &md).is_empty());
        s.po.photo_hdr = 0;
        md.keys[0].list[0].1.remove(if x6 { 3 } else { 1 });
        assert!(choices(&s, &md).is_empty());
    }
}

#[test]
fn photo_capacity_is_never_video_seconds() {
    let mut st = St::default();
    st.o.video_left = 45;
    st.po.time_left = 58502;
    for name in ["PHOTO_INTERVAL", "PHOTO_SINGLE", "PHOTO_STARLAPSE"] {
        st.mode = Some(name.into());
        st.vals = st.mode.clone();
        assert_eq!(st.video_seconds(), 45);
    }
    st.mode = Some("VIDEO_PURE".into());
    assert_eq!(st.video_seconds(), 45);
    st.vals = st.mode.clone();
    assert_eq!(st.video_seconds(), 58502);
}

/// Another host following the session: `Follow` with the session the worker has keeps its state and reads nothing,
/// while `Cam` with it still reads it anew (the app's screen and cam's tests resend it to reload); `Follow` with
/// another session is `Cam`. A report goes out after each.
#[test]
fn follow() {
    let f = fake();
    let (w, c, _sim) = rig(&f);
    let (st, _) = run(&w, &f, Cmd::Note(Note::Temp(Default::default())), &[]);
    assert_eq!(st.notes, 1);
    let reads = [code::READ_SETTINGS, code::CAPTURE_STATUS, code::READ_PARAMS];
    let n = f.lock().unwrap().log.len();
    w.tx.send(Cmd::Follow(1, Some(c.clone()))).unwrap();
    let (sid, st) = w.rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!((sid, st.notes, st.on), (1, 1, true), "kept");
    assert!(f.lock().unwrap().log[n..].is_empty(), "nothing read");
    let (st, l) = run(&w, &f, Cmd::Cam(1, Some(c.clone())), &reads);
    assert!(
        st.notes == 0 && st.on && st.mode.is_some() && !l.is_empty(),
        "read anew"
    );
    let n = f.lock().unwrap().log.len();
    w.tx.send(Cmd::Follow(2, Some(c.clone()))).unwrap();
    let (sid, st) = w.rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(sid == 2 && st.mode.is_some(), "another session: read");
    assert!(
        f.lock().unwrap().log[n..]
            .iter()
            .any(|l| l.0 == code::READ_SETTINGS)
    );
    // a Follow of an older session, come after a later session's Cam: kept, nothing read
    let (st, _) = run(&w, &f, Cmd::Note(Note::Temp(Default::default())), &[]);
    let n = f.lock().unwrap().log.len();
    w.tx.send(Cmd::Follow(1, Some(c.clone()))).unwrap();
    let (sid, st2) = w.rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!((sid, st2.notes), (2, st.notes), "an older session's: kept");
    assert!(f.lock().unwrap().log[n..].is_empty(), "nothing read");
    drop(w);
    c.close().wait().unwrap();
}

/// A tee gets the report after its own command first, then every report the app's channel gets; one whose receiver
/// is gone is dropped and the others go on.
#[test]
fn tee() {
    let f = fake();
    let (w, c, _sim) = rig(&f);
    let (tx, a) = mpsc::channel();
    w.tx.send(Cmd::Tee(tx)).unwrap();
    let first = next(&w);
    let got = a.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!((got.0, got.1.mode), (1, first.mode));
    let (tx, b) = mpsc::channel();
    w.tx.send(Cmd::Tee(tx)).unwrap();
    next(&w);
    drop(a);
    for k in 0..3 {
        let (st, _) = run(&w, &f, Cmd::Note(Note::Temp(Default::default())), &[]);
        assert_eq!(st.notes, k + 1);
    }
    let v: Vec<u64> = b.try_iter().map(|x| x.1.notes).collect();
    assert_eq!(v, [0, 1, 2, 3], "its own first, then each");
    drop(w);
    c.close().wait().unwrap();
}
