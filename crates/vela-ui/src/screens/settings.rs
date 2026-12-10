//! Settings: preferences, device facts, and the version footer.

use vela_core::tokens::*;
use vela_core::{pick, timezone_label, Lang, State, TIMEZONES};

use crate::action::{Act, Hit};
use crate::canvas::Canvas;
use crate::widgets;
use crate::{icons, Weight};

const LIST_TOP: f32 = 156.0;
const LIST_ROW: f32 = 27.0;

/// The power panel: four full-width targets, spaced so a thumb cannot pick two.
const POWER_ROW: f32 = 56.0;
const POWER_ROWS: usize = 4;

fn power_sheet_h() -> f32 {
    104.0 + POWER_ROW * POWER_ROWS as f32
}

fn power_top() -> f32 {
    (SCREEN_H - power_sheet_h()) * 0.5
}

fn power_row_y(i: usize) -> f32 {
    power_top() + 84.0 + POWER_ROW * i as f32
}

/// What the target at an index does, and what it is called.
fn power_label(i: usize, lang: Lang) -> (&'static str, &'static str) {
    match i {
        0 => (pick(lang, "重启到系统", "reboot to system"), "Android"),
        1 => (
            pick(lang, "重启到 bootloader", "reboot to bootloader"),
            "fastboot",
        ),
        2 => (pick(lang, "重启到 recovery", "reboot to recovery"), "Vela"),
        _ => (pick(lang, "关机", "power off"), ""),
    }
}

pub fn hits(st: &State, _lang: Lang) -> Vec<Hit> {
    let mut v = Vec::new();
    if st.wifi.show {
        return crate::screens::wifi::hits(st);
    }
    if st.show_power {
        v.push(Hit::new(0.0, 0.0, SCREEN_W, SCREEN_H, 0.0, Act::ClosePower));
        for i in 0..POWER_ROWS {
            v.push(Hit::new(
                MARGIN + 8.0,
                power_row_y(i),
                SCREEN_W - MARGIN * 2.0 - 16.0,
                POWER_ROW,
                RADIUS_SM,
                Act::Power(i as u8),
            ));
        }
        return crate::action::with_nav(v);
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
            3 => Act::OpenPower,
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

    if st.show_power {
        power(c, st, lang);
    }
}

/// The power panel. It dims the page instead of replacing it, so the operator
/// keeps seeing where they were when they decide to reboot or shut down.
fn power(c: &mut Canvas, st: &State, lang: Lang) {
    c.rect(0.0, 0.0, SCREEN_W, SCREEN_H, Rgba::rgba(0, 0, 0, 190));
    let x = MARGIN;
    let w = SCREEN_W - MARGIN * 2.0;
    let top = power_top();
    widgets::card(c, x, top, w, power_sheet_h());

    c.text(
        pick(lang, "电源", "POWER"),
        x + 16.0,
        top + 34.0,
        9.5,
        Weight::Mono,
        TEXT_MUTED,
        1.2,
    );
    c.text_right(
        pick(lang, "点按空白处取消", "tap outside to cancel"),
        x + w - 16.0,
        top + 34.0,
        8.5,
        Weight::Mono,
        TEXT_FAINT,
        0.0,
    );
    widgets::divider(c, x + 16.0, top + 54.0, w - 32.0);

    for i in 0..POWER_ROWS {
        let y = power_row_y(i);
        let last = i + 1 == POWER_ROWS;
        let tint = if last { RED } else { TEXT };
        if i > 0 {
            widgets::divider(c, x + 16.0, y - 4.0, w - 32.0);
        }
        let (label, sub) = power_label(i, lang);
        c.text(label, x + 16.0, y + 22.0, 13.0, Weight::Medium, tint, 0.0);
        if !sub.is_empty() {
            c.text_right(
                sub,
                x + w - 16.0,
                y + 22.0,
                8.5,
                Weight::Mono,
                TEXT_FAINT,
                0.6,
            );
        }
    }

    let _ = st;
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
