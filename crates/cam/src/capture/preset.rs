//! Desktop presets use only previously verified setting writes. Model, mode,
//! lens selection and the values shown for review must still match at Apply.
use super::*;
use std::collections::BTreeMap;

pub type Values = BTreeMap<String, String>;

#[derive(Debug, Clone, PartialEq)]
pub struct Preset {
    pub x6: bool,
    pub x4: bool,
    pub lens: pb::Lens,
    pub mode: String,
    pub values: Values,
}

fn checked(x6: bool, lens: pb::Lens, mode: &str, key: &str) -> bool {
    if lens != pb::Lens::Both {
        mode == "VIDEO_NORMAL"
            && match key {
                "exposure_program"
                | "exposure_iso"
                | "exposure_shutter_speed"
                | "white_balance" => true,
                "fov_type" => !x6,
                "exposure_bias" | "video_iso_top_limit" => x6,
                _ => false,
            }
    } else if x6 {
        conf::x6_checked(mode, key)
    } else {
        conf::CHECKED.contains(&(mode, key))
    }
}

impl St {
    fn preset_key(&self, lens: pb::Lens, m: &str, k: &str) -> bool {
        if self.is_x4() {
            // Avoid restoring hidden manual axes or changing the capture size.
            matches!(
                k,
                "white_balance"
                    | "exposure_bias"
                    | "photography_self_timer"
                    | "fov_type"
                    | "color_mode"
            ) && self.x4_control(m, k)
        } else {
            checked(self.x6, lens, m, k)
        }
    }

    pub fn preset(&self) -> Option<Preset> {
        let m = self.mode.as_deref()?;
        let lens = pb::Lens::try_from(self.o.lens).ok()?;
        // Keep existing panoramic slots independent of the tested
        // single-lens profile. A preset must never select a sensor or rate.
        let x6_pro = self.x6
            && !self.both
            && self.o.firmware == "v1.4.165"
            && !self.o.stitching
            && self.video_option(VideoOption::Pro(true)) == Some(VideoOption::Pro(true))
            && [pb::Param::WhiteBalance, pb::Param::Ev, pb::Param::IsoMax]
                .iter()
                .all(|&p| self.param_keys.contains(&(p as i32)));
        if self.both != (lens == pb::Lens::Both)
            || !self.both
                && !((self.x4_usb || self.x5_usb || x6_pro)
                    && m == "VIDEO_NORMAL"
                    && self.po.resolution == 24
                    && self.param_keys.contains(&(pb::Param::Resolution as i32))
                    && conf::active(&self.o, m, self.x6))
            || !conf::known(&self.o)
            || self.vals.as_deref() != Some(m)
            || self.cap != 0
        {
            return None;
        }
        let md = self.conf.as_ref()?.block(self.both)?.mode(m)?;
        let mut values = Values::new();
        for (key, slot, _) in conf::KEYS {
            if self.preset_key(lens, m, key)
                && let Some(v) = self.cur(md, key)
                && self.allowed(key).contains(&v)
                && conf::write(slot, &v, &self.po, conf::func(m)?, conf::photo(m)).is_some()
            {
                values.insert(key.into(), v);
            }
        }
        (!values.is_empty()).then(|| Preset {
            x6: self.x6,
            x4: self.x4_usb,
            lens,
            mode: m.into(),
            values,
        })
    }
}

impl W {
    pub(super) fn preset(
        &mut self,
        c: &Camera,
        sid: u32,
        before: Preset,
        values: Values,
    ) -> link::Result<Out> {
        let mut applied = 0;
        let result = (|| -> Result<(), String> {
            if self.sid != sid || c.is_x6() != before.x6 {
                return Err("camera changed".into());
            }
            self.load();
            if (before.x6 || before.x4)
                && before.lens != pb::Lens::Both
                && c.active_sensor().wait().map_err(|e| e.to_string())?.device != before.lens as i32
            {
                return Err("active lens changed".into());
            }
            if self.st.preset().as_ref() != Some(&before) {
                return Err("settings changed or camera busy. Review again".into());
            }
            let m = &before.mode;
            let md = self
                .st
                .conf
                .as_ref()
                .unwrap()
                .block(self.st.both)
                .unwrap()
                .mode(m)
                .unwrap();
            // Validate the whole saved slot before the first write. Settings with dependencies
            // may only become selectable after a preceding write (e.g. ISO after Manual).
            if values.is_empty()
                || values.iter().any(|(k, v)| {
                    !self.st.preset_key(before.lens, m, k)
                        || !(before.x6 && k == "video_iso_top_limit" && v == "0")
                            && !md
                                .keys
                                .iter()
                                .any(|key| key.name == *k && key.all().contains(&v.as_str()))
                })
            {
                return Err("unsupported preset".into());
            }
            let mut pending = values.clone();
            while !pending.is_empty() {
                let now = self
                    .st
                    .preset()
                    .filter(|p| p.mode == *m && p.lens == before.lens)
                    .ok_or("camera busy or mode changed")?;
                pending.retain(|k, v| now.values.get(k) != Some(v));
                if pending.is_empty() {
                    break;
                }
                let Some((key, _, label)) = conf::KEYS.into_iter().find(|(k, _, _)| {
                    pending
                        .get(*k)
                        .is_some_and(|v| self.st.allowed(k).contains(v))
                }) else {
                    return Err("remaining settings are unavailable in this configuration".into());
                };
                let value = pending.remove(key).unwrap();
                match self.set(c, key, &value).map_err(|e| e.to_string())? {
                    Out::Sent(_) => (),
                    Out::No(s) | Out::Failed(s) => return Err(s),
                }
                if !self.st.preset().is_some_and(|p| {
                    p.mode == *m && p.lens == before.lens && p.values.get(key) == Some(&value)
                }) {
                    return Err(format!("{label} could not be confirmed"));
                }
                applied += 1;
            }
            let after = self.st.preset().ok_or("could not read settings")?;
            if after.lens != before.lens
                || after.mode != *m
                || values.iter().any(|(k, v)| after.values.get(k) != Some(v))
            {
                return Err("a later change affected an earlier setting".into());
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.note(
                    format!("Preset applied. Settings changed: {applied}."),
                    false,
                );
                Ok(Out::Sent(None))
            }
            Err(e) => {
                let s = format!("Preset stopped. Confirmed changes: {applied}. {e}");
                self.note(s.clone(), true);
                Ok(Out::No(s))
            }
        }
    }
}

#[test]
fn simulated_preset() {
    use crate::sim;
    let f = sim::card(&[]);
    sim::capture(&mut f.lock().unwrap());
    let data = f.clone();
    let mut handler = sim::handler(f.clone());
    let mut calls = 0;
    let (c, _ev, _sim) = Camera::sim(
        move |op, b| {
            if op == code::WRITE_PARAMS {
                calls += 1;
                // Acknowledge the sixth change without actually applying it.
                if calls == 6 {
                    return (200, vec![]);
                }
            }
            handler(op, b)
        },
        move |uri| data.lock().unwrap().data.get(uri).cloned(),
        1_000_000,
    )
    .unwrap();
    let (tx, _) = mpsc::channel();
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
    w.cmd(Cmd::Cam(4, Some(c.clone())));
    let photo = w.st.preset().unwrap();
    assert!(!photo.values.contains_key("exposure_bias"));
    let mut changed = photo.values.clone();
    changed.insert("white_balance".into(), "4000".into());
    changed.insert("photography_self_timer".into(), "2".into());
    let mut bad = changed.clone();
    bad.insert("exposure_bias".into(), "0.3".into());
    let writes = || sim::count(&f, code::WRITE_PARAMS);
    let mut invalid = changed.clone();
    invalid.insert("photography_self_timer".into(), "999".into());
    for (sid, values) in [(3, changed.clone()), (4, bad), (4, invalid)] {
        assert!(matches!(
            w.preset(&c, sid, photo.clone(), values),
            Ok(Out::No(_))
        ));
        assert_eq!(writes(), 0);
    }
    assert!(matches!(
        w.preset(&c, 4, photo.clone(), changed.clone()),
        Ok(Out::Sent(_))
    ));
    assert_eq!(writes(), 2);
    let current = w.st.preset().unwrap();
    assert_eq!(current.values, changed);
    assert!(matches!(
        w.preset(&c, 4, photo.clone(), photo.values.clone()),
        Ok(Out::No(_))
    ));
    assert_eq!(writes(), 2);
    w.preset(&c, 4, current, photo.values.clone()).unwrap();
    assert_eq!(w.st.preset(), Some(photo));
    let before = w.st.preset().unwrap();
    assert!(
        matches!(w.preset(&c,4,before,changed),Ok(Out::No(s)) if s.contains("Confirmed changes: 1"))
    );
    let partial = w.st.preset().unwrap();
    assert_eq!(partial.values["white_balance"], "4000");
    assert_eq!(partial.values["photography_self_timer"], "0");
    w.st.cap = 1;
    assert!(w.st.preset().is_none());
    w.st.cap = 0;
    w.st.x6 = true;
    assert_eq!(
        w.st.preset().unwrap().values.keys().collect::<Vec<_>>(),
        ["exposure_bias", "photography_self_timer", "white_balance"]
    );
    w.st.both = false;
    assert!(w.st.preset().is_none());
    w.st.x6 = false;
    w.mode(&c, "VIDEO_NORMAL").unwrap();
    let auto = w.st.preset().unwrap();
    let mut manual = auto.values.clone();
    manual.insert("exposure_program".into(), "MANUAL".into());
    manual.insert("exposure_iso".into(), "400".into());
    assert!(matches!(
        w.preset(&c, 4, auto.clone(), manual.clone()),
        Ok(Out::Sent(_))
    ));
    let current = w.st.preset().unwrap();
    assert_eq!(current.values, manual);
    assert!(matches!(
        w.preset(&c, 4, current, auto.values.clone()),
        Ok(Out::Sent(_))
    ));
    assert_eq!(w.st.preset(), Some(auto));
    c.close().wait().unwrap();
}
