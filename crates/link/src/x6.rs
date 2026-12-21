//! X6 status and explicit preview session. Do not expose the full X5 command set:
//! the camera worker would set the clock and start album and preview jobs.
use crate::{Camera, Error, Event, Result, pb, start, usb};
use std::{
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

pub struct Session {
    camera: Camera,
    events: Receiver<Event>,
    pub model: String,
    pub firmware: String,
}

impl Session {
    /// A validated settings response with the request ID proves the camera is
    /// listening. Old heartbeats can be queued when the USB interface reopens.
    pub fn open() -> Result<Self> {
        Self::identify(start(usb::Usb::open_x6, None))
    }

    /// Experimental. Join the camera AP first and supply a persistent client ID.
    /// The camera may request approval. Only control uses UCD2, media uses HTTP.
    pub fn wifi(ip: std::net::Ipv4Addr, client: &str) -> Result<Self> {
        Self::network((ip, 6666).into(), (ip, 80).into(), client)
    }

    fn network(
        control: std::net::SocketAddr,
        web: std::net::SocketAddr,
        client: &str,
    ) -> Result<Self> {
        if client.trim().is_empty() || client.len() > 128 {
            return Err(Error::Unexpected("expected a client ID".into()));
        }
        Self::identify(start(
            move |tx, pool| {
                let mut tcp = crate::tcp::Tcp::open(control, web, tx, pool)?;
                tcp.ucd2 = true;
                Ok(tcp)
            },
            Some(client.into()),
        ))
    }

    fn identify(opening: crate::Opening) -> Result<Self> {
        let (camera, events) = opening.wait()?;
        let s = camera
            .settings(&[pb::Setting::Model, pb::Setting::Firmware])
            .wait()?;
        if s.model != "Insta360 X6" || s.firmware.trim().is_empty() {
            return Err(Error::Unexpected(format!(
                "not an X6 that answers: model {:?}, firmware {:?}",
                s.model, s.firmware
            )));
        }
        Ok(Self {
            camera,
            events,
            model: s.model,
            firmware: s.firmware,
        })
    }

    /// Battery, storage and capture status. A session that ended says why, whether it ended between reads or during
    /// this one: a read it fails only gets `Closed`.
    pub fn status(&self) -> Result<(pb::Settings, pb::CaptureStatus)> {
        // the notifications since the last read are not needed
        let closed = |e| match e {
            Event::Closed(e) => Some(e),
            _ => None,
        };
        if let Some(e) = self.events.try_iter().find_map(closed) {
            return Err(e);
        }
        self.read().map_err(|e| match e {
            Error::Closed => self.cause(),
            e => e,
        })
    }

    fn read(&self) -> Result<(pb::Settings, pb::CaptureStatus)> {
        let s = self
            .camera
            .settings(&[pb::Setting::Battery, pb::Setting::Storage])
            .wait()?;
        // The legacy helper defaults an absent status to idle. Require presence here.
        let capture = self
            .camera
            .send(crate::code::CAPTURE_STATUS, vec![], crate::T, |b| {
                crate::dec::<pb::CaptureStatusReply>(b)?
                    .status
                    .ok_or_else(|| Error::Unexpected("no capture status".into()))
            })
            .wait()?;
        Ok((s, capture))
    }

    /// Why the session ended: its closing event, which the I/O thread sends right after failing the pending requests
    /// (then it drops the channel), else `Closed`.
    fn cause(&self) -> Error {
        let end = Instant::now() + Duration::from_secs(1);
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            match self.events.recv_timeout(left) {
                Ok(Event::Closed(e)) => return e,
                Ok(_) => {}
                Err(_) => break,
            }
        }
        Error::Closed
    }

    /// Deliver Annex B HEVC packets until the sink returns false or the deadline expires.
    /// The sink must return promptly. The caller retains the session for status and close.
    pub fn preview(
        &mut self,
        duration: Duration,
        mut sink: impl FnMut(crate::Frame) -> bool,
    ) -> Result<()> {
        if duration.is_zero() || duration > Duration::from_secs(300) {
            return Err(Error::Unexpected(
                "preview duration outside (0, 300] seconds".into(),
            ));
        }
        if self.status()?.1.state != 0 {
            return Err(Error::Busy);
        }
        // Never let a stalled decoder block the I/O thread or accumulate an unbounded
        // queue. The UCD2 parser caps each stream envelope at 2 MiB.
        let (tx, frames) = std::sync::mpsc::sync_channel(8);
        let full = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.camera
            .0
            .0
            .send(crate::Msg::Video(tx, full.clone()))
            .map_err(|_| Error::Closed)?;
        let run = (|| {
            self.camera.live_start().wait()?;
            let end = Instant::now() + duration;
            let mut received = false;
            while let Some(left) = end.checked_duration_since(Instant::now()) {
                match frames.recv_timeout(left) {
                    Ok(f) => {
                        if full.load(std::sync::atomic::Ordering::Relaxed) {
                            return Err(Error::Unexpected("preview sink fell behind".into()));
                        }
                        received = true;
                        if !sink(f) {
                            break;
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        return Err(self.cause());
                    }
                    Err(_) => break,
                }
            }
            if received {
                Ok(())
            } else {
                Err(Error::Timeout)
            }
        })();
        let stop = self.camera.live_stop().wait();
        run.and(stop)
    }

    /// Video and photo paths on the current volume only. The X6 GET request has no separate volume selector.
    pub fn media(&self) -> Result<Vec<String>> {
        self.camera
            .files(pb::Media::VideoPhoto, pb::Volume::Camera)
            .wait()
    }

    /// Transfer one listed original at a time, with one HTTP connection. Choose a fresh local destination.
    pub fn download(&mut self, uri: &str, dst: &std::path::Path) -> Result<u64> {
        self.download_while(uri, dst, |_, _| true)
    }

    /// Return false to request cancellation. A completed transfer wins a race with
    /// cancellation. Partial bytes stay under .part, never at the final name.
    pub fn download_while(
        &mut self,
        uri: &str,
        dst: &std::path::Path,
        mut keep: impl FnMut(u64, u64) -> bool,
    ) -> Result<u64> {
        use std::sync::atomic::Ordering::Relaxed;
        if !media_path(uri) || !self.media()?.iter().any(|s| s == uri) {
            return Err(Error::Unexpected("expected a listed X6 media path".into()));
        }
        for suffix in ["", ".part", ".part.todo", ".part.todo.new"] {
            let mut path = dst.as_os_str().to_owned();
            path.push(suffix);
            match std::fs::symlink_metadata(path) {
                Ok(_) => return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists).into()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
        }
        if !keep(0, 0) {
            return Err(Error::Cancelled);
        }
        let transfer = self.camera.download(uri, dst, 1);
        loop {
            match transfer.done.0.recv_timeout(Duration::from_millis(40)) {
                Ok(result) => return result,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Err(Error::Closed),
                Err(_) => {
                    if !keep(
                        transfer.prog.done.load(Relaxed),
                        transfer.prog.total.load(Relaxed),
                    ) {
                        transfer.prog.cancel.store(true, Relaxed);
                        return transfer.done.wait();
                    }
                }
            }
        }
    }

    pub fn close(self) -> Result<()> {
        self.camera.close().wait()
    }
}

fn media_path(uri: &str) -> bool {
    uri.strip_prefix("/DCIM/").is_some_and(|rest| {
        rest.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Link, Msg, code, framing::Framing, ucd2, wire};
    use prost::Message;
    use std::sync::mpsc::Sender;

    #[derive(Clone, Copy)]
    enum Scenario {
        Normal,
        Burst,
        Preview,
        Media,
        Partial,
        WrongModel,
        Unplug,
        BadCrc,
        MissingStatus,
        /// A corrupt packet after the first whole status read.
        BadCrcLater,
    }

    struct Device {
        tx: Sender<Msg>,
        scenario: Scenario,
        sent: usize,
    }

    impl Link for Device {
        fn framing(&self) -> Framing {
            Framing::Ucd2(0)
        }
        fn send(&mut self, b: &[u8]) -> std::io::Result<()> {
            // Count independently of the sender, including interleaved heartbeats.
            assert_eq!(usize::from(b[7]), self.sent % 255 + 1);
            self.sent += 1;
            let mut then = None;
            let response = match ucd2::decode(b).unwrap() {
                ucd2::Packet::Heartbeat(_) => {
                    // A stale fragment followed by a split heartbeat.
                    if self.sent == 1 {
                        self.tx.send(Msg::Rx(vec![0xaa, 0xbb])).unwrap();
                    }
                    ucd2::encode(5, 0, &[])
                }
                ucd2::Packet::Message {
                    code: method,
                    id,
                    body,
                    end: true,
                    notification: false,
                    ..
                } => {
                    let mut p = wire::message_header(200, id, true).to_vec();
                    match method {
                        code::READ_SETTINGS => {
                            let keys = pb::ReadSettings::decode(body).unwrap().keys;
                            let mut settings = pb::Settings::default();
                            if keys == [pb::Setting::Model as i32, pb::Setting::Firmware as i32] {
                                // A delayed reply from a previous session must not satisfy this read.
                                let stale = wire::message_header(200, id ^ 1, true);
                                self.tx.send(Msg::Rx(ucd2::encode(4, 7, &stale))).unwrap();
                                settings.model = match self.scenario {
                                    Scenario::WrongModel => "unknown",
                                    _ => "Insta360 X6",
                                }
                                .into();
                                settings.firmware = "test".into();
                            } else {
                                assert_eq!(
                                    keys,
                                    [pb::Setting::Battery as i32, pb::Setting::Storage as i32]
                                );
                                match self.scenario {
                                    Scenario::Unplug => {
                                        self.tx.send(Msg::Gone(Error::NoDevice)).unwrap();
                                        return Ok(());
                                    }
                                    Scenario::BadCrc => {
                                        let mut frame = ucd2::encode(4, 1, &p);
                                        frame[7] ^= 1;
                                        self.tx.send(Msg::Rx(frame)).unwrap();
                                        return Ok(());
                                    }
                                    _ => settings.battery = Some(Default::default()),
                                }
                            }
                            pb::ReadSettingsReply {
                                settings: Some(settings),
                                ..Default::default()
                            }
                            .encode(&mut p)
                            .unwrap();
                        }
                        code::CAPTURE_STATUS => {
                            assert!(body.is_empty());
                            if !matches!(self.scenario, Scenario::MissingStatus) {
                                pb::CaptureStatusReply {
                                    status: Some(Default::default()),
                                }
                                .encode(&mut p)
                                .unwrap();
                            }
                            if matches!(self.scenario, Scenario::BadCrcLater) {
                                let mut frame =
                                    ucd2::encode(4, 2, &wire::message_header(200, 0, true));
                                frame[7] ^= 1;
                                then = Some(frame);
                            }
                        }
                        code::START_PREVIEW
                            if matches!(self.scenario, Scenario::Preview | Scenario::Burst) =>
                        {
                            assert!(pb::StartPreview::decode(body).unwrap().video);
                            let count = if matches!(self.scenario, Scenario::Burst) {
                                64
                            } else {
                                1
                            };
                            for kind in [0x30, 0x20].into_iter().cycle().take(count * 2) {
                                let mut packet = vec![kind];
                                packet.extend(42u64.to_le_bytes());
                                packet.extend([0, 0, 1, 7]);
                                self.tx.send(Msg::Rx(ucd2::encode(1, 3, &packet))).unwrap();
                            }
                        }
                        code::STOP_PREVIEW
                            if matches!(self.scenario, Scenario::Preview | Scenario::Burst) =>
                        {
                            assert!(body.is_empty())
                        }
                        code::LIST_FILES
                            if matches!(self.scenario, Scenario::Media | Scenario::Partial) =>
                        {
                            let request = pb::ListFiles::decode(body).unwrap();
                            assert_eq!(request.volume, pb::Volume::Camera as i32);
                            assert_eq!(request.media, pb::Media::VideoPhoto as i32);
                            pb::ListFilesReply {
                                total: 1,
                                uris: vec!["/DCIM/Camera01/test.insv".into()],
                            }
                            .encode(&mut p)
                            .unwrap();
                        }
                        _ => panic!("unexpected command {method}"),
                    }
                    ucd2::encode(4, 0, &p)
                }
                _ => panic!("unexpected packet"),
            };
            for part in response.chunks(5) {
                self.tx.send(Msg::Rx(part.to_vec())).unwrap();
            }
            if let Some(frame) = then {
                self.tx.send(Msg::Rx(frame)).unwrap();
            }
            Ok(())
        }
        fn http_open(
            &mut self,
            framing: &mut crate::framing::Framing,
            c: u32,
            q: &[u8],
        ) -> std::io::Result<()> {
            assert!(matches!(self.scenario, Scenario::Media | Scenario::Partial));
            assert!(q.starts_with(b"GET /DCIM/Camera01/test.insv HTTP/1.1"));
            let mut request = vec![];
            framing.tunnel(&mut request, c, 0x2d, 1024, q);
            self.sent += 1;
            assert_eq!(request[7] as usize, self.sent);
            let mut response = wire::tunnel_header(c, 4, 0).to_vec();
            response.extend(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-3/4\r\nContent-Length: 4\r\nConnection: close\r\n\r\ntest");
            if matches!(self.scenario, Scenario::Partial) {
                response.truncate(response.len() - 2);
            }
            for chunk in ucd2::encode(7, 1, &response).chunks(11) {
                self.tx.send(Msg::Rx(chunk.to_vec())).unwrap();
            }
            Ok(())
        }
        fn http_ack(
            &mut self,
            _: &mut crate::framing::Framing,
            _: u32,
            _: u64,
        ) -> std::io::Result<()> {
            Ok(())
        }
        fn http_close(&mut self, _: &mut crate::framing::Framing, _: u32) -> std::io::Result<()> {
            Ok(())
        }
        fn busy(&self) -> bool {
            false
        }
        fn host(&self) -> &str {
            ""
        }
        fn stop(&mut self) {}
    }

    #[test]
    fn preview_filters_imu_and_returns_to_status() {
        let mut session = open(Scenario::Preview).unwrap();
        let mut packets = vec![];
        session
            .preview(Duration::from_secs(1), |f| {
                packets.push((f.ts, f.data));
                false
            })
            .unwrap();
        assert_eq!(packets, vec![(42, vec![0, 0, 1, 7])]);
        assert_eq!(session.status().unwrap().1.state, 0);
        session.close().unwrap();
    }

    #[test]
    fn bounded_preview_stops_on_overload_and_keeps_control() {
        let mut session = open(Scenario::Burst).unwrap();
        let result = session.preview(Duration::from_secs(1), |_| true);
        assert!(matches!(result,Err(Error::Unexpected(e)) if e.contains("fell behind")));
        assert_eq!(session.status().unwrap().1.state, 0);
        session.close().unwrap();
    }

    #[test]
    fn repeated_starts_cross_sequence_rollover() {
        let mut session = open(Scenario::Preview).unwrap();
        for _ in 0..300 {
            let mut n = 0;
            session
                .preview(Duration::from_secs(1), |_| {
                    n += 1;
                    false
                })
                .unwrap();
            assert_eq!(n, 1);
        }
        session.close().unwrap();
    }

    #[test]
    fn listed_media_download() {
        let mut s = open(Scenario::Media).unwrap();
        let dir = std::env::temp_dir().join(format!("x6-download-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let dst = dir.join("local.insv");
        for uri in ["/CONF", "/DCIM/../other", "/DCIM/file\r\n", "/DCIM/unknown"] {
            assert!(s.download(uri, &dst).is_err());
        }
        let path = &s.media().unwrap()[0];
        assert_eq!(s.download(path, &dst).unwrap(), 4);
        assert_eq!(std::fs::read(&dst).unwrap(), b"test");
        assert!(s.download(path, &dst).is_err());
        s.close().unwrap();
        std::fs::remove_file(dst).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn cancelled_transfer_preserves_partial_and_status() {
        let dir = std::env::temp_dir().join(format!("x6-partial-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let dst = dir.join("copy.insv");
        let uri = "/DCIM/Camera01/test.insv";
        let mut s = open(Scenario::Partial).unwrap();
        let mut progress = (0, 0);
        let result = s.download_while(uri, &dst, |n, total| {
            progress = (n, total);
            n == 0
        });
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
        assert_eq!(progress, (2, 4));
        assert!(!dst.exists());
        assert_eq!(
            &std::fs::read(dir.join("copy.insv.part")).unwrap()[..2],
            b"te"
        );
        assert!(s.download(uri, &dst).is_err());
        assert_eq!(s.status().unwrap().1.state, 0);
        s.close().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn open(scenario: Scenario) -> Result<Session> {
        Session::identify(start(
            move |tx, _| {
                Ok(Device {
                    tx,
                    scenario,
                    sent: 0,
                })
            },
            None,
        ))
    }

    #[test]
    fn read_only_session() {
        let wrong = open(Scenario::WrongModel);
        assert!(
            matches!(&wrong, Err(Error::Unexpected(s)) if s.contains("\"unknown\"")),
            "{:?}",
            wrong.err()
        );
        let session = open(Scenario::Normal).unwrap();
        assert_eq!(session.firmware, "test");
        // Two requests per status read cross the 255 -> 1 boundary twice.
        for _ in 0..260 {
            assert!(session.status().unwrap().0.battery.is_some());
        }
        session.close().unwrap();
    }

    #[test]
    fn missing_is_not_idle() {
        let s = open(Scenario::MissingStatus).unwrap();
        assert!(matches!(s.status(), Err(Error::Unexpected(_))));
        s.close().unwrap();
    }

    /// A read the session's end fails returns why it ended, as does the next read once it ended between reads.
    #[test]
    fn interrupted_status() {
        for scenario in [Scenario::Unplug, Scenario::BadCrc, Scenario::BadCrcLater] {
            let session = open(scenario).unwrap();
            if matches!(scenario, Scenario::BadCrcLater) {
                session.status().unwrap();
            }
            let r = session.status();
            assert!(
                matches!(
                    (scenario, &r),
                    (Scenario::Unplug, Err(Error::NoDevice))
                        | (Scenario::BadCrc | Scenario::BadCrcLater, Err(Error::Desync))
                ),
                "{:?}",
                r.err()
            );
        }
    }

    #[test]
    #[ignore = "requires an X6 in USB Android App mode"]
    fn real_x6() {
        use std::time::{Duration, Instant};
        eprintln!("Waiting up to 90 seconds for an X6. Select Control with Android now.");
        let deadline = Instant::now() + Duration::from_secs(90);
        let session = loop {
            match Session::open() {
                Err(Error::NoDevice) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(250));
                }
                result => break result.unwrap(),
            }
        };
        eprintln!("{} {}", session.model, session.firmware);
        assert!(!session.firmware.is_empty());
        for _ in 0..2 {
            let (s, capture) = session.status().unwrap();
            eprintln!(
                "battery {:?}, storage {:?}, capture {:?}",
                s.battery, s.storage, capture
            );
            assert!(s.battery.is_some());
            std::thread::sleep(Duration::from_millis(1200));
        }
        session.close().unwrap();
    }

    #[test]
    fn wireless_approval_preview_and_http() {
        simulate_wifi(false)
    }

    #[test]
    #[ignore = "one-minute localhost video transport soak"]
    fn wireless_soak() {
        simulate_wifi(true)
    }

    fn simulate_wifi(soak: bool) {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        #[derive(Debug, Clone, Copy, PartialEq)]
        enum Trial {
            Denied,
            Disconnect,
            BadCrc,
            TooLarge,
            Delayed,
            Resume,
            Normal,
        }
        use Trial::*;
        for trial in [
            Denied, Disconnect, BadCrc, TooLarge, Delayed, Resume, Normal,
        ] {
            if soak && trial != Normal {
                continue;
            }
            let denied = trial == Denied;
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let web = TcpListener::bind("127.0.0.1:0").unwrap();
            let http = web.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (mut sock, _) = listener.accept().unwrap();
                sock.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
                let mut stage = 0;
                loop {
                    let mut b = vec![0; 12];
                    if let Err(e) = sock.read_exact(&mut b) {
                        assert_eq!(e.kind(), std::io::ErrorKind::UnexpectedEof);
                        assert_eq!(stage, if denied { 2 } else { 9 }, "{trial:?}");
                        break;
                    }
                    let len = u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize;
                    assert!(len < 4096);
                    b.resize(len + 16, 0);
                    sock.read_exact(&mut b[12..]).unwrap();
                    let reply = match ucd2::decode(&b).unwrap() {
                        ucd2::Packet::Heartbeat(_) => ucd2::encode(5, 0, &[]),
                        ucd2::Packet::Message { code, id, body, .. } => {
                            let mut p = wire::message_header(200, id, true).to_vec();
                            match (stage, code) {
                                (0, code::READ_SETTINGS) | (2, code::READ_SETTINGS) => {
                                    pb::ReadSettingsReply {
                                        settings: Some(pb::Settings {
                                            model: "Insta360 X6".into(),
                                            firmware: "test".into(),
                                            ..Default::default()
                                        }),
                                        ..Default::default()
                                    }
                                    .encode(&mut p)
                                    .unwrap();
                                }
                                (1, code::AUTHORIZE) => {
                                    assert_eq!(
                                        pb::Authorize::decode(body).unwrap().client,
                                        "fixture"
                                    );
                                    pb::AuthorizeReply {
                                        status: match trial {
                                            Denied => 2,
                                            Delayed => 1,
                                            _ => 0,
                                        },
                                        ..Default::default()
                                    }
                                    .encode(&mut p)
                                    .unwrap();
                                }
                                (3, code::READ_SETTINGS) => {
                                    pb::ReadSettingsReply {
                                        settings: Some(Default::default()),
                                        ..Default::default()
                                    }
                                    .encode(&mut p)
                                    .unwrap();
                                }
                                (4, code::CAPTURE_STATUS) => {
                                    pb::CaptureStatusReply {
                                        status: Some(Default::default()),
                                    }
                                    .encode(&mut p)
                                    .unwrap();
                                }
                                (5, code::START_PREVIEW) if soak => {}
                                (5, code::START_PREVIEW) => {
                                    let mut packet = vec![0x20];
                                    packet.extend(42u64.to_le_bytes());
                                    packet.extend([0, 0, 1, 7]);
                                    sock.write_all(&ucd2::encode(1, 3, &packet)).unwrap();
                                }
                                (6, code::STOP_PREVIEW) => {}
                                (7, code::LIST_FILES) => {
                                    pb::ListFilesReply {
                                        total: 1,
                                        uris: vec!["/DCIM/Camera01/test.insv".into()],
                                        ..Default::default()
                                    }
                                    .encode(&mut p)
                                    .unwrap();
                                }
                                (8, code::CAPTURE_STATUS) => {}
                                _ => panic!("unexpected command {code}"),
                            }
                            stage += 1;
                            ucd2::encode(4, 0, &p)
                        }
                        _ => panic!("unexpected packet"),
                    };
                    if stage == 1 && reply[6] == 4 {
                        match trial {
                            Disconnect => return,
                            BadCrc => {
                                let mut damaged = reply;
                                damaged[7] ^= 1;
                                sock.write_all(&damaged).unwrap();
                                return;
                            }
                            TooLarge => {
                                let mut header = reply[..12].to_vec();
                                header[8..].copy_from_slice(&u32::MAX.to_le_bytes());
                                sock.write_all(&header).unwrap();
                                return;
                            }
                            _ => (),
                        }
                    }
                    sock.write_all(&reply).unwrap();
                    if soak && stage == 6 && reply[6] == 4 {
                        // Encoded-packet stand-ins. Validate transport, not HEVC decoding.
                        let mut packet = vec![0u8; 16 * 1024 + 9];
                        packet[0] = 0x20;
                        let start = Instant::now();
                        for n in 0..1800u64 {
                            let ts = n * 1000 / 30;
                            packet[1..9].copy_from_slice(&ts.to_le_bytes());
                            std::thread::sleep(
                                Duration::from_millis(ts).saturating_sub(start.elapsed()),
                            );
                            sock.write_all(&ucd2::encode(1, (n % 255 + 1) as u8, &packet))
                                .unwrap();
                        }
                    }
                    if trial == Delayed && stage == 2 && reply[6] == 4 {
                        for outcome in [4, 0] {
                            std::thread::sleep(Duration::from_millis(25));
                            let mut notice = wire::message_header(8209, 0, true).to_vec();
                            notice[6] |= 0x40;
                            pb::AuthNote {
                                outcome,
                                ..Default::default()
                            }
                            .encode(&mut notice)
                            .unwrap();
                            for part in ucd2::encode(4, 0, &notice).chunks(3) {
                                sock.write_all(part).unwrap();
                            }
                        }
                    }
                }
            });
            let session = Session::network(addr, http, "fixture");
            if matches!(trial, BadCrc | TooLarge) {
                assert!(
                    matches!(session, Err(Error::Desync)),
                    "{trial:?}: {:?}",
                    session.err()
                );
            } else if trial == Disconnect {
                assert!(matches!(session, Err(Error::Io(_) | Error::Closed)));
            } else if denied {
                assert!(matches!(session, Err(Error::Unauthorized(2))));
            } else {
                let mut session = session.unwrap();
                let mut count = 0;
                session
                    .preview(Duration::from_secs(if soak { 75 } else { 2 }), |frame| {
                        if soak {
                            assert_eq!(frame.ts, count * 1000 / 30);
                            assert_eq!(frame.data.len(), 16 * 1024);
                            count += 1;
                            return count < 1800;
                        }
                        assert_eq!(frame.data, [0, 0, 1, 7]);
                        false
                    })
                    .unwrap();
                if soak {
                    assert_eq!(count, 1800);
                }
                let file_server = std::thread::spawn(move || {
                    for attempt in 0..if trial == Resume { 2 } else { 1 } {
                        let (mut stream, _) = web.accept().unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_secs(3)))
                            .unwrap();
                        let mut line = String::new();
                        let mut reader = std::io::BufReader::new(&stream);
                        use std::io::BufRead;
                        reader.read_line(&mut line).unwrap();
                        assert!(line.starts_with("GET /DCIM/Camera01/test.insv HTTP/1.1"));
                        while !line.ends_with("\r\n\r\n") {
                            assert!(reader.read_line(&mut line).unwrap() > 0);
                        }
                        if trial == Resume && attempt == 0 {
                            stream.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-3/4\r\nContent-Length: 4\r\nConnection: close\r\n\r\nte").unwrap();
                            continue;
                        }
                        if attempt == 1 {
                            assert!(
                                line.to_ascii_lowercase().contains("range: bytes=2-"),
                                "{line}"
                            );
                            stream.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 2-3/4\r\nContent-Length: 2\r\nConnection: close\r\n\r\nst").unwrap();
                            continue;
                        }
                        stream.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-3/4\r\nContent-Length: 4\r\nConnection: close\r\n\r\ntest").unwrap();
                    }
                });
                let dir = std::env::temp_dir().join(format!("x6-wifi-{}", std::process::id()));
                std::fs::create_dir(&dir).unwrap();
                let dst = dir.join("copy.insv");
                assert_eq!(
                    session.download("/DCIM/Camera01/test.insv", &dst).unwrap(),
                    4
                );
                assert_eq!(std::fs::read(&dst).unwrap(), b"test");
                file_server.join().unwrap();
                std::fs::remove_file(dst).unwrap();
                std::fs::remove_dir(dir).unwrap();
                session.close().unwrap();
            }
            server.join().unwrap();
        }
    }
}
