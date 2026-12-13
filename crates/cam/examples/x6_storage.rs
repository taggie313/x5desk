//! Compare active and explicit X6 inventories without downloading media or printing file names.
//! Run with the camera idle and preview stopped. Repeat after switching storage on the camera.
use link::{
    Camera,
    pb::{self, Setting::*, Volume},
};

use prost::Message;
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn idle(c: &Camera) -> Result<()> {
    if c.capture_status().wait()?.state != 0 {
        return Err("capture in progress".into());
    }
    Ok(())
}

struct Inventory {
    paths: BTreeSet<String>,
    // One original per reported guard code for comparison with its trailer.
    samples: BTreeMap<u32, String>,
}

fn inventory(c: &Camera, v: Volume) -> Result<Inventory> {
    let mut samples = BTreeMap::new();
    let mut paths = BTreeSet::new();
    for media in [pb::Media::VideoPhoto, pb::Media::Raw] {
        idle(c)?;
        paths.extend(c.files(media, v).wait()?);
    }
    idle(c)?;
    let entries = c.file_infos(v).wait()?;
    let items = cam::album::group(
        &paths.iter().cloned().collect::<Vec<_>>(),
        &entries,
        &Default::default(),
    );
    let mut guards = BTreeMap::new();
    let mut unknown = 0;
    for item in &items {
        match item.recorded_guard {
            Some(cam::album::RecordedGuard::X6(value)) => {
                *guards.entry(value).or_insert(0usize) += 1;
                samples.entry(value).or_insert_with(|| item.uris[0].clone());
            }
            _ => unknown += 1,
        }
    }
    println!(
        "{v:?}: {} unique files, {} metadata entries, {} album items, X6 guard codes {guards:?}, other or missing {unknown}",
        paths.len(),
        entries.len(),
        items.len()
    );
    Ok(Inventory { paths, samples })
}

fn check(c: &Camera) -> Result<()> {
    idle(c)?;
    let state = || c.settings(&[Model, Firmware, Storage, Storages]).wait();
    let before = state()?;
    if before.model != "Insta360 X6" || before.firmware != "v1.4.165" {
        return Err("expected X6 v1.4.165".into());
    }
    let active = before.storage.as_ref().ok_or("no active storage")?.volume;
    println!("Active volume {active}");
    for volume in [Volume::Internal, Volume::Sd] {
        if !before.storages.iter().any(|s| {
            s.volume == volume as i32
                && matches!(
                    pb::Card::try_from(s.card),
                    Ok(pb::Card::Ok | pb::Card::Full)
                )
        }) {
            return Err("both volumes must be readable".into());
        }
    }
    let internal = inventory(c, Volume::Internal)?;
    let sd = inventory(c, Volume::Sd)?;
    let default = inventory(c, Volume::Camera)?;
    for (code, path) in &default.samples {
        // READ_EXTRA has no volume selector. Skip ambiguous paths.
        if internal.paths.contains(path) == sd.paths.contains(path) {
            println!("Guard {code}: no unambiguous sample");
            continue;
        }
        idle(c)?;
        let raw = c.file_extra(path, 1).wait()?;
        let meta = pb::Metadata::decode(raw.as_slice())?;
        if meta.camera_type != "Insta360 X6" || meta.guard_code != Some(*code) {
            return Err("album and original disagree on model or guard code".into());
        }
        println!("Guard {code}: confirmed from original trailer");
    }
    idle(c)?;
    let after = state()?;
    if before.storage != after.storage || before.storages != after.storages {
        return Err("storage changed during comparison".into());
    }
    println!(
        "Shared paths {}, default equals internal {}, default equals SD {}",
        internal.paths.intersection(&sd.paths).count(),
        default.paths == internal.paths,
        default.paths == sd.paths
    );
    Ok(())
}

fn main() -> Result<()> {
    let (c, _events) = Camera::x6_usb().wait()?;
    let result = check(&c);
    let close = c.close().wait();
    result?;
    Ok(close?)
}
