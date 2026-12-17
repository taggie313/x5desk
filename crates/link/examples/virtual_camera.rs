//! One hex transfer per line, one hex response or ERR line. No sockets.
use link::virtual_camera::{Device, Model};
use std::io::{self, BufRead, Write};
fn demo(device: Device) -> link::Result<()> {
    use link::pb::{Lens, RecordMode, Setting};
    let (camera, _events) = device.open().wait()?;
    let settings = camera
        .settings(&[Setting::Model, Setting::Firmware])
        .wait()?;
    println!("{} ({})", settings.model, settings.firmware);
    camera.set_active_sensor(Lens::Front).wait()?;
    println!(
        "Requested Front, read {:?}",
        camera.active_sensor().wait()?.device()
    );
    camera.start_capture(RecordMode::Normal).wait()?;
    camera.set_active_sensor(Lens::Rear).wait()?;
    println!(
        "Requested Rear while {:?}, read {:?}",
        camera.capture_status().wait()?.state(),
        camera.active_sensor().wait()?.device()
    );
    let file = camera.stop_capture(RecordMode::Normal).wait()?;
    println!(
        "Stopped, read {:?}, simulated URI {}",
        camera.capture_status().wait()?.state(),
        file.uri
    );
    camera.close().wait()
}

fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let usage = || {
        eprintln!("virtual_camera X4|X5|X6 [--demo] [--ignore-lens]");
        std::process::exit(2)
    };
    let mut d = Device::new(match args.first().map(String::as_str) {
        Some("X4") => Model::X4,
        Some("X5") => Model::X5,
        Some("X6") => Model::X6,
        _ => usage(),
    });
    let mut show = false;
    for flag in &args[1..] {
        match flag.as_str() {
            "--ignore-lens" => d.ignore_lens = true,
            "--demo" => show = true,
            _ => {
                usage();
            }
        }
    }
    if show {
        return demo(d).map_err(io::Error::other);
    }
    let mut out = io::stdout().lock();
    let mut drop_reply = false;
    for line in io::stdin().lock().lines() {
        let s = line?;
        let s = s.trim();
        if s == "!lose-next" {
            drop_reply = true;
            writeln!(out, "ARMED")?;
            continue;
        }
        if !s.is_ascii() || s.len() % 2 != 0 || s.len() > 1_048_576 {
            writeln!(out, "ERR invalid hex length")?;
            continue;
        }
        let bytes = (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16))
            .collect::<Result<Vec<_>, _>>();
        match bytes
            .map_err(|_| "invalid hex")
            .and_then(|p| d.exchange(&p))
        {
            Ok(_) if std::mem::take(&mut drop_reply) => writeln!(out, "LOST")?,
            Ok(reply) => {
                for b in reply {
                    write!(out, "{b:02x}")?;
                }
                writeln!(out)?;
            }
            Err(e) => writeln!(out, "ERR {e}")?,
        }
    }
    Ok(())
}
