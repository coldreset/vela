//! Tools: the grid of utilities that do not fit on the home screen.

use vela_core::tokens::*;
use vela_core::{human_size, pick, Icon, Lang, State, BACKUP_PAGE};

use crate::action::{self, Act, Hit};
use crate::canvas::Canvas;
use crate::keyboard;
use crate::widgets;
use crate::{icons, Weight};

const TILE_H: f32 = 100.0;
const FILE_TOP: f32 = 156.0;
const FILE_ROW: f32 = 26.0;
const FILE_MAX_ROWS: usize = 19;
const TERM_TOP: f32 = 112.0;
const TERM_CARD_H: f32 = SCREEN_H - 80.0 - TERM_TOP;
const TERM_INPUT_H: f32 = 34.0;

const FSCK_TOP: f32 = 112.0;
const FSCK_CARD_H: f32 = SCREEN_H - 80.0 - FSCK_TOP;
const FSCK_ROW: f32 = 30.0;
const FSCK_MAX_ROWS: usize = 6;
const FSCK_BTN_H: f32 = 36.0;
/// The `/data` overlay uses the same card as the fsck one; it only lists lines.
const FBE_TOP: f32 = 112.0;
const FBE_CARD_H: f32 = SCREEN_H - 80.0 - FBE_TOP;

const BK_TOP: f32 = 112.0;
const BK_CARD_H: f32 = SCREEN_H - 80.0 - BK_TOP;
const BK_TAB_H: f32 = 30.0;
const BK_ROW: f32 = 26.0;
const BK_BTN_H: f32 = 36.0;

const USB_TOP: f32 = 112.0;
const USB_CARD_H: f32 = SCREEN_H - 80.0 - USB_TOP;
const USB_ROW: f32 = 30.0;
const USB_MAX_ROWS: usize = 6;
const USB_BTN_H: f32 = 36.0;

/// The storage overview lists volumes read-only; it has one button of its own.
const ST_TOP: f32 = 112.0;
const ST_CARD_H: f32 = SCREEN_H - 80.0 - ST_TOP;
const ST_ROW: f32 = 34.0;
const ST_BTN_H: f32 = 34.0;

fn term_keys_y() -> f32 {
    TERM_TOP + TERM_CARD_H - 12.0 - keyboard::height()
}

fn term_input_y() -> f32 {
    term_keys_y() - 8.0 - TERM_INPUT_H
}

fn fsck_list_y() -> f32 {
    FSCK_TOP + 44.0
}

fn fsck_rows(st: &State) -> usize {
    st.fsck_targets.len().min(FSCK_MAX_ROWS)
}

fn fsck_btn_y() -> f32 {
    FSCK_TOP + FSCK_CARD_H - 14.0 - FSCK_BTN_H
}

fn fsck_out_top(st: &State) -> f32 {
    fsck_list_y() + FSCK_ROW * fsck_rows(st) as f32 + 12.0
}

fn bk_tabs_y() -> f32 {
    BK_TOP + 42.0
}

fn bk_list_y() -> f32 {
    bk_tabs_y() + BK_TAB_H + 10.0
}

fn bk_len(st: &State) -> usize {
    if st.backup_restore {
        st.backup_files.len()
    } else {
        st.backup_parts.len()
    }
}

fn bk_pages(st: &State) -> usize {
    bk_len(st).div_ceil(BACKUP_PAGE).max(1)
}

fn bk_rows(st: &State) -> usize {
    bk_len(st)
        .saturating_sub(st.backup_page * BACKUP_PAGE)
        .min(BACKUP_PAGE)
}

fn bk_out_top() -> f32 {
    bk_list_y() + BK_ROW * BACKUP_PAGE as f32 + 10.0
}

fn bk_btn_y() -> f32 {
    BK_TOP + BK_CARD_H - 14.0 - BK_BTN_H
}

fn bk_pager_y() -> f32 {
    bk_btn_y() - 30.0
}

fn usb_list_y() -> f32 {
    USB_TOP + 44.0
}

fn usb_rows(st: &State) -> usize {
    st.usb_modes.len().min(USB_MAX_ROWS)
}

fn usb_btn_y() -> f32 {
    USB_TOP + USB_CARD_H - 14.0 - USB_BTN_H
}

fn usb_out_top(st: &State) -> f32 {
    usb_list_y() + USB_ROW * usb_rows(st) as f32 + 12.0
}

/// `mtp,adb` reads as "MTP + ADB" on screen; the wire format stays in state.
fn usb_label(mode: &str, lang: Lang) -> String {
    if mode == "none" {
        return pick(lang, "仅充电", "charge only").to_string();
    }
    mode.split(',')
        .map(|part| match part {
            "adb" => "ADB",
            "mtp" => "MTP",
            "ptp" => "PTP",
            "rndis" => "RNDIS",
            other => other,
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

pub fn hits(st: &State, _lang: Lang) -> Vec<Hit> {
    let x = MARGIN;
    let w = SCREEN_W - MARGIN * 2.0;
    if st.show_files {
        let mut v = vec![Hit::new(0.0, 0.0, SCREEN_W, SCREEN_H, 0.0, Act::CloseFiles)];
        let row_w = w - 16.0;
        let mut row = 0usize;
        if st.files_path.as_ref() != "/" {
            v.push(Hit::new(
                x + 8.0,
                FILE_TOP,
                row_w,
                FILE_ROW,
                RADIUS_SM,
                Act::FilesUp,
            ));
            row = 1;
        }
        let count = st.files.len().min(FILE_MAX_ROWS - row);
        for i in 0..count {
            v.push(Hit::new(
                x + 8.0,
                FILE_TOP + FILE_ROW * (row + i) as f32,
                row_w,
                FILE_ROW,
                RADIUS_SM,
                Act::OpenEntry(i),
            ));
        }
        return action::with_nav(v);
    }
    if st.show_kernel_log {
        return action::with_nav(vec![Hit::new(
            x,
            112.0,
            w,
            SCREEN_H - 160.0,
            RADIUS,
            Act::CloseLog,
        )]);
    }
    if st.show_storage {
        // the card closes on a tap anywhere, the rescan button sits on top of
        // that so it keeps its own meaning
        return action::with_nav(vec![
            Hit::new(x, ST_TOP, w, st_card_h(st), RADIUS, Act::CloseStorage),
            Hit::new(
                x + 16.0,
                st_btn_y(st),
                132.0,
                ST_BTN_H,
                RADIUS_SM,
                Act::StorageScan,
            ),
        ]);
    }
    if st.show_terminal {
        let mut v = vec![Hit::new(
            x + w - 76.0,
            TERM_TOP + 8.0,
            60.0,
            24.0,
            RADIUS_SM,
            Act::CloseTerminal,
        )];
        for (i, (_, kx, ky, kw, kh)) in keyboard::hit_rects(
            x + 12.0,
            term_keys_y(),
            w - 24.0,
            SCREEN_H - 14.0 - 60.0,
            0.0,
            SCREEN_W,
        )
        .into_iter()
        .enumerate()
        {
            v.push(Hit::new(kx, ky, kw, kh, RADIUS_SM, Act::TermKey(i)));
        }
        return action::with_nav(v);
    }
    if st.show_usb {
        let mut v = vec![Hit::new(
            x + w - 76.0,
            USB_TOP + 8.0,
            60.0,
            24.0,
            RADIUS_SM,
            Act::CloseUsb,
        )];
        for i in 0..usb_rows(st) {
            v.push(Hit::new(
                x + 8.0,
                usb_list_y() + USB_ROW * i as f32,
                w - 16.0,
                USB_ROW,
                RADIUS_SM,
                Act::UsbSelect(i),
            ));
        }
        v.push(Hit::new(
            x + 12.0,
            usb_btn_y(),
            w - 24.0,
            USB_BTN_H,
            RADIUS_SM,
            Act::UsbApply,
        ));
        return action::with_nav(v);
    }
    if st.show_backup {
        let mut v = vec![Hit::new(
            x + w - 76.0,
            BK_TOP + 8.0,
            60.0,
            24.0,
            RADIUS_SM,
            Act::CloseBackup,
        )];
        let tw = (w - 24.0 - 8.0) * 0.5;
        v.push(Hit::new(
            x + 12.0,
            bk_tabs_y(),
            tw,
            BK_TAB_H,
            RADIUS_SM,
            Act::BackupTab(0),
        ));
        v.push(Hit::new(
            x + 12.0 + tw + 8.0,
            bk_tabs_y(),
            tw,
            BK_TAB_H,
            RADIUS_SM,
            Act::BackupTab(1),
        ));
        let base = st.backup_page * BACKUP_PAGE;
        for i in 0..bk_rows(st) {
            v.push(Hit::new(
                x + 8.0,
                bk_list_y() + BK_ROW * i as f32,
                w - 16.0,
                BK_ROW,
                RADIUS_SM,
                Act::BackupSelect(base + i),
            ));
        }
        if bk_pages(st) > 1 {
            v.push(Hit::new(
                x + 12.0,
                bk_pager_y(),
                64.0,
                24.0,
                RADIUS_SM,
                Act::BackupPage(-1),
            ));
            v.push(Hit::new(
                x + w - 76.0,
                bk_pager_y(),
                64.0,
                24.0,
                RADIUS_SM,
                Act::BackupPage(1),
            ));
        }
        v.push(Hit::new(
            x + 12.0,
            bk_btn_y(),
            w - 24.0,
            BK_BTN_H,
            RADIUS_SM,
            Act::BackupRun,
        ));
        return action::with_nav(v);
    }
    if st.show_fbe {
        return action::with_nav(vec![Hit::new(
            x + w - 76.0,
            FBE_TOP + 8.0,
            60.0,
            24.0,
            RADIUS_SM,
            Act::CloseFbe,
        )]);
    }
    if st.show_fsck {
        let mut v = vec![Hit::new(
            x + w - 76.0,
            FSCK_TOP + 8.0,
            60.0,
            24.0,
            RADIUS_SM,
            Act::CloseFsck,
        )];
        for i in 0..fsck_rows(st) {
            v.push(Hit::new(
                x + 8.0,
                fsck_list_y() + FSCK_ROW * i as f32,
                w - 16.0,
                FSCK_ROW,
                RADIUS_SM,
                Act::FsckSelect(i),
            ));
        }
        let by = fsck_btn_y();
        let bw = (w - 24.0 - 8.0) * 0.5;
        v.push(Hit::new(
            x + 12.0,
            by,
            bw,
            FSCK_BTN_H,
            RADIUS_SM,
            Act::FsckCheck,
        ));
        v.push(Hit::new(
            x + 12.0 + bw + 8.0,
            by,
            bw,
            FSCK_BTN_H,
            RADIUS_SM,
            Act::FsckRepair,
        ));
        return action::with_nav(v);
    }
    let tw = 158.0;
    let mut v = Vec::new();
    for i in 0..st.tools.len() {
        let col = i % 2;
        let row = i / 2;
        v.push(Hit::new(
            x + (tw + 12.0) * col as f32,
            120.0 + (TILE_H + 12.0) * row as f32,
            tw,
            TILE_H,
            RADIUS,
            Act::Tool(i),
        ));
    }
    let rows = st.tools.len().div_ceil(2) as f32;
    let card_y = 120.0 + (TILE_H + 12.0) * rows + 12.0 + 10.0;
    for i in 0..3 {
        let act = if i == 2 {
            Act::OpenWifi
        } else if i == 0 {
            Act::Tool(3)
        } else {
            Act::Tool(7)
        };
        v.push(Hit::new(
            x,
            card_y + 8.0 + 34.0 * i as f32,
            328.0,
            34.0,
            RADIUS_SM,
            act,
        ));
    }
    crate::action::with_nav(v)
}

pub fn draw(c: &mut Canvas, st: &State, lang: Lang) {
    widgets::status_bar(c, st, lang);
    widgets::header(c, "TOOLS · UTILITIES", pick(lang, "工具箱", "Toolbox"));

    if st.show_storage {
        storage(c, st, lang);
        widgets::nav(c, lang, 3);
        return;
    }

    if st.show_files {
        file_browser(c, st, lang);
        widgets::nav(c, lang, 3);
        return;
    }

    if st.show_kernel_log {
        kernel_log(c, st, lang);
        widgets::nav(c, lang, 3);
        return;
    }

    if st.show_terminal {
        terminal(c, st, lang);
        widgets::nav(c, lang, 3);
        return;
    }

    if st.show_usb {
        usb(c, st, lang);
        widgets::nav(c, lang, 3);
        return;
    }

    if st.show_fbe {
        fbe(c, st, lang);
        widgets::nav(c, lang, 3);
        return;
    }

    if st.show_fsck {
        fsck(c, st, lang);
        widgets::nav(c, lang, 3);
        return;
    }

    if st.show_backup {
        backup(c, st, lang);
        widgets::nav(c, lang, 3);
        return;
    }

    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let tw = (w - 12.0) * 0.5;

    widgets::section_label(
        c,
        110.0,
        pick(lang, "全部工具", "ALL TOOLS"),
        Some(&format!("{:02}", st.tools.len())),
    );

    for (i, tool) in st.tools.iter().enumerate() {
        let col = i % 2;
        let row = i / 2;
        let tx = x + (tw + 12.0) * col as f32;
        let ty = 120.0 + (TILE_H + 12.0) * row as f32;
        widgets::card(c, tx, ty, tw, TILE_H);
        let tint = widgets::accent(tool.accent);
        widgets::icon_tile(c, tx + 14.0, ty + 14.0, 34.0, 12.0, tint, tool.icon, 18.0);
        let badge = tool.badge.get(lang);
        if !badge.is_empty() {
            c.text_right(
                badge,
                tx + tw - 14.0,
                ty + 28.0,
                8.5,
                Weight::Mono,
                TEXT_FAINT,
                0.6,
            );
        }
        c.text(
            tool.title.get(lang),
            tx + 14.0,
            ty + 66.0,
            13.5,
            Weight::Medium,
            TEXT,
            0.0,
        );
        let sub = c.ellipsize(tool.sub.get(lang), tw - 28.0, 9.0, Weight::Mono, 0.2);
        c.text(
            &sub,
            tx + 14.0,
            ty + 84.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            0.2,
        );
    }

    // ---- connections ----------------------------------------------------
    let rows = st.tools.len().div_ceil(2) as f32;
    let cy = 120.0 + (TILE_H + 12.0) * rows + 12.0;
    widgets::section_label(c, cy, pick(lang, "连接", "CONNECTIONS"), Some("RADIO"));
    let card_y = cy + 10.0;
    widgets::card(c, x, card_y, w, 112.0);

    let (wifi_value, wifi_color) = if !st.wifi.known {
        (pick(lang, "未读取", "not read"), TEXT_FAINT)
    } else if !st.wifi.enabled {
        (pick(lang, "已关闭", "off"), TEXT_FAINT)
    } else if st.wifi.connected {
        (st.wifi.ssid.get(lang), MINT)
    } else {
        (pick(lang, "未连接", "offline"), TEXT_FAINT)
    };
    let (adb_value, adb_color) = if st.adb_running {
        (pick(lang, "运行中", "running"), MINT)
    } else {
        (pick(lang, "未运行", "stopped"), TEXT_FAINT)
    };
    let usb = st.usb_config.as_ref();
    let (usb_value, usb_color) = if usb.is_empty() || usb == "—" {
        (pick(lang, "未读取", "not read"), TEXT_FAINT)
    } else if usb == "none" {
        (pick(lang, "未启用", "off"), TEXT_FAINT)
    } else {
        (usb, MINT)
    };
    let links: [(Icon, &str, &str, Rgba); 3] = [
        (Icon::Adb, "ADB", adb_value, adb_color),
        (Icon::Usb, "MTP", usb_value, usb_color),
        (Icon::Wifi, "Wi-Fi", wifi_value, wifi_color),
    ];
    for (i, (icon, name, value, color)) in links.iter().enumerate() {
        let ry = card_y + 8.0 + 34.0 * i as f32;
        let mid = ry + 17.0;
        icons::draw(c, *icon, x + 17.0, mid - 8.0, 16.0, *color);
        c.text(
            name,
            x + 45.0,
            mid + 4.4,
            12.5,
            Weight::Medium,
            TEXT_MUTED,
            0.2,
        );
        c.text_right(
            value,
            x + w - 16.0,
            mid + 4.0,
            9.5,
            Weight::Mono,
            *color,
            0.4,
        );
        if i + 1 < 3 {
            widgets::divider(c, x + 18.0, ry + 34.0, w - 36.0);
        }
    }

    widgets::nav(c, lang, 3);
}

/// Rows that fit between the card header and the button.
/// The card is only as tall as the list in it: a phone with four volumes should
/// not get a screenful of empty panel, and a full one should not scroll off.
fn st_card_h(st: &State) -> f32 {
    let rows = st.storage.len().clamp(1, 12) as f32;
    (44.0 + rows * ST_ROW + 26.0 + ST_BTN_H).min(ST_CARD_H)
}

fn st_rows(st: &State) -> usize {
    ((st_card_h(st) - 44.0 - 26.0 - ST_BTN_H) / ST_ROW) as usize
}

fn st_list_y() -> f32 {
    ST_TOP + 44.0
}

fn st_btn_y(st: &State) -> f32 {
    ST_TOP + st_card_h(st) - 14.0 - ST_BTN_H
}

/// `1.9 GiB` for a volume, or `—` when the phone did not say.
fn st_size(bytes: u64) -> String {
    if bytes == 0 {
        "—".to_string()
    } else {
        human_size(bytes)
    }
}

/// How full a volume is, in the wording the overview uses.
fn st_fill(st_row: &vela_core::StorageRow, lang: Lang) -> String {
    match st_row.used {
        Some(used) if st_row.size > 0 => format!(
            "{} / {}",
            human_size(used.min(st_row.size)),
            st_size(st_row.size)
        ),
        Some(used) => human_size(used),
        None if st_row.size > 0 => {
            format!(
                "{} / {}",
                pick(lang, "未挂载", "not mounted"),
                st_size(st_row.size)
            )
        }
        None => pick(lang, "未挂载", "not mounted").to_string(),
    }
}

fn st_kind(st_row: &vela_core::StorageRow, lang: Lang) -> &'static str {
    match st_row.kind {
        vela_core::StorageKind::Data => pick(lang, "数据", "data"),
        vela_core::StorageKind::Logical => pick(lang, "逻辑卷", "logical"),
        vela_core::StorageKind::Physical => pick(lang, "分区", "partition"),
    }
}

fn storage(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let card_h = st_card_h(st);
    widgets::card(c, x, ST_TOP, w, card_h);

    c.text(
        pick(lang, "存储概览", "STORAGE"),
        x + 16.0,
        ST_TOP + 24.0,
        10.5,
        Weight::Medium,
        TEXT,
        0.4,
    );
    let shown_count = st.storage.len().min(st_rows(st));
    let count = if shown_count < st.storage.len() {
        format!("{:02} / {:02} SHOWN", shown_count, st.storage.len())
    } else {
        format!("{:02} VOLUMES", st.storage.len())
    };
    c.text_right(
        &count,
        x + w - 16.0,
        ST_TOP + 24.0,
        8.5,
        Weight::Mono,
        TEXT_FAINT,
        0.8,
    );
    widgets::divider(c, x + 16.0, ST_TOP + 34.0, w - 32.0);

    if let Some(error) = st.storage_error.as_ref() {
        let s = c.ellipsize(error, w - 32.0, 9.0, Weight::Mono, 0.0);
        c.text(
            &s,
            x + 16.0,
            st_list_y() + 12.0,
            9.0,
            Weight::Mono,
            RED,
            0.0,
        );
    } else if st.storage.is_empty() {
        c.text(
            pick(lang, "正在读取分区…", "reading the block devices…"),
            x + 16.0,
            st_list_y() + 12.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            0.0,
        );
    }

    let limit = st_btn_y(st) - 8.0;
    let mut y = st_list_y();
    for row in st.storage.iter().take(st_rows(st)) {
        if y + ST_ROW > limit {
            break;
        }
        let name = c.ellipsize(&row.name, w * 0.52, 11.0, Weight::Mono, 0.0);
        c.text(&name, x + 16.0, y + 12.0, 11.0, Weight::Mono, TEXT, 0.0);
        let fill = st_fill(row, lang);
        let shown = c.ellipsize(&fill, w * 0.44, 9.0, Weight::Mono, 0.0);
        c.text_right(
            &shown,
            x + w - 16.0,
            y + 12.0,
            9.0,
            Weight::Mono,
            TEXT_MUTED,
            0.0,
        );

        let mut detail = String::from(st_kind(row, lang));
        if let Some(mount) = row.mount.as_ref() {
            detail.push_str(" · ");
            detail.push_str(mount);
        }
        if !row.fstype.is_empty() {
            detail.push_str(" · ");
            detail.push_str(&row.fstype);
        }
        let detail = c.ellipsize(&detail, w - 32.0, 8.5, Weight::Mono, 0.0);
        c.text(
            &detail,
            x + 16.0,
            y + 26.0,
            8.5,
            Weight::Mono,
            TEXT_FAINT,
            0.0,
        );
        y += ST_ROW;
    }

    let by = st_btn_y(st);
    widgets::button_ghost(
        c,
        x + 16.0,
        by,
        132.0,
        ST_BTN_H,
        pick(lang, "重新扫描", "rescan"),
        Icon::Arrow,
    );
    c.text_right(
        pick(lang, "点按空白处关闭", "tap outside to close"),
        x + w - 16.0,
        by + ST_BTN_H * 0.5 + 3.0,
        8.5,
        Weight::Mono,
        TEXT_FAINT,
        0.5,
    );
}

fn kernel_log(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let top = 112.0;
    let h = SCREEN_H - 48.0 - top;
    widgets::card(c, x, top, w, h);

    c.text(
        "KERNEL LOG",
        x + 16.0,
        top + 24.0,
        9.5,
        Weight::Mono,
        TEXT_MUTED,
        1.2,
    );
    let count = format!("{:02} LINES", st.kernel_log.len());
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

    let mut y = top + 40.0;
    let limit = top + h - 26.0;
    if st.kernel_log.is_empty() {
        c.text(
            pick(lang, "日志为空", "log is empty"),
            x + 16.0,
            y + 12.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            0.0,
        );
    }
    for line in st.kernel_log.iter() {
        if y + 12.0 > limit {
            break;
        }
        let s = c.ellipsize(line, w - 32.0, 8.5, Weight::Mono, 0.0);
        c.text(&s, x + 16.0, y + 9.0, 8.5, Weight::Mono, TEXT_MUTED, 0.0);
        y += 13.0;
    }

    c.text(
        pick(lang, "点按任意处关闭", "tap anywhere to close"),
        x + 16.0,
        top + h - 12.0,
        8.5,
        Weight::Mono,
        TEXT_FAINT,
        0.5,
    );
}

fn file_browser(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let top = 112.0;
    let h = SCREEN_H - 80.0 - top;
    widgets::card(c, x, top, w, h);

    let path = c.ellipsize(st.files_path.as_ref(), w - 90.0, 9.5, Weight::Mono, 0.0);
    c.text(
        &path,
        x + 16.0,
        top + 24.0,
        9.5,
        Weight::Mono,
        TEXT_MUTED,
        0.5,
    );
    let count = format!("{:02}", st.files.len());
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

    if let Some(err) = st.files_error.as_deref() {
        let line = c.ellipsize(err, w - 32.0, 9.0, Weight::Mono, 0.0);
        c.text(
            &line,
            x + 16.0,
            FILE_TOP + 14.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            0.0,
        );
        return;
    }

    let mut row = 0usize;
    if st.files_path.as_ref() != "/" {
        c.text(
            "‹",
            x + 18.0,
            FILE_TOP + 17.5,
            12.0,
            Weight::Mono,
            TEXT_FAINT,
            0.0,
        );
        c.text(
            pick(lang, "上级目录", "parent"),
            x + 34.0,
            FILE_TOP + 17.5,
            10.0,
            Weight::Mono,
            TEXT_FAINT,
            0.2,
        );
        widgets::divider(c, x + 18.0, FILE_TOP + FILE_ROW, w - 36.0);
        row = 1;
    }

    if st.files.is_empty() && st.files_error.is_none() {
        c.text(
            pick(lang, "空目录", "empty directory"),
            x + 16.0,
            FILE_TOP + FILE_ROW * row as f32 + 16.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            0.0,
        );
    }

    let count = st.files.len().min(FILE_MAX_ROWS - row);
    for (i, entry) in st.files.iter().take(count).enumerate() {
        let ry = FILE_TOP + FILE_ROW * (row + i) as f32;
        let name = c.ellipsize(&entry.name, w - 120.0, 10.5, Weight::Mono, 0.0);
        let color = if entry.dir { TEXT } else { TEXT_MUTED };
        c.text(&name, x + 18.0, ry + 17.5, 10.5, Weight::Mono, color, 0.1);
        if entry.dir {
            c.text_right(
                "›",
                x + w - 18.0,
                ry + 17.5,
                12.0,
                Weight::Mono,
                TEXT_FAINT,
                0.0,
            );
        } else {
            let size = human_size(entry.size);
            c.text_right(
                &size,
                x + w - 18.0,
                ry + 17.0,
                8.5,
                Weight::Mono,
                TEXT_FAINT,
                0.4,
            );
        }
        if row + i + 1 < FILE_MAX_ROWS {
            widgets::divider(c, x + 18.0, ry + FILE_ROW, w - 36.0);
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

fn terminal(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    widgets::card(c, x, TERM_TOP, w, TERM_CARD_H);

    c.text(
        pick(lang, "只读终端", "READ-ONLY SHELL"),
        x + 16.0,
        TERM_TOP + 24.0,
        9.5,
        Weight::Mono,
        TEXT_MUTED,
        1.2,
    );
    let shell = if st.term_shell.is_empty() {
        pick(lang, "未找到 shell", "no shell").to_string()
    } else {
        st.term_shell.to_string()
    };
    let shell_color = if st.term_shell.is_empty() {
        AMBER
    } else {
        TEXT_FAINT
    };
    c.text_right(
        &shell,
        x + w - 88.0,
        TERM_TOP + 24.0,
        8.5,
        Weight::Mono,
        shell_color,
        0.4,
    );
    widgets::mini_button(
        c,
        x + w - 76.0,
        TERM_TOP + 8.0,
        60.0,
        24.0,
        pick(lang, "关闭", "close"),
        TEXT_MUTED,
    );
    widgets::divider(c, x + 16.0, TERM_TOP + 34.0, w - 32.0);

    // output, newest line at the bottom
    let out_top = TERM_TOP + 40.0;
    let out_bottom = term_input_y() - 10.0;
    let line_h = 13.0;
    let max_lines = ((out_bottom - out_top) / line_h) as usize;
    if st.term_lines.is_empty() {
        // short lines: a long sentence is cut off long before it is read
        let lines = [
            (
                pick(
                    lang,
                    "只读：只能运行查看类命令",
                    "read-only: look-only commands",
                ),
                TEXT_FAINT,
            ),
            (
                pick(
                    lang,
                    "写入请走界面流程（有备份和确认）",
                    "writes go through the guarded flows",
                ),
                TEXT_FAINT,
            ),
            (pick(lang, "试试：ls /data", "try: ls /data"), TEXT_MUTED),
            (
                pick(lang, "试试：dmesg | tail -20", "try: dmesg | tail -20"),
                TEXT_MUTED,
            ),
        ];
        for (i, (line, color)) in lines.iter().enumerate() {
            let shown = c.ellipsize(line, w - 32.0, 9.0, Weight::Mono, 0.2);
            c.text(
                &shown,
                x + 16.0,
                out_top + 12.0 + i as f32 * 16.0,
                9.0,
                Weight::Mono,
                *color,
                0.2,
            );
        }
    }
    let start = st.term_lines.len().saturating_sub(max_lines);
    let mut y = out_top;
    for line in st.term_lines[start..].iter() {
        let shown = c.ellipsize(line, w - 32.0, 8.5, Weight::Mono, 0.0);
        let color = if line.starts_with("> ") {
            MINT
        } else {
            TEXT_MUTED
        };
        c.text(&shown, x + 16.0, y + 9.0, 8.5, Weight::Mono, color, 0.0);
        y += line_h;
    }

    let iy = term_input_y();
    widgets::well(c, x + 12.0, iy, w - 24.0, TERM_INPUT_H);
    c.text(">", x + 22.0, iy + 22.0, 11.0, Weight::Mono, MINT, 0.0);
    // the caret is what shows where the next character goes; a space stays a
    // space, exactly as it will be sent
    let mut cx = x + 22.0 + c.text_width("> ", 11.0, Weight::Mono, 0.0);
    let limit = x + w - 80.0;
    for ch in st.term_input.chars() {
        let one = ch.to_string();
        let advance = c.text_width(&one, 11.0, Weight::Mono, 0.0);
        if cx + advance > limit {
            break;
        }
        c.text(&one, cx, iy + 22.0, 11.0, Weight::Mono, TEXT, 0.0);
        cx += advance;
    }
    c.rounded(cx + 2.0, iy + 11.0, 6.0, 13.0, 1.5, MINT);
    if st.term_busy {
        c.text_right(
            pick(lang, "运行中…", "running…"),
            x + w - 22.0,
            iy + 22.0,
            8.5,
            Weight::Mono,
            AMBER,
            0.4,
        );
    }

    keyboard::draw(c, x + 12.0, term_keys_y(), w - 24.0, st.term_caps, lang);
}

/// One line saying what the last run did, in the colour that matches it.
fn fsck_status(st: &State, lang: Lang) -> (String, Rgba) {
    if st.fsck_running {
        return (pick(lang, "运行中…", "running…").to_string(), AMBER);
    }
    match st.fsck_exit {
        None => (
            pick(lang, "尚未运行", "not run yet").to_string(),
            TEXT_FAINT,
        ),
        Some(0) if st.fsck_repair => (pick(lang, "修复完成", "repaired").to_string(), MINT),
        Some(0) => (
            pick(lang, "干净 · 没有错误", "clean · no errors").to_string(),
            MINT,
        ),
        Some(code) if st.fsck_repair => (
            format!(
                "{} {code}",
                pick(lang, "修复未完成 · 退出码", "repair incomplete · exit")
            ),
            AMBER,
        ),
        Some(code) => (
            format!(
                "{} {code}",
                pick(lang, "发现错误 · 退出码", "errors found · exit")
            ),
            AMBER,
        ),
    }
}

/// The `/data` unlock overlay: what the chain did, step by step.
///
/// It is a report, not a switch: the unlock happens once at startup, so the
/// screen can say which layer stopped without pretending a tap would help.
fn fbe(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    widgets::card(c, x, FBE_TOP, w, FBE_CARD_H);

    c.text(
        pick(lang, "/data 解密", "DATA UNLOCK"),
        x + 16.0,
        FBE_TOP + 24.0,
        9.5,
        Weight::Mono,
        TEXT_MUTED,
        1.2,
    );
    widgets::mini_button(
        c,
        x + w - 76.0,
        FBE_TOP + 8.0,
        60.0,
        24.0,
        pick(lang, "关闭", "close"),
        TEXT_MUTED,
    );
    widgets::divider(c, x + 16.0, FBE_TOP + 34.0, w - 32.0);

    let (status, color) = if !st.fbe {
        (pick(lang, "未启用 FBE", "FBE is not enabled"), TEXT_FAINT)
    } else if st.fbe_error.is_some() {
        (pick(lang, "卡住了", "stopped"), AMBER)
    } else if st.data_mounted {
        (
            pick(lang, "已解密，只读挂载", "decrypted, mounted read-only"),
            MINT,
        )
    } else {
        (pick(lang, "还没试过解锁", "not attempted"), TEXT_FAINT)
    };
    c.text(
        status,
        x + 16.0,
        FBE_TOP + 56.0,
        11.0,
        Weight::Mono,
        color,
        0.0,
    );

    let mut y = FBE_TOP + 74.0;
    let bottom = FBE_TOP + FBE_CARD_H - 16.0;
    let line_h = 14.0;
    if let Some(error) = st.fbe_error.as_deref() {
        let shown = c.ellipsize(error, w - 32.0, 9.0, Weight::Mono, 0.0);
        c.text(&shown, x + 16.0, y + 9.0, 9.0, Weight::Mono, AMBER, 0.0);
        y += line_h * 2.0;
    }
    for line in st.fbe_lines.iter() {
        if y + 9.0 > bottom {
            break;
        }
        let shown = c.ellipsize(line, w - 32.0, 8.5, Weight::Mono, 0.0);
        c.text(
            &shown,
            x + 16.0,
            y + 9.0,
            8.5,
            Weight::Mono,
            TEXT_MUTED,
            0.0,
        );
        y += line_h;
    }
    if st.fbe_lines.is_empty() && st.fbe_error.is_none() {
        c.text(
            pick(
                lang,
                "开机时才会尝试解密；这里显示每一步的结果",
                "the unlock runs at startup; this shows each step",
            ),
            x + 16.0,
            y + 9.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            0.0,
        );
    }
}

fn fsck(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    widgets::card(c, x, FSCK_TOP, w, FSCK_CARD_H);

    c.text(
        pick(lang, "分区修复", "FSCK"),
        x + 16.0,
        FSCK_TOP + 24.0,
        9.5,
        Weight::Mono,
        TEXT_MUTED,
        1.2,
    );
    widgets::mini_button(
        c,
        x + w - 76.0,
        FSCK_TOP + 8.0,
        60.0,
        24.0,
        pick(lang, "关闭", "close"),
        TEXT_MUTED,
    );
    widgets::divider(c, x + 16.0, FSCK_TOP + 34.0, w - 32.0);

    if st.fsck_targets.is_empty() {
        c.text(
            pick(lang, "没有可检查的文件系统", "no filesystem to check"),
            x + 16.0,
            fsck_list_y() + 18.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            0.0,
        );
    }
    for (i, target) in st.fsck_targets.iter().take(fsck_rows(st)).enumerate() {
        let ry = fsck_list_y() + FSCK_ROW * i as f32;
        if i == st.fsck_selected {
            c.rounded(
                x + 8.0,
                ry + 1.0,
                w - 16.0,
                FSCK_ROW - 2.0,
                RADIUS_SM,
                SURFACE_HI,
            );
        }
        let name = c.ellipsize(&target.name, w - 200.0, 11.0, Weight::Mono, 0.0);
        c.text(&name, x + 18.0, ry + 19.5, 11.0, Weight::Mono, TEXT, 0.0);
        let facts = format!("{} · {}", target.fs, human_size(target.size));
        c.text_right(
            &facts,
            x + w - 84.0,
            ry + 19.0,
            9.0,
            Weight::Mono,
            TEXT_DIM,
            0.2,
        );
        let (state, color) = if target.mounted {
            (pick(lang, "已挂载", "mounted"), AMBER)
        } else {
            (pick(lang, "未挂载", "unmounted"), TEXT_FAINT)
        };
        c.text_right(
            state,
            x + w - 18.0,
            ry + 19.0,
            9.0,
            Weight::Mono,
            color,
            0.2,
        );
    }

    let out_top = fsck_out_top(st);
    let out_bottom = fsck_btn_y() - 14.0;
    widgets::divider(c, x + 16.0, out_top - 6.0, w - 32.0);
    let (status, status_color) = fsck_status(st, lang);
    c.text(
        &status,
        x + 16.0,
        out_top + 12.0,
        9.5,
        Weight::Mono,
        status_color,
        0.2,
    );

    let mut y = out_top + 24.0;
    if let Some(error) = st.fsck_error.as_deref() {
        let line = c.ellipsize(error, w - 32.0, 9.0, Weight::Mono, 0.0);
        c.text(&line, x + 16.0, y + 9.0, 9.0, Weight::Mono, AMBER, 0.0);
    } else {
        let line_h = 13.0;
        let max_lines = ((out_bottom - y) / line_h).max(0.0) as usize;
        let start = st.fsck_lines.len().saturating_sub(max_lines);
        for line in st.fsck_lines[start..].iter() {
            let shown = c.ellipsize(line, w - 32.0, 8.5, Weight::Mono, 0.0);
            c.text(
                &shown,
                x + 16.0,
                y + 9.0,
                8.5,
                Weight::Mono,
                TEXT_MUTED,
                0.0,
            );
            y += line_h;
        }
        if st.fsck_lines.is_empty() && !st.fsck_running {
            c.text(
                pick(
                    lang,
                    "先做只读检查，确认有问题再修复",
                    "check read-only first, repair only if needed",
                ),
                x + 16.0,
                y + 9.0,
                9.0,
                Weight::Mono,
                TEXT_FAINT,
                0.0,
            );
        }
    }

    let by = fsck_btn_y();
    let bw = (w - 24.0 - 8.0) * 0.5;
    widgets::button_ghost(
        c,
        x + 12.0,
        by,
        bw,
        FSCK_BTN_H,
        pick(lang, "只读检查", "check"),
        Icon::Shield,
    );
    let (label, tint) = if st.fsck_repair_confirm {
        (pick(lang, "再点一次确认", "tap again"), AMBER)
    } else {
        (pick(lang, "修复", "repair"), RED)
    };
    widgets::button_solid(
        c,
        x + 12.0 + bw + 8.0,
        by,
        bw,
        FSCK_BTN_H,
        label,
        Icon::Wrench,
        tint,
    );
}

/// What the last backup or restore did, in the colour that matches it.
fn backup_status(st: &State, lang: Lang) -> (String, Rgba) {
    if st.backup_running {
        return (pick(lang, "写入中…", "writing…").to_string(), AMBER);
    }
    if st.backup_error.is_some() {
        return (
            pick(lang, "失败 · 原因见下", "failed · see below").to_string(),
            AMBER,
        );
    }
    if st.backup_lines.is_empty() {
        return (
            pick(lang, "选一项再开始", "pick one, then run").to_string(),
            TEXT_FAINT,
        );
    }
    (pick(lang, "完成", "done").to_string(), MINT)
}

fn backup(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    widgets::card(c, x, BK_TOP, w, BK_CARD_H);

    c.text(
        pick(lang, "备份与恢复", "BACKUP"),
        x + 16.0,
        BK_TOP + 24.0,
        9.5,
        Weight::Mono,
        TEXT_MUTED,
        1.2,
    );
    widgets::mini_button(
        c,
        x + w - 76.0,
        BK_TOP + 8.0,
        60.0,
        24.0,
        pick(lang, "关闭", "close"),
        TEXT_MUTED,
    );
    widgets::divider(c, x + 16.0, BK_TOP + 34.0, w - 32.0);

    // dump / restore switch
    let tw = (w - 24.0 - 8.0) * 0.5;
    let tabs = [
        (pick(lang, "备份分区", "dump"), !st.backup_restore),
        (pick(lang, "恢复备份", "restore"), st.backup_restore),
    ];
    for (i, (label, on)) in tabs.iter().enumerate() {
        let tx = x + 12.0 + (tw + 8.0) * i as f32;
        if *on {
            c.rounded(tx, bk_tabs_y(), tw, BK_TAB_H, RADIUS_SM, SURFACE_HI);
            c.rounded_stroke(
                tx,
                bk_tabs_y(),
                tw,
                BK_TAB_H,
                RADIUS_SM,
                1.0,
                MINT.fade(0.45),
            );
        } else {
            c.rounded_stroke(tx, bk_tabs_y(), tw, BK_TAB_H, RADIUS_SM, 1.0, BORDER);
        }
        let color = if *on { TEXT } else { TEXT_MUTED };
        c.text_center(
            label,
            tx + tw * 0.5,
            bk_tabs_y() + BK_TAB_H * 0.5 + 4.0,
            11.0,
            Weight::Medium,
            color,
            0.2,
        );
    }

    // one page of the current list
    let base = st.backup_page * BACKUP_PAGE;
    if bk_len(st) == 0 {
        c.text(
            if st.backup_restore {
                pick(
                    lang,
                    "备份目录里还没有镜像",
                    "no image in the backup folder yet",
                )
            } else {
                pick(lang, "没有可备份的分区", "nothing to dump")
            },
            x + 16.0,
            bk_list_y() + 18.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            0.0,
        );
    }
    if st.backup_restore {
        for (i, file) in st
            .backup_files
            .iter()
            .skip(base)
            .take(BACKUP_PAGE)
            .enumerate()
        {
            let ry = bk_list_y() + BK_ROW * i as f32;
            if base + i == st.backup_selected {
                c.rounded(
                    x + 8.0,
                    ry + 1.0,
                    w - 16.0,
                    BK_ROW - 2.0,
                    RADIUS_SM,
                    SURFACE_HI,
                );
            }
            let name = c.ellipsize(&file.name, w - 190.0, 10.5, Weight::Mono, 0.0);
            c.text(&name, x + 18.0, ry + 17.5, 10.5, Weight::Mono, TEXT, 0.0);
            c.text_right(
                &human_size(file.size),
                x + w - 84.0,
                ry + 17.0,
                9.0,
                Weight::Mono,
                TEXT_DIM,
                0.2,
            );
            let (tag, color) = if file.verified {
                (pick(lang, "已校验", "verified"), MINT)
            } else {
                (pick(lang, "无校验", "unverified"), AMBER)
            };
            c.text_right(tag, x + w - 18.0, ry + 17.0, 9.0, Weight::Mono, color, 0.2);
        }
    } else {
        for (i, part) in st
            .backup_parts
            .iter()
            .skip(base)
            .take(BACKUP_PAGE)
            .enumerate()
        {
            let ry = bk_list_y() + BK_ROW * i as f32;
            if base + i == st.backup_selected {
                c.rounded(
                    x + 8.0,
                    ry + 1.0,
                    w - 16.0,
                    BK_ROW - 2.0,
                    RADIUS_SM,
                    SURFACE_HI,
                );
            }
            let name = c.ellipsize(&part.name, w - 190.0, 10.5, Weight::Mono, 0.0);
            c.text(&name, x + 18.0, ry + 17.5, 10.5, Weight::Mono, TEXT, 0.0);
            c.text_right(
                &human_size(part.size),
                x + w - 84.0,
                ry + 17.0,
                9.0,
                Weight::Mono,
                TEXT_DIM,
                0.2,
            );
            let (tag, color) = if part.mounted {
                (pick(lang, "已挂载", "mounted"), AMBER)
            } else if !part.fits {
                (pick(lang, "放不下", "no room"), AMBER)
            } else {
                (pick(lang, "可备份", "ready"), TEXT_FAINT)
            };
            c.text_right(tag, x + w - 18.0, ry + 17.0, 9.0, Weight::Mono, color, 0.2);
        }
    }

    // status, progress, output
    let out_top = bk_out_top();
    widgets::divider(c, x + 16.0, out_top - 8.0, w - 32.0);
    let (status, status_color) = backup_status(st, lang);
    c.text(
        &status,
        x + 16.0,
        out_top + 10.0,
        9.5,
        Weight::Mono,
        status_color,
        0.2,
    );
    if st.backup_running || st.backup_total > 0 {
        let frac = if st.backup_total > 0 {
            (st.backup_written as f32 / st.backup_total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        widgets::progress(c, x + 16.0, out_top + 18.0, w - 32.0, 4.0, frac, MINT);
        let counts = format!(
            "{} / {}",
            human_size(st.backup_written),
            human_size(st.backup_total)
        );
        c.text_right(
            &counts,
            x + w - 16.0,
            out_top + 10.0,
            9.0,
            Weight::Mono,
            TEXT_DIM,
            0.2,
        );
    }

    let mut y = out_top + 34.0;
    let out_bottom = bk_pager_y() - 10.0;
    if let Some(error) = st.backup_error.as_deref() {
        // The reason is the point of this panel: wrap it instead of cutting it.
        let line_h = 13.0;
        let max_lines = ((out_bottom - y) / line_h).max(1.0) as usize;
        for line in c
            .wrap(error, w - 32.0, 9.0, Weight::Mono, 0.0)
            .into_iter()
            .take(max_lines)
        {
            c.text(&line, x + 16.0, y + 9.0, 9.0, Weight::Mono, AMBER, 0.0);
            y += line_h;
        }
    } else {
        let line_h = 13.0;
        let max_lines = ((out_bottom - y) / line_h).max(0.0) as usize;
        let start = st.backup_lines.len().saturating_sub(max_lines);
        for line in st.backup_lines[start..].iter() {
            let shown = c.ellipsize(line, w - 32.0, 8.5, Weight::Mono, 0.0);
            c.text(
                &shown,
                x + 16.0,
                y + 9.0,
                8.5,
                Weight::Mono,
                TEXT_MUTED,
                0.0,
            );
            y += line_h;
        }
    }

    if bk_pages(st) > 1 {
        let py = bk_pager_y();
        widgets::mini_button(
            c,
            x + 12.0,
            py,
            64.0,
            24.0,
            pick(lang, "‹ 上页", "‹ prev"),
            TEXT_MUTED,
        );
        widgets::mini_button(
            c,
            x + w - 76.0,
            py,
            64.0,
            24.0,
            pick(lang, "下页 ›", "next ›"),
            TEXT_MUTED,
        );
        let page = format!("{} / {}", st.backup_page + 1, bk_pages(st));
        c.text_center(
            &page,
            x + w * 0.5,
            py + 16.0,
            9.5,
            Weight::Mono,
            TEXT_DIM,
            0.2,
        );
    }

    let by = bk_btn_y();
    if st.backup_restore {
        let name = st
            .backup_files
            .get(st.backup_selected)
            .map(|f| f.part.clone())
            .unwrap_or_default();
        let (label, tint) = if st.backup_confirm {
            (
                format!(
                    "{} {name}",
                    pick(lang, "再点一次确认写回", "tap again to write back")
                ),
                AMBER,
            )
        } else {
            (format!("{} {name}", pick(lang, "恢复", "restore")), RED)
        };
        widgets::button_solid(
            c,
            x + 12.0,
            by,
            w - 24.0,
            BK_BTN_H,
            &label,
            Icon::Download,
            tint,
        );
    } else {
        let name = st
            .backup_parts
            .get(st.backup_selected)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let label = format!("{} {name}", pick(lang, "备份", "dump"));
        widgets::button_solid(
            c,
            x + 12.0,
            by,
            w - 24.0,
            BK_BTN_H,
            &label,
            Icon::Backup,
            MINT,
        );
    }
}

/// What the last USB switch did, in the colour that matches it.
fn usb_status(st: &State, lang: Lang) -> (String, Rgba) {
    if st.usb_running {
        return (pick(lang, "切换中…", "switching…").to_string(), AMBER);
    }
    if st.usb_error.is_some() {
        return (
            pick(lang, "没有生效 · 原因见下", "did not take · see below").to_string(),
            AMBER,
        );
    }
    if st.usb_lines.is_empty() {
        return (
            pick(lang, "选一个模式再切换", "pick a mode, then switch").to_string(),
            TEXT_FAINT,
        );
    }
    (pick(lang, "已切换", "switched").to_string(), MINT)
}

fn usb(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    widgets::card(c, x, USB_TOP, w, USB_CARD_H);

    c.text(
        pick(lang, "USB 连接", "USB LINK"),
        x + 16.0,
        USB_TOP + 24.0,
        9.5,
        Weight::Mono,
        TEXT_MUTED,
        1.2,
    );
    widgets::mini_button(
        c,
        x + w - 76.0,
        USB_TOP + 8.0,
        60.0,
        24.0,
        pick(lang, "关闭", "close"),
        TEXT_MUTED,
    );
    widgets::divider(c, x + 16.0, USB_TOP + 34.0, w - 32.0);

    if st.usb_modes.is_empty() {
        c.text(
            pick(
                lang,
                "这台手机没有上报可用的 USB 功能",
                "this phone reported no USB functions",
            ),
            x + 16.0,
            usb_list_y() + 18.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            0.0,
        );
    }
    for (i, mode) in st.usb_modes.iter().take(usb_rows(st)).enumerate() {
        let ry = usb_list_y() + USB_ROW * i as f32;
        if i == st.usb_selected {
            c.rounded(
                x + 8.0,
                ry + 1.0,
                w - 16.0,
                USB_ROW - 2.0,
                RADIUS_SM,
                SURFACE_HI,
            );
        }
        c.text(
            &usb_label(mode, lang),
            x + 18.0,
            ry + 19.5,
            11.0,
            Weight::Medium,
            TEXT,
            0.0,
        );
        c.text_right(
            mode,
            x + w - 84.0,
            ry + 19.0,
            9.0,
            Weight::Mono,
            TEXT_DIM,
            0.2,
        );
        let current = st.usb_state.as_ref() == mode;
        let (tag, color) = if current {
            (pick(lang, "当前", "current"), MINT)
        } else {
            (pick(lang, "可切换", "available"), TEXT_FAINT)
        };
        c.text_right(tag, x + w - 18.0, ry + 19.0, 9.0, Weight::Mono, color, 0.2);
    }

    let out_top = usb_out_top(st);
    let out_bottom = usb_btn_y() - 14.0;
    widgets::divider(c, x + 16.0, out_top - 6.0, w - 32.0);
    let (status, status_color) = usb_status(st, lang);
    c.text(
        &status,
        x + 16.0,
        out_top + 12.0,
        9.5,
        Weight::Mono,
        status_color,
        0.2,
    );
    let adb = if st.usb_adb_service {
        pick(lang, "adbd 服务：init 里有", "adbd service: present")
    } else {
        pick(lang, "adbd 服务：init 里没有", "adbd service: absent")
    };
    c.text_right(
        adb,
        x + w - 16.0,
        out_top + 12.0,
        8.5,
        Weight::Mono,
        TEXT_FAINT,
        0.2,
    );

    let mut y = out_top + 24.0;
    if let Some(error) = st.usb_error.as_deref() {
        let line = c.ellipsize(error, w - 32.0, 9.0, Weight::Mono, 0.0);
        c.text(&line, x + 16.0, y + 9.0, 9.0, Weight::Mono, AMBER, 0.0);
    } else {
        let line_h = 13.0;
        let max_lines = ((out_bottom - y) / line_h).max(0.0) as usize;
        let start = st.usb_lines.len().saturating_sub(max_lines);
        for line in st.usb_lines[start..].iter() {
            let shown = c.ellipsize(line, w - 32.0, 8.5, Weight::Mono, 0.0);
            c.text(
                &shown,
                x + 16.0,
                y + 9.0,
                8.5,
                Weight::Mono,
                TEXT_MUTED,
                0.0,
            );
            y += line_h;
        }
        if st.usb_lines.is_empty() && !st.usb_running {
            c.text(
                pick(
                    lang,
                    "切换会重连数据线 · adb 会断开重连",
                    "switching re-enumerates the cable · adb reconnects",
                ),
                x + 16.0,
                y + 9.0,
                9.0,
                Weight::Mono,
                TEXT_FAINT,
                0.0,
            );
        }
    }

    let mode = st
        .usb_modes
        .get(st.usb_selected)
        .cloned()
        .unwrap_or_default();
    let label = if mode.is_empty() {
        pick(lang, "没有可切换的模式", "no mode to switch to").to_string()
    } else {
        format!(
            "{} {}",
            pick(lang, "切换到", "switch to"),
            usb_label(&mode, lang)
        )
    };
    widgets::button_solid(
        c,
        x + 12.0,
        usb_btn_y(),
        w - 24.0,
        USB_BTN_H,
        &label,
        Icon::Usb,
        MINT,
    );
}
