//! Already connected to an X6 AP. Set X6_CLIENT_ID to a stable client UUID.
//! Probe identity and idle state first. No preview or media operation by default.
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let ip = args.next().ok_or("expected camera IPv4 address")?.parse()?;
    let action = args.collect::<Vec<_>>();
    let mut session = link::x6::Session::wifi(ip, &std::env::var("X6_CLIENT_ID")?)?;
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        let state = session.status()?.1.state;
        println!(
            "{} {} capture state {state}",
            session.model, session.firmware
        );
        if state != 0 && !action.is_empty() {
            return Err("camera busy".into());
        }
        match action.as_slice() {
            [] => (),
            [cmd] if cmd == "preview" => {
                let mut packets = 0;
                session.preview(Duration::from_secs(5), |_| {
                    packets += 1;
                    true
                })?;
                println!("{packets} video packets");
            }
            [cmd] if cmd == "list" => {
                for uri in session.media()? {
                    println!("{uri:?}");
                }
            }
            [cmd, uri, dst] if cmd == "copy" => {
                println!("{} bytes", session.download(uri, dst.as_ref())?)
            }
            _ => return Err("usage: x6_wifi IP [preview | list | copy URI DESTINATION]".into()),
        }
        Ok(())
    })();
    let closed = session.close();
    result?;
    Ok(closed?)
}
