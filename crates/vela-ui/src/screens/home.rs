//! Home: system status at a glance.

use vela_core::tokens::*;
use vela_core::{pick, Icon, Lang, State, Txt};

use crate::action::{Act, Hit};
use crate::canvas::Canvas;
use crate::widgets::{self, accent};
use crate::{icons, Weight};

struct Quick {
    icon: Icon,
    zh: &'static str,
    en: &'static str,
    sub: Txt,
    tint: usize,
}

const ENTRY_Y: f32 = 694.0;
const ENTRY_H: f32 = 24.0;

const QUICK: [Quick; 4] = [
    Quick {
        icon: Icon::Install,
        zh: "安装系统",
        en: "Install",
        sub: Txt::new("ZIP · GSI · ROM · 多系统", "zip · gsi · rom · rootfs"),
        tint: 1,
    },
    Quick {
        icon: Icon::Layers,
        zh: "多系统启动",
        en: "Boot systems",
        sub: Txt::new("一键切换 · journal", "one tap switch · journal"),
        tint: 0,
    },
    Quick {
        icon: Icon::Backup,
        zh: "备份与恢复",
        en: "Backup",
        sub: Txt::new("镜像 · 校验", "image · checksum"),
        tint: 2,
    },
    Quick {
        icon: Icon::Terminal,
        zh: "终端",
        en: "Terminal",
        sub: Txt::new("只读 shell", "read-only shell"),
        tint: 0,
    },
];

pub fn draw(c: &mut Canvas, st: &State, lang: Lang) {
    let w = c.width();
    widgets::status_bar(c, st, lang);
    widgets::header(
        c,
        "DEVICE · STATUS",
        pick(lang, "系统状态", "System status"),
    );

    hero(c, st, lang);
    quick_actions(c, st, lang);
    console(c, st, lang);

    // the two pages that only the cards used to lead to say so in words
    let half = (w - MARGIN * 2.0 - GAP) * 0.5;
    widgets::mini_button(
        c,
        MARGIN,
        ENTRY_Y,
        half,
        ENTRY_H,
        pick(lang, "诊断台 ›", "Triage ›"),
        CYAN,
    );
    widgets::mini_button(
        c,
        MARGIN + half + GAP,
        ENTRY_Y,
        half,
        ENTRY_H,
        pick(lang, "变更记录 ›", "Change log ›"),
        MINT,
    );
    widgets::nav(c, lang, 0);
}

pub fn hits(_st: &State, _lang: Lang) -> Vec<Hit> {
    let mut v = vec![
        Hit::new(MARGIN, 100.0, 328.0, 172.0, RADIUS, Act::Go("triage")),
        Hit::new(MARGIN, 306.0, 158.0, 96.0, RADIUS, Act::Go("install")),
        Hit::new(MARGIN + 170.0, 306.0, 158.0, 96.0, RADIUS, Act::Go("boot")),
        Hit::new(MARGIN, 414.0, 158.0, 96.0, RADIUS, Act::Tool(0)),
        Hit::new(MARGIN + 170.0, 414.0, 158.0, 96.0, RADIUS, Act::Tool(2)),
        Hit::new(
            MARGIN,
            544.0,
            328.0,
            146.0,
            RADIUS_INNER,
            Act::Go("timeline"),
        ),
        Hit::new(
            MARGIN,
            ENTRY_Y,
            158.0,
            ENTRY_H,
            ENTRY_H * 0.5,
            Act::Go("triage"),
        ),
        Hit::new(
            MARGIN + 170.0,
            ENTRY_Y,
            158.0,
            ENTRY_H,
            ENTRY_H * 0.5,
            Act::Go("timeline"),
        ),
    ];
    v = crate::action::with_nav(v);
    v
}

fn hero(c: &mut Canvas, st: &State, lang: Lang) {
    let (x, y, w, h) = (MARGIN, 100.0, 328.0, 172.0);
    c.rounded_vgrad(x, y, w, h, RADIUS, SURFACE_HI, SURFACE.mix(BG, 0.35));
    c.rounded_stroke(x, y, w, h, RADIUS, 1.0, BORDER_HI);
    // faint tint at the top edge of the hero card
    c.rounded_vgrad(x, y, w, 76.0, RADIUS, MINT.fade(0.06), MINT.fade(0.0));

    let pad = 16.0;
    let left = x + pad;
    let right = x + w - pad;

    // slot chip + running state
    widgets::chip(
        c,
        left,
        y + 16.0,
        &format!("SLOT {}", if st.slot == 1 { "B" } else { "A" }),
        MINT,
    );
    let running = pick(lang, "运行中", "RUNNING");
    let rw = c.text_width(running, 9.5, Weight::Mono, 1.2);
    c.text_right(running, right, y + 31.0, 9.5, Weight::Mono, MINT, 1.2);
    c.circle(right - rw - 9.0, y + 27.0, 3.0, MINT);

    // temperature sparkline, top right
    widgets::sparkline(
        c,
        right - 96.0,
        y + 42.0,
        96.0,
        30.0,
        &st.temp_hist,
        AMBER.fade(0.55),
    );

    c.text(
        &st.device,
        left - 0.5,
        y + 70.0,
        22.0,
        Weight::Semibold,
        TEXT,
        0.1,
    );
    c.text(
        &format!("{} · {} · {}", st.codename, st.soc, st.firmware),
        left,
        y + 90.0,
        10.5,
        Weight::Mono,
        TEXT_DIM,
        0.2,
    );

    widgets::divider(c, left, y + 102.0, w - pad * 2.0);

    widgets::metric(
        c,
        left,
        y + 122.0,
        pick(lang, "电量", "BATTERY"),
        &format!("{}%", st.battery),
        MINT,
    );
    widgets::metric(
        c,
        left + 96.0,
        y + 122.0,
        pick(lang, "温度", "TEMP"),
        &format!("{:.1}°C", st.temp_c),
        AMBER,
    );
    widgets::metric(
        c,
        left + 196.0,
        y + 122.0,
        pick(lang, "存储", "STORAGE"),
        &format!("{} GiB", vela_core::gib(st.storage_used)),
        TEXT,
    );

    // storage usage hairline
    widgets::progress(c, left, y + 152.0, 140.0, 4.0, st.storage_frac(), CYAN);
    c.text(
        &format!("{:.0}%", st.storage_frac() * 100.0),
        left + 148.0,
        y + 156.0,
        9.0,
        Weight::Mono,
        TEXT_DIM,
        0.4,
    );
    c.text_right(
        &format!("{} GiB", vela_core::gib(st.storage_total)),
        right,
        y + 156.0,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        0.4,
    );
}

fn quick_actions(c: &mut Canvas, st: &State, lang: Lang) {
    let w = c.width();
    let card_w = (w - MARGIN * 2.0 - GAP) * 0.5;
    let card_h = 96.0;
    widgets::section_label(
        c,
        296.0,
        pick(lang, "快捷操作", "QUICK ACTIONS"),
        Some("04"),
    );

    // counts come from the state, so the cards stay truthful as sources and
    // systems are added
    let notes = [
        format!("{} {}", st.packages().len(), pick(lang, "个包", "pkgs")),
        format!("{} {}", st.systems.len(), pick(lang, "个系统", "systems")),
        if st.data_mounted {
            pick(lang, "可用", "ready").to_string()
        } else {
            pick(lang, "需 /data", "needs /data").to_string()
        },
        if st.term_shell.is_empty() {
            pick(lang, "无 shell", "no shell").to_string()
        } else {
            st.term_shell
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_string()
        },
    ];

    for (i, q) in QUICK.iter().enumerate() {
        let col = i % 2;
        let row = i / 2;
        let x = MARGIN + col as f32 * (card_w + GAP);
        let y = 306.0 + row as f32 * (card_h + GAP);
        let tint = accent(q.tint);
        widgets::rounded_card(c, x, y, card_w, card_h, RADIUS, SURFACE);
        widgets::icon_tile(c, x + 14.0, y + 14.0, 32.0, 10.0, tint, q.icon, 19.0);
        let note = &notes[i];
        if !note.is_empty() {
            c.text_right(
                note,
                x + card_w - 14.0,
                y + 32.0,
                9.0,
                Weight::Mono,
                TEXT_FAINT,
                0.6,
            );
        }
        c.text(
            pick(lang, q.zh, q.en),
            x + 14.0,
            y + 74.0,
            14.0,
            Weight::Medium,
            TEXT,
            0.1,
        );
        c.text(
            q.sub.get(lang),
            x + 14.0,
            y + 91.0,
            9.5,
            Weight::Mono,
            TEXT_DIM,
            0.1,
        );
    }
}

fn console(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let y = 544.0;
    let h = 146.0;
    widgets::section_label(c, y - 10.0, pick(lang, "控制台", "CONSOLE"), Some("LIVE"));

    widgets::well(c, x, y, w, h);
    icons::draw(c, Icon::Terminal, x + 14.0, y + 12.0, 15.0, MINT);
    c.text("vela:~#", x + 36.0, y + 24.0, 10.5, Weight::Mono, MINT, 0.4);
    // what the phone actually reports, not a decoration
    let sock = if st.adb_running {
        pick(lang, "ADB 运行中", "ADB UP")
    } else {
        pick(lang, "ADB 未运行", "ADB DOWN")
    };
    let sock_color = if st.adb_running { MINT } else { TEXT_DIM };
    let sw = c.text_width(sock, 9.0, Weight::Mono, 0.9);
    c.text_right(
        sock,
        x + w - 14.0,
        y + 23.0,
        9.0,
        Weight::Mono,
        sock_color,
        0.9,
    );
    c.circle(x + w - 14.0 - sw - 8.0, y + 19.5, 2.6, sock_color);
    widgets::divider(c, x + 14.0, y + 34.0, w - 28.0);

    let lines: [(vela_core::Level, String); 3] = [
        (vela_core::Level::Cmd, "vela status --json".to_string()),
        (
            vela_core::Level::Ok,
            format!(
                "slot {} · avb {} · {}% · {:.1}°C",
                if st.slot == 1 { "b" } else { "a" },
                if st.avb { "verified" } else { "off" },
                st.battery,
                st.temp_c
            ),
        ),
        (
            if st.data_mounted {
                vela_core::Level::Ok
            } else {
                vela_core::Level::Warn
            },
            format!(
                "data {} · uptime {}",
                if st.data_mounted { "rw" } else { "locked" },
                st.uptime
            ),
        ),
    ];
    for (i, (level, line)) in lines.iter().enumerate() {
        widgets::log_line(c, x + 14.0, y + 54.0 + i as f32 * 21.0, *level, line);
    }

    // prompt caret + memory readout
    let base = y + 128.0;
    c.text("›", x + 14.0, base, 10.5, Weight::Mono, MINT, 0.0);
    c.rounded(x + 26.0, base - 9.0, 6.0, 12.0, 1.5, MINT);
    c.text_right(
        &format!(
            "{} / {} GiB",
            st.ram_used / (1 << 30),
            st.ram_total / (1 << 30)
        ),
        x + w - 14.0,
        base,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        0.5,
    );
}
