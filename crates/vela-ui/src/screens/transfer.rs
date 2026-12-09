//! Transfer page: what is coming in over the network, and in which state.
//!
//! The page never touches a socket. It shows a queue of [`Fetch`] records, and
//! the rule it exists to make visible is the same one the rest of Vela follows:
//! a file only becomes "safe to write" after the hash matches — a download
//! lands in `/data`, never on a raw partition.

use vela_core::tokens::*;
use vela_core::{
    human_size, mmss, pick, Fetch, FetchState, Icon, Lang, State, AMBER, CYAN, MARGIN, MINT, RED,
    SURFACE_HI, TEXT, TEXT_DIM, TEXT_FAINT, TEXT_MUTED,
};

use crate::action::{with_nav, Act, Hit};
use crate::icons;
use crate::keyboard;
use crate::screens::Page;
use crate::widgets;
use crate::Canvas;
use crate::Weight;

const WIFI_Y: f32 = 112.0;
const WIFI_H: f32 = 66.0;
const QUEUE_Y: f32 = 202.0;
const ACTIVE_H: f32 = 196.0;
const ROW_H: f32 = 64.0;
const GAP: f32 = 8.0;
const ADD_H: f32 = 46.0;

const URL_TOP: f32 = 112.0;
const URL_CARD_H: f32 = SCREEN_H - 80.0 - URL_TOP;
const URL_FIELD_H: f32 = 40.0;

pub const PAGE: Page = Page {
    id: "transfer",
    zh: "传输",
    en: "Transfer",
    draw,
    hits,
};

fn state_color(state: FetchState) -> vela_core::Rgba {
    match state {
        FetchState::Running => CYAN,
        FetchState::Verifying => AMBER,
        FetchState::Done => MINT,
        FetchState::Paused => AMBER,
        FetchState::Failed => RED,
        FetchState::Planning => TEXT_DIM,
    }
}

/// Where the queue starts, and how tall card `i` is.
fn cards_top() -> f32 {
    QUEUE_Y + 14.0
}

/// The card the controls act on is the tall one; a busy card is always tall.
fn card_height(st: &State, i: usize) -> f32 {
    match st.fetches.get(i) {
        Some(f) if f.state.busy() || i == st.fetch_selected => ACTIVE_H,
        _ => ROW_H,
    }
}

/// Where card `i` starts.
fn card_top(st: &State, i: usize) -> f32 {
    let mut y = cards_top();
    for k in 0..i {
        y += card_height(st, k) + GAP;
    }
    y
}

/// Below the last card: the "add a download" button.
fn add_top(st: &State) -> f32 {
    let mut y = cards_top();
    if st.fetches.is_empty() {
        y += 96.0 + GAP;
    } else {
        for i in 0..st.fetches.len() {
            y += card_height(st, i) + GAP;
        }
    }
    y
}

fn url_keys_y() -> f32 {
    URL_TOP + URL_CARD_H - 12.0 - keyboard::height()
}

fn url_field_y(which: u8) -> f32 {
    URL_TOP + 52.0 + which as f32 * (URL_FIELD_H + 12.0)
}

fn url_buttons_y() -> f32 {
    url_field_y(1) + URL_FIELD_H + 14.0
}

pub fn draw(c: &mut Canvas, st: &State, lang: Lang) {
    widgets::status_bar(c, st, lang);
    widgets::header(c, "NETWORK · TRANSFER", pick(lang, "传输", "Transfer"));

    if st.show_url {
        url_overlay(c, st, lang);
        widgets::nav(c, lang, usize::MAX);
        return;
    }

    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;

    // ---- Wi-Fi -----------------------------------------------------------
    widgets::card(c, x, WIFI_Y, w, WIFI_H);
    let wifi = &st.wifi;
    let known = wifi.known;
    let dot = if known && wifi.connected {
        MINT
    } else {
        TEXT_FAINT
    };
    icons::draw(c, Icon::Wifi, x + 16.0, WIFI_Y + 20.0, 18.0, dot);
    let ssid = if known {
        wifi.ssid.get(lang)
    } else {
        pick(lang, "Wi-Fi 未读取", "Wi-Fi not read")
    };
    c.text(
        ssid,
        x + 44.0,
        WIFI_Y + 31.0,
        14.5,
        Weight::Medium,
        TEXT,
        0.2,
    );
    let ip = if known { wifi.ip.as_ref() } else { "—" };
    c.text(
        ip,
        x + 44.0,
        WIFI_Y + 49.0,
        9.5,
        Weight::Mono,
        TEXT_FAINT,
        0.3,
    );

    if known {
        let bars_x = x + w - 18.0 - 20.0;
        for i in 0..4u8 {
            let on = wifi.signal > i;
            let h = 3.5 + i as f32 * 3.0;
            c.rounded(
                bars_x + i as f32 * 5.0,
                WIFI_Y + 46.0 - h,
                3.0,
                h,
                1.5,
                if on { dot } else { TEXT_FAINT.fade(0.5) },
            );
        }
    }
    let label = if !known {
        pick(lang, "未检测", "not probed")
    } else if !wifi.enabled {
        pick(lang, "未开启", "off")
    } else if wifi.connected {
        pick(lang, "已连接", "connected")
    } else {
        pick(lang, "未连接", "offline")
    };
    c.text_right(
        label,
        x + w - 46.0,
        WIFI_Y + 31.0,
        10.0,
        Weight::Mono,
        dot,
        0.4,
    );

    // ---- queue -----------------------------------------------------------
    widgets::section_label(
        c,
        QUEUE_Y,
        pick(lang, "传输队列", "Queue"),
        Some(&format!("{}", st.fetches.len())),
    );

    if st.fetches.is_empty() {
        let y = cards_top();
        widgets::card(c, x, y, w, 96.0);
        icons::draw(c, Icon::Download, x + 18.0, y + 22.0, 18.0, TEXT_FAINT);
        c.text(
            pick(lang, "没有下载任务", "no downloads"),
            x + 46.0,
            y + 34.0,
            13.0,
            Weight::Medium,
            TEXT,
            0.0,
        );
        c.text(
            pick(
                lang,
                "点下面的按钮加一个链接；文件只落到 /data",
                "add a link below; files only ever land in /data",
            ),
            x + 18.0,
            y + 62.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            0.3,
        );
    } else {
        for (i, fetch) in st.fetches.iter().enumerate() {
            let h = card_height(st, i);
            fetch_card(
                c,
                lang,
                fetch,
                x,
                card_top(st, i),
                w,
                h,
                i == st.fetch_selected,
            );
        }
    }

    widgets::button_ghost(
        c,
        x,
        add_top(st),
        w,
        ADD_H,
        pick(lang, "添加下载", "Add a download"),
        Icon::Download,
    );
    let mut y = add_top(st) + ADD_H + GAP;

    // ---- ADB: the other way in -------------------------------------------
    fetch_card_local(c, lang, st, x, y, w);
    y += ROW_H + GAP;

    // ---- the rules this page is about ------------------------------------
    widgets::well(c, x, y, w, 108.0);
    c.text(
        pick(lang, "规则", "Rules"),
        x + 16.0,
        y + 22.0,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        0.8,
    );
    let rules = [
        pick(
            lang,
            "只写 /data，从不下到裸分区",
            "writes to /data, never a raw partition",
        ),
        pick(
            lang,
            "sha256 对上才算“可以刷”",
            "sha256 decides what is writable",
        ),
        pick(
            lang,
            "中断保留 .part，下次从这里续",
            "a pause keeps the .part",
        ),
        pick(
            lang,
            "界面不自己联网：先下载，再审阅计划",
            "the UI never fetches on its own",
        ),
    ];
    for (i, line) in rules.iter().enumerate() {
        let line = c.ellipsize(line, w - 32.0, 9.5, Weight::Mono, 0.3);
        c.text(
            &line,
            x + 16.0,
            y + 42.0 + i as f32 * 17.0,
            9.5,
            Weight::Mono,
            TEXT_MUTED,
            0.3,
        );
    }

    widgets::nav(c, lang, usize::MAX);
}

/// The add-download overlay: two fields and the shared keyboard.
fn url_overlay(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    widgets::card(c, x, URL_TOP, w, URL_CARD_H);

    c.text(
        pick(lang, "添加下载", "ADD DOWNLOAD"),
        x + 16.0,
        URL_TOP + 24.0,
        9.5,
        Weight::Mono,
        TEXT_MUTED,
        1.2,
    );
    widgets::mini_button(
        c,
        x + w - 76.0,
        URL_TOP + 8.0,
        60.0,
        24.0,
        pick(lang, "关闭", "close"),
        TEXT_MUTED,
    );
    widgets::divider(c, x + 16.0, URL_TOP + 34.0, w - 32.0);

    let fields: [(&str, &str, u8); 2] = [
        (pick(lang, "链接", "URL"), st.url_input.as_str(), 0),
        (
            pick(lang, "SHA-256（可留空）", "SHA-256 (optional)"),
            st.url_sha.as_str(),
            1,
        ),
    ];
    for (label, value, which) in fields.iter() {
        let fy = url_field_y(*which);
        let on = st.url_field == *which;
        widgets::well(c, x + 12.0, fy, w - 24.0, URL_FIELD_H);
        if on {
            c.rounded_stroke(
                x + 12.0,
                fy,
                w - 24.0,
                URL_FIELD_H,
                RADIUS_SM,
                1.0,
                MINT.fade(0.45),
            );
        }
        c.text(
            label,
            x + 24.0,
            fy + 15.0,
            8.5,
            Weight::Mono,
            TEXT_FAINT,
            0.6,
        );
        let shown = c.ellipsize(value, w - 48.0, 11.0, Weight::Mono, 0.0);
        c.text(&shown, x + 24.0, fy + 31.0, 11.0, Weight::Mono, TEXT, 0.0);
        if on {
            let tw = c.text_width(&shown, 11.0, Weight::Mono, 0.0);
            c.rounded(x + 26.0 + tw, fy + 21.0, 6.0, 12.0, 1.5, MINT);
        }
    }

    let by = url_buttons_y();
    let half = (w - 24.0 - 8.0) * 0.5;
    widgets::button_solid(
        c,
        x + 12.0,
        by,
        half,
        34.0,
        pick(lang, "加入队列", "Add to queue"),
        Icon::Download,
        MINT,
    );
    widgets::mini_button(
        c,
        x + 12.0 + half + 8.0,
        by,
        half,
        34.0,
        pick(lang, "取消", "Cancel"),
        TEXT_MUTED,
    );

    c.text(
        pick(
            lang,
            "只接受 http:// 与 https://；没有 curl 的机器上 https 不可用",
            "http:// and https:// only; https needs curl on the machine",
        ),
        x + 16.0,
        by + 50.0,
        8.5,
        Weight::Mono,
        TEXT_FAINT,
        0.2,
    );

    keyboard::draw(c, x + 12.0, url_keys_y(), w - 24.0, st.term_caps, lang);
}

fn fetch_card(
    c: &mut Canvas,
    lang: Lang,
    fetch: &Fetch,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    active: bool,
) {
    let color = state_color(fetch.state);
    if active {
        widgets::rounded_card(c, x, y, w, h, 18.0, SURFACE_HI.fade(0.55));
    } else {
        widgets::card(c, x, y, w, h);
    }

    let name = c.ellipsize(fetch.name.get(lang), w - 96.0, 11.5, Weight::Mono, 0.1);
    c.text(&name, x + 16.0, y + 27.0, 11.5, Weight::Mono, TEXT, 0.1);
    widgets::tag(
        c,
        x + w - 74.0,
        y + 25.0,
        fetch.state.label().get(lang),
        color,
    );

    if !active {
        // a landed file: where it came from, how big, and the hash that matched
        let meta = format!("{} · {}", human_size(fetch.total), fetch.sha256);
        let meta = c.ellipsize(&meta, w - 32.0, 9.0, Weight::Mono, 0.25);
        c.text(
            &meta,
            x + 16.0,
            y + 46.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            0.25,
        );
        return;
    }

    // source, dim: the honest answer to "from where?"
    let url = c.ellipsize(fetch.url.as_ref(), w - 32.0, 9.0, Weight::Mono, 0.1);
    c.text(&url, x + 16.0, y + 45.0, 9.0, Weight::Mono, TEXT_FAINT, 0.1);

    let frac = fetch.progress();
    c.text(
        &format!("{:.0}%", frac * 100.0),
        x + 16.0,
        y + 84.0,
        26.0,
        Weight::Semibold,
        TEXT,
        0.0,
    );
    let right = if fetch.state == FetchState::Running {
        format!("{} MiB/s · {}", fetch.speed, mmss(fetch.eta_secs()))
    } else if fetch.state == FetchState::Verifying {
        pick(lang, "正在比对 sha256", "checking sha256").to_string()
    } else if fetch.state == FetchState::Done {
        if fetch.verified {
            pick(lang, "sha256 通过", "sha256 matched").to_string()
        } else {
            pick(
                lang,
                "没有校验值 · 不能当作可刷的包",
                "no hash · not flashable",
            )
            .to_string()
        }
    } else if fetch.state == FetchState::Paused {
        pick(lang, "已暂停 · .part 还在", "paused · .part kept").to_string()
    } else if fetch.state == FetchState::Failed {
        pick(lang, "失败 · .part 还在", "failed · .part kept").to_string()
    } else {
        pick(lang, "还没有开始", "not started").to_string()
    };
    c.text_right(
        &right,
        x + w - 16.0,
        y + 80.0,
        9.5,
        Weight::Mono,
        color,
        0.3,
    );

    widgets::progress(c, x + 16.0, y + 96.0, w - 32.0, 6.0, frac, color);

    c.text(
        &format!("{} / {}", human_size(fetch.have), human_size(fetch.total)),
        x + 16.0,
        y + 120.0,
        9.5,
        Weight::Mono,
        TEXT_MUTED,
        0.3,
    );
    // destination on the right of the same line: this is the line that says
    // "a file in /data", not "a partition"
    let dest = c.ellipsize(fetch.dest.as_ref(), w - 150.0, 9.0, Weight::Mono, 0.1);
    c.text_right(
        &dest,
        x + w - 16.0,
        y + 120.0,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        0.1,
    );

    if !fetch.error.is_empty() {
        let err = c.ellipsize(fetch.error.as_ref(), w - 32.0, 9.0, Weight::Mono, 0.1);
        c.text(&err, x + 16.0, y + 137.0, 9.0, Weight::Mono, RED, 0.1);
    }

    // actions, sized to the words rather than to the card
    let by = y + h - 46.0;
    match fetch.state {
        FetchState::Running => {
            widgets::button_ghost(
                c,
                x + 16.0,
                by,
                108.0,
                34.0,
                pick(lang, "暂停", "Pause"),
                Icon::Pause,
            );
            widgets::mini_button(
                c,
                x + 132.0,
                by,
                84.0,
                34.0,
                pick(lang, "取消", "Cancel"),
                TEXT_MUTED,
            );
        }
        FetchState::Planning | FetchState::Paused | FetchState::Failed => {
            widgets::button_solid(
                c,
                x + 16.0,
                by,
                120.0,
                34.0,
                pick(lang, "继续下载", "Resume"),
                Icon::Download,
                MINT,
            );
            widgets::mini_button(
                c,
                x + 144.0,
                by,
                84.0,
                34.0,
                pick(lang, "取消", "Cancel"),
                TEXT_MUTED,
            );
        }
        FetchState::Verifying => {
            c.text(
                pick(
                    lang,
                    "校验通过之前不会出现“可以刷”",
                    "nothing is writable until it matches",
                ),
                x + 16.0,
                by + 22.0,
                9.0,
                Weight::Mono,
                TEXT_MUTED,
                0.3,
            );
        }
        FetchState::Done => {
            if fetch.verified {
                widgets::button_solid(
                    c,
                    x + 16.0,
                    by,
                    150.0,
                    34.0,
                    pick(lang, "进入安装", "Open in install"),
                    Icon::Chevron,
                    MINT,
                );
            } else {
                c.text(
                    pick(
                        lang,
                        "没有 sha256 的文件不会被当成可刷的包",
                        "a file without a sha256 is never treated as flashable",
                    ),
                    x + 16.0,
                    by + 22.0,
                    9.0,
                    Weight::Mono,
                    TEXT_MUTED,
                    0.3,
                );
            }
        }
    }
}

/// The other transport: a host pushing a file over adb.
fn fetch_card_local(c: &mut Canvas, lang: Lang, st: &State, x: f32, y: f32, w: f32) {
    widgets::card(c, x, y, w, ROW_H);
    let (icon_color, tag, tag_color, sub) = if st.adb_running {
        (
            MINT,
            pick(lang, "运行中", "running"),
            MINT,
            pick(
                lang,
                "主机推送落到 /data/vela/in",
                "host pushes land in /data/vela/in",
            ),
        )
    } else {
        (
            TEXT_FAINT,
            pick(lang, "未运行", "stopped"),
            TEXT_DIM,
            pick(
                lang,
                "点按打开 USB 连接并启动 ADB",
                "tap to open USB link and start ADB",
            ),
        )
    };
    icons::draw(c, Icon::Usb, x + 16.0, y + 22.0, 18.0, icon_color);
    c.text(
        pick(lang, "ADB 接收", "ADB receive"),
        x + 44.0,
        y + 27.0,
        12.5,
        Weight::Medium,
        TEXT,
        0.2,
    );
    let sub = c.ellipsize(sub, w - 90.0, 9.0, Weight::Mono, 0.2);
    c.text(&sub, x + 44.0, y + 46.0, 9.0, Weight::Mono, TEXT_FAINT, 0.2);
    widgets::tag(c, x + w - 74.0, y + 25.0, tag, tag_color);
}

pub fn hits(st: &State, lang: Lang) -> Vec<Hit> {
    let _ = lang;
    let x = MARGIN;
    let w = vela_core::SCREEN_W - MARGIN * 2.0;

    if st.show_url {
        let mut v = vec![Hit::new(
            x + w - 76.0,
            URL_TOP + 8.0,
            60.0,
            24.0,
            RADIUS_SM,
            Act::CloseUrl,
        )];
        for which in 0..2u8 {
            v.push(Hit::new(
                x + 12.0,
                url_field_y(which),
                w - 24.0,
                URL_FIELD_H,
                RADIUS_SM,
                Act::UrlField(which),
            ));
        }
        let by = url_buttons_y();
        let half = (w - 24.0 - 8.0) * 0.5;
        v.push(Hit::new(x + 12.0, by, half, 34.0, 17.0, Act::UrlSubmit));
        v.push(Hit::new(
            x + 12.0 + half + 8.0,
            by,
            half,
            34.0,
            17.0,
            Act::CloseUrl,
        ));
        for (i, (_, kx, ky, kw, kh)) in keyboard::hit_rects(
            x + 12.0,
            url_keys_y(),
            w - 24.0,
            SCREEN_H - 14.0 - 60.0,
            0.0,
            SCREEN_W,
        )
        .into_iter()
        .enumerate()
        {
            v.push(Hit::new(kx, ky, kw, kh, RADIUS_SM, Act::UrlKey(i)));
        }
        return with_nav(v);
    }

    // the Wi-Fi card is a shortcut only once the state has actually been read
    // the Wi-Fi card opens the wireless page, which is where a network is picked
    let wifi_hit = Hit::new(x, WIFI_Y, w, WIFI_H, 20.0, Act::OpenWifi);
    let mut out = vec![wifi_hit];

    for (i, fetch) in st.fetches.iter().enumerate() {
        let h = card_height(st, i);
        let y = card_top(st, i);
        out.push(Hit::new(x, y, w, h, 18.0, Act::SelectFetch(i)));
        if i == st.fetch_selected {
            let by = y + h - 46.0;
            match fetch.state {
                FetchState::Running => {
                    out.push(Hit::new(x + 16.0, by, 108.0, 34.0, 17.0, Act::PauseFetch));
                    out.push(Hit::new(x + 132.0, by, 84.0, 34.0, 17.0, Act::DropFetch));
                }
                FetchState::Planning | FetchState::Paused | FetchState::Failed => {
                    out.push(Hit::new(x + 16.0, by, 120.0, 34.0, 17.0, Act::StartFetch));
                    out.push(Hit::new(x + 144.0, by, 84.0, 34.0, 17.0, Act::DropFetch));
                }
                FetchState::Done if fetch.verified => {
                    out.push(Hit::new(x + 16.0, by, 150.0, 34.0, 17.0, Act::OpenFetched));
                }
                FetchState::Done | FetchState::Verifying => {}
            }
        }
    }

    out.push(Hit::new(x, add_top(st), w, ADD_H, 23.0, Act::AddFetch));

    // ADB row: opens the USB overlay on Tools, where adbd is really started
    let adb_y = add_top(st) + ADD_H + GAP;
    out.push(Hit::new(x, adb_y, w, ROW_H, 18.0, Act::OpenUsb));

    with_nav(out)
}
