use super::*;
use cam::capture::{Preset, Values};
use std::{collections::BTreeMap, fs, io};

type Store = BTreeMap<String, [Option<Values>; 2]>;

pub(super) struct Slots {
    path: Option<PathBuf>,
    saved: Store,
    index: usize,
    error: Option<String>,
}

fn key(now: &Preset) -> String {
    let model = if now.x4 {
        "X4"
    } else if now.x6 {
        "X6"
    } else {
        "X5"
    };
    match now.lens {
        pb::Lens::Both => format!("{model}-{}", now.mode),
        lens => format!("{model}-{lens:?}-{}", now.mode),
    }
}

impl Slots {
    pub(super) fn new(path: Option<PathBuf>) -> Self {
        let mut slots = Self {
            path,
            saved: Store::new(),
            index: 0,
            error: None,
        };
        if let Some(path) = &slots.path {
            match fs::read(path).and_then(|b| Ok(serde_json::from_slice(&b)?)) {
                Ok(saved) => slots.saved = saved,
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => slots.error = Some(format!("Cannot read presets. {e}")),
            }
        }
        slots
    }

    fn save(&mut self, now: &Preset) -> io::Result<()> {
        if self.error.is_some() {
            return Err(io::Error::other("Cannot overwrite unreadable presets"));
        }
        let mut next = self.saved.clone();
        next.entry(key(now)).or_default()[self.index] = Some(now.values.clone());
        if let Some(path) = &self.path {
            if let Some(dir) = path.parent() {
                crate::private(dir)?
            }
            let tmp = path.with_extension("new");
            fs::write(&tmp, serde_json::to_vec_pretty(&next)?)?;
            fs::rename(tmp, path)?;
        }
        self.saved = next;
        Ok(())
    }

    pub(super) fn ui(&mut self, ui: &mut Ui, now: &Preset) -> Option<Values> {
        ui.collapsing(t("Capture presets"), |ui| {
            if let Some(error) = &self.error {
                ui.label(error);
                return None;
            }
            if now.lens != pb::Lens::Both {
                if now.x6 {
                    ui.label(t("The X6 shares exposure across lenses. Apply this lens’s preset after switching."));
                }
                ui.label(match now.lens {
                    pb::Lens::Front => t("Front lens · 4K30"),
                    _ => t("Rear lens · 4K30"),
                });
            }
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.index, 0, "A");
                ui.selectable_value(&mut self.index, 1, "B");
                ui.label(if self.path.is_some() {
                    t("Saved on this computer")
                } else {
                    t("This session only")
                });
            });
            let saved = self
                .saved
                .get(&key(now))
                .and_then(|pair| pair[self.index].as_ref());
            let target = saved.unwrap_or(&now.values);
            for (k, sl, label) in conf::KEYS {
                if let Some(v) = target.get(k) {
                    let value = shown(sl, v);
                    let line = match now.values.get(k) {
                        Some(old) if old != v => format!("{} → {value}", shown(sl, old)),
                        None => format!("— → {value}"),
                        _ => value,
                    };
                    ui.label(format!("{}  {line}", t(label)));
                }
            }
            if saved == Some(&now.values) {
                ui.label(t("Matches current settings"));
                return None;
            }
            if let Some(values) = saved {
                ui.label(t(
                    "Changes apply one at a time. If one fails, earlier changes remain.",
                ));
                if ui.button(t("Apply preset")).clicked() {
                    return Some(values.clone());
                }
            }
            let label = if saved.is_some() {
                "Replace with current settings"
            } else {
                "Save current settings"
            };
            if ui.button(t(label)).clicked()
                && let Err(e) = self.save(now)
            {
                self.error = Some(format!("Could not save preset. {e}"));
            }
            None
        })
        .body_returned
        .flatten()
    }
}

#[test]
fn local_slots() {
    let dir = crate::clip::tests::Tmp::new("capture-presets");
    let file = dir.0.join("config").join("presets.json");
    let open = || Slots::new(Some(file.clone()));
    let mut slots = open();
    let mut p = Preset {
        x6: false,
        x4: false,
        lens: pb::Lens::Both,
        mode: "PHOTO_SINGLE".into(),
        values: Values::from([("white_balance".into(), "4000".into())]),
    };
    slots.save(&p).unwrap();
    slots.index = 1;
    p.values.insert("white_balance".into(), "5000".into());
    slots.save(&p).unwrap();
    p.x6 = true;
    slots.save(&p).unwrap();
    p.x6 = false;
    p.mode = "VIDEO_NORMAL".into();
    slots.save(&p).unwrap();
    for (lens, wb) in [(pb::Lens::Front, "5200"), (pb::Lens::Rear, "5600")] {
        p.lens = lens;
        p.values.insert("white_balance".into(), wb.into());
        slots.save(&p).unwrap();
    }
    p.x6 = true;
    for (lens, wb) in [(pb::Lens::Front, "4000"), (pb::Lens::Rear, "4400")] {
        p.lens = lens;
        p.values.insert("white_balance".into(), wb.into());
        slots.save(&p).unwrap();
    }
    p.x6 = false;
    p.x4 = true;
    p.values.insert("white_balance".into(), "4800".into());
    slots.save(&p).unwrap();
    let saved = open().saved;
    assert_eq!(saved.len(), 8);
    for (slot, wb) in [
        ("X4-Rear-VIDEO_NORMAL", "4800"),
        ("X6-Front-VIDEO_NORMAL", "4000"),
        ("X6-Rear-VIDEO_NORMAL", "4400"),
        ("X5-VIDEO_NORMAL", "5000"),
        ("X5-Front-VIDEO_NORMAL", "5200"),
        ("X5-Rear-VIDEO_NORMAL", "5600"),
    ] {
        assert_eq!(saved[slot][1].as_ref().unwrap()["white_balance"], wb);
    }
    assert_eq!(
        saved["X5-PHOTO_SINGLE"][0].as_ref().unwrap()["white_balance"],
        "4000"
    );
    assert_eq!(
        saved["X5-PHOTO_SINGLE"][1].as_ref().unwrap()["white_balance"],
        "5000"
    );
    assert!(saved["X6-PHOTO_SINGLE"][0].is_none());
    fs::write(&file, "broken").unwrap();
    assert!(open().save(&p).is_err());
    assert_eq!(fs::read_to_string(file).unwrap(), "broken");
}
