//! No arguments lists the current volume. Pass a listed URI and a fresh destination to copy one file.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let mut session = link::x6::Session::open()?;
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        match args.as_slice() {
            [] => {
                for uri in session.media()? {
                    println!("{uri:?}");
                }
            }
            [uri, dst] => println!(
                "{} bytes",
                session.download(uri.to_str().ok_or("invalid URI")?, dst.as_ref())?
            ),
            _ => return Err("usage: x6_media [URI DESTINATION]".into()),
        }
        Ok(())
    })();
    let closed = session.close();
    result?;
    Ok(closed?)
}
