//! cargo run -q -p link --example x6_preview | ffplay -autoexit -an -f hevc -i pipe:0
use std::{
    io::{self, IsTerminal, Write},
    time::Duration,
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    if io::stdout().is_terminal() {
        return Err("pipe stdout to an HEVC decoder".into());
    }
    let mut session = link::x6::Session::open()?;
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(16);
    let writer = std::thread::spawn(move || -> io::Result<()> {
        let mut out = io::stdout().lock();
        for packet in rx {
            out.write_all(&packet)?;
            out.flush()?;
        }
        Ok(())
    });
    let mut full = false;
    let result = session.preview(Duration::from_secs(30), |frame| {
        match tx.try_send(frame.data) {
            Ok(()) => true,
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                full = true;
                false
            }
            Err(_) => false,
        }
    });
    drop(tx);
    let closed = session.close();
    result?;
    closed?;
    if full {
        return Err("decoder too slow".into());
    }
    match writer.join().map_err(|_| "writer failed")? {
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => (),
        other => other?,
    }
    Ok(())
}
