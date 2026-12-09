//! Settings: preferences, device facts, and the version footer.

use vela_core::tokens::*;
use vela_core::{pick, timezone_label, Lang, State, TIMEZONES};

use crate::action::{Act, Hit};
use crate::canvas::Canvas;
use crate::widgets;
use crate::{icons, Weight};

const LIST_TOP: f32 = 156.0;
const LIST_ROW: f32 = 27.0;

pub fn hits(st: &State, _lang: Lang) -> Vec<Hit> {
    let mut v = Vec::new();
    if st.wifi.show {
        return crate::screens::wifi::hits(st);
    }
    if st.show_timezone {
        v.push(Hit::new(
            0.0,
            0.0,
            SCREEN_W,
            SCREEN_H,
            0.0,
            Act::CloseTimezone,
        ));
        for i in 0..TIMEZONES.len() {
            v.push(Hit::new(
                MARGIN + 8.0,
                LIST_TOP + LIST_ROW * i as f32,
                SCREEN_W - MARGIN * 2.0 - 16.0,
                LIST_ROW,
                RADIUS_SM,
                Act::SetTimezone(i),
            ));
        }
        return crate::action::with_nav(v);
    }
    for i in 0..st.settings.len() {
        // 0 language, 1 wireless (not read), 2 time zone, 3 reboot
        let act = match i {
            0 => Act::ToggleLang,
            1 => Act::OpenWifi,
            3 => Act::Reboot,
            _ => Act::Setting(i),
        };
        v.push(Hit::new(
            MARGIN,
            120.0 + 58.0 * i as f32,
            328.0,
            58.0,
            RADIUS_INNER,
            act,
        ));
    }
    crate::action::with_nav(v)
}

pub fn draw(c: &mut Canvas, st: &State, lang: Lang) {
    widgets::status_bar(c, st, lang);
    widgets::header(c, "SETTINGS · SYSTEM", pick(lang, "设置", "Settings"));

    if st.wifi.show {
        crate::screens::wifi::draw(c, st, lang);
        widgets::nav(c, lang, 4);
        return;
    }
    if st.show_timezone {
        timezone_picker(c, st, lang);
        widgets::nav(c, lang, 4);
        return;
    }

    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;

    // ---- preferences ----------------------------------------------------
    widgets::section_label(c, 110.0, pick(lang, "首选项", "PREFERENCES"), None);
    let row_h = 58.0;
    let card_h = row_h * st.settings.len() as f32;
    widgets::card(c, x, 120.0, w, card_h);

    for (i, s) in st.settings.iter().enumerate() {
        let ry = 120.0 + row_h * i as f32;
        let mid = ry + row_h * 0.5;
        icons::draw(c, s.icon, x + 17.0, mid - 8.0, 16.0, TEXT_DIM);
        c.text(
            s.title.get(lang),
            x + 45.0,
            mid + 4.6,
            12.5,
            Weight::Medium,
            TEXT_MUTED,
            0.0,
        );

        match s.toggle {
            Some(on) => widgets::toggle(c, x + w - 16.0 - 38.0, mid, on),
            None => {
                let value = if i == 2 {
                    timezone_label(st.timezone.as_ref(), lang)
                } else {
                    s.value.get(lang)
                };
                if !value.is_empty() {
                    c.text_right(
                        value,
                        x + w - 34.0,
                        mid + 4.0,
                        9.5,
                        Weight::Mono,
                        TEXT_FAINT,
                        0.4,
                    );
                }
                widgets::chevron(c, x + w - 22.0, mid, 12.0, TEXT_FAINT);
            }
        }
        if i + 1 < st.settings.len() {
            widgets::divider(c, x + 18.0, ry + row_h, w - 36.0);
        }
    }

    // ---- about ----------------------------------------------------------
    let ay = 120.0 + card_h + 24.0;
    widgets::section_label(c, ay, pick(lang, "设备信息", "DEVICE"), Some("READ ONLY"));
    let card_y = ay + 10.0;
    widgets::card(c, x, card_y, w, 160.0);

    let facts: [(&str, &str); 4] = [
        (pick(lang, "型号", "MODEL"), st.device.as_ref()),
        ("FIRMWARE", st.firmware.as_ref()),
        ("SOC", st.soc.as_ref()),
        ("VELA", "0.1.0 · rust · aarch64"),
    ];
    for (i, (k, v)) in facts.iter().enumerate() {
        let ry = card_y + 38.0 * i as f32;
        let mid = ry + 19.0;
        c.text(k, x + 18.0, mid + 3.6, 9.0, Weight::Mono, TEXT_FAINT, 1.0);
        c.text_right(
            v,
            x + w - 18.0,
            mid + 4.0,
            10.0,
            Weight::Mono,
            TEXT_MUTED,
            0.2,
        );
        if i + 1 < facts.len() {
            widgets::divider(c, x + 18.0, ry + 38.0, w - 36.0);
        }
    }

    // ---- footer ---------------------------------------------------------
    let fy = card_y + 160.0 + 26.0;
    let mark = format!(
        "{} · slot {} · vela 0.1.0",
        st.codename,
        if st.slot == 0 { "a" } else { "b" }
    );
    c.text_center(
        &mark,
        c.width() * 0.5,
        fy,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        1.2,
    );

    widgets::nav(c, lang, 4);
}

fn timezone_picker(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let top = 112.0;
    let h = SCREEN_H - 80.0 - top;
    widgets::card(c, x, top, w, h);

    c.text(
        "TIME ZONE",
        x + 16.0,
        top + 24.0,
        9.5,
        Weight::Mono,
        TEXT_MUTED,
        1.2,
    );
    let count = format!("{:02}", TIMEZONES.len());
    c.text_right(
        &count,
        x + w - 16.0,
        top + 24.0,
        8.5,
        Weight::Mono,
        TEXT_FAINT,
        0.8,
    );
    widgets::divider(c, x + 16.0, top + 34.0, w - 32.0);

    for (i, zone) in TIMEZONES.iter().enumerate() {
        let ry = LIST_TOP + LIST_ROW * i as f32;
        let selected = st.timezone.as_ref() == *zone;
        let color = if selected { MINT } else { TEXT_MUTED };
        c.text(
            timezone_label(zone, lang),
            x + 18.0,
            ry + 17.5,
            10.5,
            Weight::Mono,
            color,
            0.2,
        );
        if selected {
            c.text_right(
                pick(lang, "当前", "current"),
                x + w - 18.0,
                ry + 17.0,
                8.5,
                Weight::Mono,
                MINT,
                0.6,
            );
        }
        if i + 1 < TIMEZONES.len() {
            widgets::divider(c, x + 18.0, ry + LIST_ROW, w - 36.0);
        }
    }

    c.text(
        pick(lang, "点按空白处关闭", "tap outside to close"),
        x + 16.0,
        top + h - 12.0,
        8.5,
        Weight::Mono,
        TEXT_FAINT,
        0.5,
    );
}
