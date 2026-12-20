//! Pipe a bounded X6 USB preview to a local HEVC decoder. Diagnostics go to stderr.
use link::{Camera, Event, Note, pb, stream};
use std::{
    io::{self, Write},
    sync::mpsc::{Receiver, RecvTimeoutError, TrySendError, sync_channel},
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn preview(camera: &Camera, events: &Receiver<Event>, duration: Duration) -> Result<()> {
    let id = camera
        .settings(&[pb::Setting::Model, pb::Setting::Firmware])
        .wait()?;
    if id.model != "Insta360 X6"
        || id.firmware.is_empty()
        || camera.capture_status().wait()?.state != 0
    {
        return Err("expected an idle X6".into());
    }
    let (tx, rx) = sync_channel::<Vec<u8>>(16);
    let writer = std::thread::spawn(move || -> io::Result<()> {
        let mut out = io::stdout().lock();
        for data in rx {
            out.write_all(&data)?;
            out.flush()?;
        }
        Ok(())
    });
    let start = Instant::now();
    let result = (|| -> Result<()> {
        camera.live_start().wait()?;
        let mut count = 0;
        let mut first = None;
        while start.elapsed() < duration {
            match events.recv_timeout(Duration::from_millis(150)) {
                Ok(Event::Frame(frame)) if frame.kind == stream::VIDEO => {
                    first.get_or_insert(start.elapsed());
                    match tx.try_send(frame.data) {
                        Ok(()) => count += 1,
                        Err(TrySendError::Disconnected(_)) => break,
                        Err(TrySendError::Full(_)) => {
                            return Err("preview consumer too slow".into());
                        }
                    }
                }
                Ok(Event::Note(Note::Live(info))) => {
                    eprintln!("{}x{} {} fps", info.width, info.height, info.fps)
                }
                Ok(Event::Closed(e)) => return Err(e.into()),
                Err(RecvTimeoutError::Disconnected) => return Err("camera disconnected".into()),
                _ => {}
            }
        }
        eprintln!("{count} video packets, first at {first:?}");
        if count < 2 {
            return Err("no continuous video".into());
        }
        Ok(())
    })();
    drop(tx);
    let stop = camera.live_stop().wait();
    let idle = camera.capture_status().wait();
    result?;
    stop?;
    if idle?.state != 0 {
        return Err("camera no longer idle".into());
    }
    match writer.join().map_err(|_| "preview writer failed")? {
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => eprintln!("viewer closed"),
        other => other?,
    }
    Ok(())
}

fn main() -> Result<()> {
    use std::io::IsTerminal;
    let seconds: u64 = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "10".into())
        .parse()?;
    if io::stdout().is_terminal() || !(3..=300).contains(&seconds) {
        return Err("pipe stdout to an HEVC decoder and choose 3 to 300 seconds".into());
    }
    let (camera, events) = Camera::x6_usb().wait()?;
    let result = preview(&camera, &events, Duration::from_secs(seconds));
    let closed = camera.close().wait();
    result?;
    Ok(closed?)
}
