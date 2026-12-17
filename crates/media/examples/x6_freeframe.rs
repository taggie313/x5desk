//! Check original X6 FreeFrame clips in argument order without printing paths or identifiers.
use media::{insv::Trailer, mp4::Mp4};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let paths = std::env::args_os().skip(1);
    if paths.len() == 0 {
        return Err("expected at least one original FreeFrame MP4".into());
    }
    for (index, path) in paths.enumerate() {
        let m = Trailer::open(&path)?.meta;
        let movie = Mp4::open(&path)?;
        let mut video = movie.tracks.iter().filter(|t| t.handler == *b"vide");
        let track = video.next().ok_or("missing video track")?;
        let [w, h] = m.resolution;
        let fps = m.fps.round();
        if m.camera != "Insta360 X6"
            || m.category != 3
            || video.next().is_some()
            || track.width != track.height
            || m.dimension != [track.width, track.height]
            || w.min(h) == 0
            || w.max(h) != track.width
            || !matches!(track.width, 3840 | 6016)
            || !matches!(fps as u32, 25 | 30 | 50 | 60)
            || (m.fps - fps).abs() > 0.1
            || m.frames == 0
            || m.frames as usize != track.samples.len()
        {
            return Err(format!(
                "clip {} has inconsistent or unsupported metadata",
                index + 1
            )
            .into());
        }
        if std::env::var_os("X5_FREEFRAME_GEOMETRY").is_some() {
            println!("{} {} {} {}", m.crop, m.shift[0], m.shift[1], m.calib);
            continue;
        }
        println!(
            "clip {} profile {w}_{h}_{fps} encoded {}x{} frames {}",
            index + 1,
            track.width,
            track.height,
            m.frames
        );
    }
    Ok(())
}
