//! Read-only X6 choices. Never report an advertised value as an active setting.
use super::*;

fn options<'a>(s: &St, md: &conf::Mode, key: &'a conf::Key) -> (Vec<&'a str>, bool) {
    let current = |k: &str| {
        if s.vals.as_ref() != Some(&md.name) || s.mode != s.vals {
            return None;
        }
        s.cur(md, k)
    };
    if key.dep.iter().any(|k| current(k).is_none()) {
        return (key.all(), true);
    }
    (
        key.allowed(&current).iter().map(String::as_str).collect(),
        false,
    )
}

pub(super) fn panel(ui: &mut Ui, s: &St, md: &conf::Mode) {
    let mut opened = false;
    for (name, label) in [
        ("iq_3a_mode", "Exposure controls"),
        ("iq_color_mode", "Image profile"),
        ("sharpness_level", "Sharpness"),
        ("dark_eis_enable", "Low-light stabilization"),
        ("filter_mode", "Filter"),
    ] {
        use cam::capture::VideoOption::*;
        let control = match name {
            "iq_color_mode" => Some(Normal),
            "iq_3a_mode" => Some(Pro(true)),
            "dark_eis_enable" => Some(DarkEis(true)),
            "sharpness_level" => Some(Sharpness(0)),
            _ => None,
        };
        if control.is_some_and(|option| s.video_option(option).is_some()) {
            continue;
        }
        let Some(k) = md.keys.iter().find(|k| k.name == name) else {
            continue;
        };
        let (values, conditional) = options(s, md, k);
        if values.is_empty() {
            continue;
        }
        if !opened {
            ui.separator();
            viewer::text(ui, "Camera options · read only", 12., SECOND);
            viewer::text(ui, "* Choices depend on other camera settings.", 11., QUIET);
            opened = true;
        }
        let text = values
            .iter()
            .map(|&x| match x {
                "true" => t("On"),
                "false" => t("Off"),
                "NORMAL" => t("Normal"),
                "MEDIUM" => t("Medium"),
                "LOW" => t("Low"),
                "HIGH" => t("High"),
                "DOLBY" => "Dolby",
                "PRO" => "Pro",
                _ => x,
            })
            .collect::<Vec<_>>()
            .join(" · ");
        ui.label(
            egui::RichText::new(format!(
                "{}{}",
                t(label),
                if conditional { " *" } else { "" }
            ))
            .color(SECOND)
            .size(12.),
        );
        viewer::text(ui, &text, 12., TEXT);
    }
}

#[test]
fn profile_restrictions() {
    let cf=conf::Conf::parse(37,br#"{"Sphere01F":{"VIDEO_NORMAL":{
       "record_resolution":{"list":{"default":["7680_3840_50","7680_3840_25"]}},
       "iq_color_mode":{"depend_on":["record_resolution"],"list":{"default":["NORMAL","LOG"],"7680_3840_25":["NORMAL"]}}
    }}}"#).unwrap();
    let md = cf.block(true).unwrap().mode("VIDEO_NORMAL").unwrap();
    let k = md.keys.iter().find(|k| k.name == "iq_color_mode").unwrap();
    let mut s = St {
        mode: Some(md.name.clone()),
        ..Default::default()
    };
    s.po.resolution = 166;
    assert!(options(&s, md, k).1);
    s.vals = s.mode.clone();
    assert_eq!(options(&s, md, k), (vec!["NORMAL"], false));
    s.po.resolution = 402;
    assert_eq!(options(&s, md, k), (vec!["NORMAL", "LOG"], false));
}
