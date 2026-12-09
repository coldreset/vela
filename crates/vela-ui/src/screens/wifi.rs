//! The Wi-Fi page that sits on top of Settings: what the radio can see, and
//! the password step for a network that asks for one.
//!
//! Nothing here talks to a radio. The phone feeds `st.wifi`; this file only
//! draws it and says which rectangle means what.

use vela_core::tokens::*;
use vela_core::{pick, Icon, Lang, State, AMBER, CYAN, MARGIN, MINT, RED};

use crate::action::{Act, Hit};
use crate::canvas::Canvas;
use crate::keyboard;
use crate::widgets;
use crate::{icons, Weight};

const TOP: f32 = 112.0;
const CARD_H: f32 = SCREEN_H - 80.0 - TOP;
const ROW_H: f32 = 46.0;
const MAX_ROWS: usize = 6;
const STATUS_Y: f32 = TOP + 44.0;
const SCAN_Y: f32 = TOP + 108.0;
const LIST_Y: f32 = TOP + 158.0;

fn keys_y() -> f32 {
    TOP + CARD_H - 12.0 - keyboard::height()
}

fn password_y() -> f32 {
    TOP + 132.0
}

fn buttons_y() -> f32 {
    keys_y() - 12.0 - 36.0
}

pub fn hits(st: &State) -> Vec<Hit> {
    let x = MARGIN;
    let w = SCREEN_W - MARGIN * 2.0;
    let mut v = vec![Hit::new(
        x + w - 76.0,
        TOP + 8.0,
        60.0,
        24.0,
        RADIUS_SM,
        Act::CloseWifi,
    )];

    if st.wifi.typing {
        let by = buttons_y();
        let half = (w - 24.0 - 8.0) * 0.5;
        v.push(Hit::new(x + 12.0, by, half, 36.0, 18.0, Act::WifiConnect));
        v.push(Hit::new(
            x + 12.0 + half + 8.0,
            by,
            half,
            36.0,
            18.0,
            Act::WifiBack,
        ));
        for (i, (_, kx, ky, kw, kh)) in keyboard::hit_rects(
            x + 12.0,
            keys_y(),
            w - 24.0,
            SCREEN_H - 14.0 - 60.0,
            0.0,
            SCREEN_W,
        )
        .into_iter()
        .enumerate()
        {
            v.push(Hit::new(kx, ky, kw, kh, RADIUS_SM, Act::WifiKey(i)));
        }
        return crate::action::with_nav(v);
    }

    v.push(Hit::new(x, SCAN_Y, w, 40.0, 20.0, Act::ScanWifi));
    for i in 0..st.wifi.networks.len().min(MAX_ROWS) {
        v.push(Hit::new(
            x,
            LIST_Y + ROW_H * i as f32,
            w,
            ROW_H,
            RADIUS_SM,
            Act::SelectWifi(i),
        ));
    }
    // forget the selected network: only real once something is selected
    let forget_y = LIST_Y + ROW_H * MAX_ROWS as f32 + 10.0;
    v.push(Hit::new(x, forget_y, w, 36.0, 18.0, Act::WifiForget));
    crate::action::with_nav(v)
}

pub fn draw(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    widgets::card(c, x, TOP, w, CARD_H);

    c.text(
        pick(lang, "无线网络", "WIRELESS"),
        x + 16.0,
        TOP + 24.0,
        9.5,
        Weight::Mono,
        TEXT_MUTED,
        1.2,
    );
    widgets::mini_button(
        c,
        x + w - 76.0,
        TOP + 8.0,
        60.0,
        24.0,
        pick(lang, "关闭", "close"),
        TEXT_MUTED,
    );
    widgets::divider(c, x + 16.0, TOP + 34.0, w - 32.0);

    status(c, st, lang, x, w);

    if st.wifi.typing {
        password_step(c, st, lang, x, w);
    } else {
        list_step(c, st, lang, x, w);
    }
}

fn status(c: &mut Canvas, st: &State, lang: Lang, x: f32, w: f32) {
    let wifi = &st.wifi;
    if !wifi.available {
        icons::draw(c, Icon::Wifi, x + 16.0, STATUS_Y - 2.0, 16.0, AMBER);
        c.text(
            pick(
                lang,
                "这台 recovery 用不了 Wi-Fi",
                "Wi-Fi is unusable in this recovery",
            ),
            x + 42.0,
            STATUS_Y + 10.0,
            12.0,
            Weight::Medium,
            TEXT,
            0.0,
        );
        let reason = if wifi.reason.is_empty() {
            pick(lang, "还没有读到无线网卡", "no radio has been read yet")
        } else {
            wifi.reason.as_ref()
        };
        let reason = c.ellipsize(reason, w - 60.0, 9.0, Weight::Mono, 0.2);
        c.text(
            &reason,
            x + 42.0,
            STATUS_Y + 28.0,
            9.0,
            Weight::Mono,
            AMBER,
            0.2,
        );
        return;
    }

    let dot = if wifi.connected { MINT } else { TEXT_FAINT };
    icons::draw(c, Icon::Wifi, x + 16.0, STATUS_Y - 2.0, 16.0, dot);
    let line = if wifi.connected {
        format!("{} · {}", wifi.ssid.get(lang), wifi.ip)
    } else if wifi.enabled {
        pick(lang, "已开启 · 未连接", "on · not connected").to_string()
    } else {
        pick(lang, "未开启", "off").to_string()
    };
    let line = c.ellipsize(&line, w - 60.0, 12.0, Weight::Medium, 0.0);
    c.text(
        &line,
        x + 42.0,
        STATUS_Y + 10.0,
        12.0,
        Weight::Medium,
        TEXT,
        0.0,
    );

    let note = if wifi.typing {
        pick(lang, "输入密码后点连接", "type the password, then connect")
    } else if wifi.connecting {
        pick(
            lang,
            "正在连接 · 等地址",
            "connecting · waiting for an address",
        )
    } else if wifi.scanning {
        pick(lang, "正在扫描", "scanning")
    } else if !wifi.error.is_empty() {
        wifi.error.as_ref()
    } else if !wifi.reason.is_empty() {
        wifi.reason.as_ref()
    } else if wifi.connected {
        pick(lang, "已连接", "connected")
    } else {
        pick(lang, "点下面的扫描", "scan below")
    };
    let color = if !wifi.error.is_empty() {
        RED
    } else if wifi.connecting || wifi.scanning {
        CYAN
    } else if !wifi.reason.is_empty() {
        AMBER
    } else {
        TEXT_DIM
    };
    let note = c.ellipsize(note, w - 60.0, 9.0, Weight::Mono, 0.2);
    c.text(
        &note,
        x + 42.0,
        STATUS_Y + 28.0,
        9.0,
        Weight::Mono,
        color,
        0.2,
    );
}

fn list_step(c: &mut Canvas, st: &State, lang: Lang, x: f32, w: f32) {
    widgets::button_ghost(
        c,
        x,
        SCAN_Y,
        w,
        40.0,
        if st.wifi.scanning {
            pick(lang, "扫描中…", "scanning…")
        } else {
            pick(lang, "扫描网络", "Scan")
        },
        Icon::Wifi,
    );

    if st.wifi.networks.is_empty() {
        c.text(
            pick(
                lang,
                "还没有扫到网络 · 先点扫描",
                "nothing scanned yet · scan first",
            ),
            x + 16.0,
            LIST_Y + 22.0,
            9.5,
            Weight::Mono,
            TEXT_FAINT,
            0.3,
        );
    }

    for (i, net) in st.wifi.networks.iter().take(MAX_ROWS).enumerate() {
        let ry = LIST_Y + ROW_H * i as f32;
        let selected = i == st.wifi.selected;
        if selected {
            c.rounded(
                x + 6.0,
                ry + 3.0,
                w - 12.0,
                ROW_H - 6.0,
                RADIUS_SM,
                SURFACE_HI,
            );
        }
        let tint = if selected { MINT } else { TEXT_DIM };
        let name = c.ellipsize(&net.ssid, w - 130.0, 11.5, Weight::Mono, 0.1);
        c.text(&name, x + 18.0, ry + 28.0, 11.5, Weight::Mono, TEXT, 0.1);
        if net.secured {
            c.text_right(
                pick(lang, "加密", "locked"),
                x + w - 74.0,
                ry + 28.0,
                8.5,
                Weight::Mono,
                AMBER,
                0.6,
            );
        } else {
            c.text_right(
                pick(lang, "开放", "open"),
                x + w - 74.0,
                ry + 28.0,
                8.5,
                Weight::Mono,
                TEXT_FAINT,
                0.6,
            );
        }
        // signal bars, same scale as everywhere else
        let bars_x = x + w - 60.0;
        for b in 0..4u8 {
            let on = net.bars > b;
            let h = 4.0 + b as f32 * 3.0;
            c.rounded(
                bars_x + b as f32 * 6.0,
                ry + 30.0 - h,
                4.0,
                h,
                1.5,
                if on { tint } else { TEXT_FAINT.fade(0.5) },
            );
        }
        if i + 1 < st.wifi.networks.len().min(MAX_ROWS) {
            widgets::divider(c, x + 18.0, ry + ROW_H, w - 36.0);
        }
    }

    let forget_y = LIST_Y + ROW_H * MAX_ROWS as f32 + 10.0;
    widgets::mini_button(
        c,
        x,
        forget_y,
        w,
        36.0,
        pick(lang, "忘记所选网络", "Forget the selected network"),
        TEXT_MUTED,
    );
}

fn password_step(c: &mut Canvas, st: &State, lang: Lang, x: f32, w: f32) {
    let ssid = st
        .wifi
        .networks
        .get(st.wifi.selected)
        .map(|n| n.ssid.as_str())
        .unwrap_or("—");
    c.text(
        pick(lang, "加入", "Join"),
        x + 16.0,
        TOP + 104.0,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        0.8,
    );
    let name = c.ellipsize(ssid, w - 80.0, 13.0, Weight::Medium, 0.0);
    c.text(
        &name,
        x + 16.0,
        TOP + 122.0,
        13.0,
        Weight::Medium,
        TEXT,
        0.0,
    );

    let py = password_y();
    widgets::well(c, x + 12.0, py, w - 24.0, 40.0);
    c.rounded_stroke(
        x + 12.0,
        py,
        w - 24.0,
        40.0,
        RADIUS_SM,
        1.0,
        MINT.fade(0.45),
    );
    c.text(
        pick(lang, "密码", "Password"),
        x + 24.0,
        py + 15.0,
        8.5,
        Weight::Mono,
        TEXT_FAINT,
        0.6,
    );
    // a password is never shown as it is typed
    let dots = "•".repeat(st.wifi.psk.chars().count());
    c.text(&dots, x + 24.0, py + 32.0, 12.0, Weight::Mono, TEXT, 0.2);

    let by = buttons_y();
    let half = (w - 24.0 - 8.0) * 0.5;
    widgets::button_solid(
        c,
        x + 12.0,
        by,
        half,
        36.0,
        pick(lang, "连接", "Connect"),
        Icon::Wifi,
        MINT,
    );
    widgets::mini_button(
        c,
        x + 12.0 + half + 8.0,
        by,
        half,
        36.0,
        pick(lang, "返回", "Back"),
        TEXT_MUTED,
    );

    keyboard::draw(c, x + 12.0, keys_y(), w - 24.0, st.term_caps, lang);
}
