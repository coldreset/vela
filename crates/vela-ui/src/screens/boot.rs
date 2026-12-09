//! Boot: every installed system, which one comes up next, and the journal.

use vela_core::tokens::*;
use vela_core::{human_size, pick, DsuState, Icon, Lang, Level, State, SystemKind};

use crate::action::{Act, Hit};
use crate::canvas::Canvas;
use crate::widgets;
use crate::{icons, Weight};

const CARD_H: f32 = 84.0;
const GAP: f32 = 8.0;
const LIST_Y: f32 = 120.0;

pub fn hits(st: &State, _lang: Lang) -> Vec<Hit> {
    let x = MARGIN;
    let w = 328.0;
    let mut v = Vec::new();
    for (i, system) in st.systems.iter().enumerate() {
        let y = LIST_Y + (CARD_H + GAP) * i as f32;
        // every card marks that system as the next boot; the chevron on a DSU or
        // file-backed card opens its details
        v.push(Hit::new(x, y, w, CARD_H, RADIUS, Act::SelectSystem(i)));
        if system.file_backed || system.kind == SystemKind::Dsu {
            v.push(Hit::new(
                x + w - 40.0,
                y + 52.0,
                34.0,
                26.0,
                10.0,
                Act::Go("storage"),
            ));
        }
    }
    let ny = LIST_Y + (CARD_H + GAP) * st.systems.len() as f32 + 18.0;
    v.push(Hit::new(x, ny, w, 92.0, RADIUS, Act::SwitchSystem));
    let by = ny + 92.0 + 16.0;
    v.push(Hit::new(x, by, 158.0, 46.0, 23.0, Act::SwitchSystem));
    v.push(Hit::new(x + 170.0, by, 158.0, 46.0, 23.0, Act::Reboot));
    crate::action::with_nav(v)
}

pub fn draw(c: &mut Canvas, st: &State, lang: Lang) {
    widgets::status_bar(c, st, lang);
    widgets::header(c, "BOOT · SYSTEMS", pick(lang, "启动管理", "Boot systems"));

    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;

    // ---- systems --------------------------------------------------------
    let dsu = match st.dsu {
        DsuState::Unknown => pick(lang, "DSU —", "DSU —"),
        DsuState::Absent => pick(lang, "DSU 无", "DSU none"),
        DsuState::Installed => pick(lang, "DSU 已装", "DSU ready"),
        DsuState::Running => pick(lang, "DSU 运行中", "DSU running"),
        DsuState::Disabled => pick(lang, "DSU 停用", "DSU off"),
    };
    let right = format!("{} · {}", st.systems.len(), dsu);
    widgets::section_label(c, 110.0, pick(lang, "系统", "SYSTEMS"), Some(&right));

    for (i, sys) in st.systems.iter().enumerate() {
        let y = LIST_Y + (CARD_H + GAP) * i as f32;
        let is_next = i == st.boot_target as usize && !sys.active;
        if sys.active {
            c.rounded(x, y, w, CARD_H, RADIUS, SURFACE_HI);
            c.rounded_stroke(x, y, w, CARD_H, RADIUS, 1.0, MINT.fade(0.30));
            c.rounded_vgrad(x, y, w, 52.0, RADIUS, MINT.fade(0.05), MINT.fade(0.0));
        } else {
            widgets::card(c, x, y, w, CARD_H);
        }

        let tint = match sys.level {
            Level::Warn => AMBER,
            Level::Err => RED,
            _ if sys.active => MINT,
            _ => TEXT_DIM,
        };

        // badge tile
        c.rounded(x + 14.0, y + 18.0, 48.0, 48.0, 14.0, tint.fade(0.12));
        c.text_center(
            sys.badge,
            x + 38.0,
            y + 49.0,
            20.0,
            Weight::Semibold,
            tint,
            0.0,
        );

        let text_x = x + 74.0;
        let text_w = w - 76.0 - 18.0;

        let name = c.ellipsize(
            sys.name.get(lang),
            w - 76.0 - 100.0,
            13.5,
            Weight::Medium,
            0.0,
        );
        c.text(&name, text_x, y + 33.0, 13.5, Weight::Medium, TEXT, 0.0);

        let sub = c.ellipsize(sys.sub.get(lang), text_w, 8.5, Weight::Mono, 0.2);
        c.text(&sub, text_x, y + 50.0, 8.5, Weight::Mono, TEXT_DIM, 0.2);

        let note = c.ellipsize(sys.note.get(lang), text_w, 8.5, Weight::Mono, 0.2);
        c.text(
            &note,
            text_x,
            y + 67.0,
            8.5,
            Weight::Mono,
            tint.fade(0.62),
            0.2,
        );

        // status tag, top right; size on the bottom line
        if sys.active {
            widgets::chip(
                c,
                x + w - 16.0 - 56.0,
                y + 14.0,
                pick(lang, "当前", "ACTIVE"),
                MINT,
            );
        } else if is_next {
            widgets::chip(
                c,
                x + w - 16.0 - 52.0,
                y + 14.0,
                pick(lang, "下次", "NEXT"),
                CYAN,
            );
        } else if sys.level == Level::Warn {
            c.text_right(
                pick(lang, "未就绪", "NOT READY"),
                x + w - 16.0,
                y + 29.0,
                8.5,
                Weight::Mono,
                AMBER.fade(0.85),
                0.9,
            );
        } else {
            c.text_right(
                pick(lang, "待机", "IDLE"),
                x + w - 16.0,
                y + 29.0,
                8.5,
                Weight::Mono,
                TEXT_FAINT,
                0.9,
            );
        }

        c.text_right(
            &sys.size,
            x + w - 24.0,
            y + 67.0,
            10.0,
            Weight::Mono,
            TEXT_MUTED,
            0.3,
        );
        // a small caret marks a detail page or an editable size
        if sys.file_backed || sys.kind == SystemKind::Dsu {
            widgets::chevron(c, x + w - 16.0, y + 64.0, 10.0, TEXT_FAINT);
        }
    }

    // ---- next boot ------------------------------------------------------
    let ny = LIST_Y + (CARD_H + GAP) * st.systems.len() as f32 + 18.0;
    let target = st.systems.get(st.boot_target as usize);
    let target_name = target.map(|s| s.name.get(lang)).unwrap_or("—");
    let target_active = target.map(|s| s.active).unwrap_or(false);
    let target_dsu = target.map(|s| s.kind == SystemKind::Dsu).unwrap_or(false);
    widgets::section_label(
        c,
        ny - 10.0,
        pick(lang, "下次启动", "NEXT BOOT"),
        Some("REBOOT"),
    );
    widgets::card(c, x, ny, w, 92.0);
    icons::draw(c, Icon::Boot, x + 18.0, ny + 18.0, 16.0, CYAN);
    c.text(
        if target_active {
            pick(lang, "正在运行", "running now")
        } else {
            pick(lang, "已选定 · 尚未切换", "chosen · not switched yet")
        },
        x + 42.0,
        ny + 23.0,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        1.0,
    );
    let tname = c.ellipsize(target_name, w - 110.0, 15.0, Weight::Medium, 0.0);
    c.text(&tname, x + 18.0, ny + 52.0, 15.0, Weight::Medium, TEXT, 0.0);
    let sub = if st.boot_switch_confirm {
        pick(
            lang,
            "再点一次确认 · 会立即重启",
            "tap again to confirm · reboots now",
        )
    } else if target_active {
        pick(
            lang,
            "当前运行 · 只读状态 · 无倒计时",
            "running · read only · no countdown",
        )
    } else if target_dsu {
        pick(
            lang,
            "切换 = 启用 DSU 并重启",
            "switching enables DSU and reboots",
        )
    } else {
        pick(
            lang,
            "切换 = 停用 DSU 回到原厂并重启",
            "switching disables DSU, returns to stock and reboots",
        )
    };
    c.text(
        sub,
        x + 18.0,
        ny + 72.0,
        9.0,
        Weight::Mono,
        if st.boot_switch_confirm {
            AMBER
        } else {
            TEXT_DIM
        },
        0.2,
    );

    // round arrow button
    let bcy = ny + 46.0;
    c.circle(x + w - 40.0, bcy, 19.0, MINT.fade(0.12));
    c.circle_stroke(x + w - 40.0, bcy, 19.0, 1.0, MINT.fade(0.4));
    icons::draw(c, Icon::Arrow, x + w - 49.0, bcy - 9.0, 18.0, MINT);

    // ---- actions --------------------------------------------------------
    let by = ny + 92.0 + 16.0;
    let half = (w - 12.0) * 0.5;
    let switch_label = if st.boot_switch_confirm {
        pick(lang, "再点一次确认", "Tap again")
    } else {
        pick(lang, "切换系统", "Switch")
    };
    widgets::button_ghost(c, x, by, half, 46.0, switch_label, Icon::Layers);
    widgets::button_ghost(
        c,
        x + half + 12.0,
        by,
        half,
        46.0,
        pick(lang, "重启", "Reboot"),
        Icon::Power,
    );

    // ---- journal --------------------------------------------------------
    let ly = by + 46.0 + 16.0;
    let lh = c.height() - NAV_GAP - NAV_H - 16.0 - ly;
    widgets::well(c, x, ly, w, lh);
    c.text(
        "boot.log",
        x + 14.0,
        ly + 22.0,
        10.0,
        Weight::Mono,
        TEXT_DIM,
        0.3,
    );
    let journal = pick(lang, "日志", "JOURNAL");
    c.text_right(
        journal,
        x + w - 14.0,
        ly + 22.0,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        0.9,
    );
    widgets::divider(c, x + 14.0, ly + 32.0, w - 28.0);

    let dsu_level = match st.dsu {
        DsuState::Running => Level::Ok,
        DsuState::Disabled => Level::Warn,
        _ => Level::Info,
    };
    let lines: [(Level, String); 4] = [
        (Level::Cmd, "gsi_tool status".to_string()),
        (dsu_level, format!("{dsu} · gsi_tool")),
        (
            Level::Info,
            format!(
                "slot {} · avb {} · fbe {}",
                if st.slot == 1 { "b" } else { "a" },
                if st.avb { "on" } else { "off" },
                if st.fbe { "on" } else { "off" }
            ),
        ),
        (
            Level::Info,
            format!(
                "super 空闲 {} · /data 空闲 {}",
                human_size(st.super_free),
                human_size(st.data_free)
            ),
        ),
    ];
    for (i, (level, text)) in lines.iter().enumerate() {
        widgets::log_line(c, x + 14.0, ly + 52.0 + i as f32 * 21.0, *level, text);
    }

    widgets::nav(c, lang, 2);
}
