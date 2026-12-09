//! DSU guest details. This used to be the file-backed second-system sizing
//! page; on a real phone the guest is a DSU image with its own userdata, so
//! there is nothing to size here.

use vela_core::tokens::*;
use vela_core::{human_size, pick, DsuState, Icon, Lang, State};

use crate::action::{self, Act, Hit};
use crate::canvas::Canvas;
use crate::widgets;
use crate::Weight;

const HERO_Y: f32 = 112.0;
const HERO_H: f32 = 116.0;
const FACTS_Y: f32 = 244.0;
const FACTS_H: f32 = 156.0;
const ACT_Y: f32 = 548.0;

fn dsu_label(st: &State, lang: Lang) -> &'static str {
    if st.dsu_installing {
        return pick(lang, "安装中", "installing");
    }
    match st.dsu {
        DsuState::Unknown => pick(lang, "未检测", "unknown"),
        DsuState::Absent => pick(lang, "未安装", "not installed"),
        DsuState::Installed => pick(lang, "已安装 · 未运行", "installed"),
        DsuState::Running => pick(lang, "运行中", "running"),
        DsuState::Disabled => pick(lang, "已停用", "disabled"),
    }
}

pub fn hits(st: &State, _lang: Lang) -> Vec<Hit> {
    let x = MARGIN;
    let w = SCREEN_W - MARGIN * 2.0;
    let mut v = Vec::new();
    let actionable = matches!(st.dsu, DsuState::Installed | DsuState::Disabled);
    let installable = st.dsu == DsuState::Absent && st.dsu_image.is_some() && !st.dsu_installing;
    if actionable && !st.dsu_installing {
        let primary = if st.dsu == DsuState::Installed {
            Act::DsuDisable
        } else {
            Act::DsuBootOnce
        };
        v.push(Hit::new(x, ACT_Y, 196.0, 46.0, 23.0, primary));
        v.push(Hit::new(
            x + 204.0,
            ACT_Y,
            w - 204.0,
            46.0,
            23.0,
            Act::DsuWipe,
        ));
    } else if installable {
        v.push(Hit::new(x, ACT_Y, w, 46.0, 23.0, Act::DsuInstall));
    }
    let back_y = if actionable || installable || st.dsu_installing {
        ACT_Y + 62.0
    } else {
        ACT_Y
    };
    v.push(Hit::new(x, back_y, w, 46.0, 23.0, Act::Go("boot")));
    action::with_nav(v)
}

pub fn draw(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;

    widgets::status_bar(c, st, lang);
    widgets::header(c, "DSU · GUEST", pick(lang, "DSU 访客", "DSU guest"));

    // ---- hero -----------------------------------------------------------
    widgets::card(c, x, HERO_Y, w, HERO_H);
    widgets::icon_tile(
        c,
        x + 16.0,
        HERO_Y + 18.0,
        48.0,
        14.0,
        MINT,
        Icon::Layers,
        24.0,
    );
    c.text(
        pick(
            lang,
            "Android 动态系统更新",
            "Android Dynamic System Updates",
        ),
        x + 78.0,
        HERO_Y + 34.0,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        0.3,
    );
    c.text(
        pick(lang, "DSU 访客", "DSU guest"),
        x + 78.0,
        HERO_Y + 58.0,
        19.0,
        Weight::Semibold,
        TEXT,
        0.1,
    );
    let status = dsu_label(st, lang);
    let sw = c.text_width(status, 10.0, Weight::Mono, 0.5);
    widgets::chip(
        c,
        x + w - 16.0 - sw - 22.0,
        HERO_Y + 18.0,
        status,
        if st.dsu == DsuState::Running {
            MINT
        } else {
            CYAN
        },
    );
    c.text(
        pick(
            lang,
            "访客系统与原厂系统互相独立，原厂数据不被读取。",
            "the guest and the stock system stay independent; stock data is not read.",
        ),
        x + 16.0,
        HERO_Y + 92.0,
        9.0,
        Weight::Mono,
        TEXT_DIM,
        0.3,
    );

    // ---- facts ----------------------------------------------------------
    widgets::card(c, x, FACTS_Y, w, FACTS_H);
    let facts = [
        (pick(lang, "状态", "status"), status.to_string()),
        (
            pick(lang, "存储", "storage"),
            pick(
                lang,
                "独立 userdata · 在 /data 里",
                "separate userdata · inside /data",
            )
            .to_string(),
        ),
        (
            pick(lang, "切换", "switch"),
            pick(
                lang,
                "Vela 设置下次启动 · 手动重启",
                "Vela sets next boot · reboot manually",
            )
            .to_string(),
        ),
        (
            pick(lang, "原厂", "stock"),
            pick(lang, "不受影响 · 未改动", "untouched · nothing written").to_string(),
        ),
    ];
    for (i, (k, v)) in facts.iter().enumerate() {
        let fy = FACTS_Y + 30.0 + 32.0 * i as f32;
        c.text(k, x + 16.0, fy, 9.0, Weight::Mono, TEXT_FAINT, 0.6);
        c.text(v, x + 96.0, fy, 10.5, Weight::Medium, TEXT_MUTED, 0.1);
        if i + 1 < facts.len() {
            widgets::divider(c, x + 16.0, fy + 14.0, w - 32.0);
        }
    }

    // ---- data -----------------------------------------------------------
    c.text(
        &format!(
            "/data {} · {}",
            human_size(st.data_free),
            pick(
                lang,
                "DSU 的 userdata 由 gsi_tool 管理",
                "DSU userdata is managed by gsi_tool"
            ),
        ),
        x,
        ACT_Y - 22.0,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        0.3,
    );

    let actionable = matches!(st.dsu, DsuState::Installed | DsuState::Disabled);
    let installable = st.dsu == DsuState::Absent && st.dsu_image.is_some() && !st.dsu_installing;
    if st.dsu_installing {
        widgets::card(c, x, ACT_Y, w, 46.0);
        c.text(
            pick(
                lang,
                "后台安装 GSI · 状态每 2 秒刷新",
                "background GSI install · refreshes every 2s",
            ),
            x + 16.0,
            ACT_Y + 28.0,
            10.5,
            Weight::Mono,
            CYAN,
            0.2,
        );
        widgets::button_ghost(
            c,
            x,
            ACT_Y + 62.0,
            w,
            46.0,
            pick(lang, "返回启动管理", "Back to boot"),
            Icon::Arrow,
        );
    } else if actionable {
        let (label, color) = match st.dsu {
            DsuState::Installed => (pick(lang, "停用 DSU", "Disable DSU"), AMBER),
            _ => (pick(lang, "启用并重启", "Enable & reboot"), MINT),
        };
        widgets::button_solid(c, x, ACT_Y, 196.0, 46.0, label, Icon::Power, color);
        let wipe = if st.dsu_wipe_confirm {
            pick(lang, "确认擦除", "Confirm wipe")
        } else {
            pick(lang, "擦除 DSU", "Wipe DSU")
        };
        if st.dsu_wipe_confirm {
            widgets::button_solid(
                c,
                x + 204.0,
                ACT_Y,
                w - 204.0,
                46.0,
                wipe,
                Icon::Wrench,
                RED,
            );
        } else {
            widgets::button_ghost(c, x + 204.0, ACT_Y, w - 204.0, 46.0, wipe, Icon::Wrench);
        }
        widgets::button_ghost(
            c,
            x,
            ACT_Y + 62.0,
            w,
            46.0,
            pick(lang, "返回启动管理", "Back to boot"),
            Icon::Arrow,
        );
    } else if installable {
        widgets::button_solid(
            c,
            x,
            ACT_Y,
            w,
            46.0,
            pick(lang, "安装 GSI", "Install GSI"),
            Icon::Download,
            MINT,
        );
        widgets::button_ghost(
            c,
            x,
            ACT_Y + 62.0,
            w,
            46.0,
            pick(lang, "返回启动管理", "Back to boot"),
            Icon::Arrow,
        );
    } else {
        widgets::button_ghost(
            c,
            x,
            ACT_Y,
            w,
            46.0,
            pick(lang, "返回启动管理", "Back to boot"),
            Icon::Arrow,
        );
    }

    let note = if st.dsu_installing {
        pick(
            lang,
            "安装日志 /data/vela/logs/dsu-install.log · 完成后手动启用",
            "log /data/vela/logs/dsu-install.log · enable manually when done",
        )
    } else if actionable {
        pick(
            lang,
            "停用只改下次启动 · 擦除只删 DSU 与它的 userdata · 不碰原厂分区",
            "disable changes next boot only · wipe removes the DSU and its userdata, not stock",
        )
    } else if installable {
        pick(
            lang,
            "安装写入 /data · 原厂不动 · 完成后手动启用并重启",
            "install writes inside /data · stock untouched · enable and reboot when done",
        )
    } else {
        pick(
            lang,
            "这里只读 · 不创建、调整或删除分区",
            "read only · nothing is created, resized or deleted",
        )
    };
    let note_y = if actionable || installable || st.dsu_installing {
        ACT_Y + 124.0
    } else {
        ACT_Y + 62.0
    };
    c.text(note, x, note_y, 9.0, Weight::Mono, TEXT_FAINT, 0.3);

    widgets::nav(c, lang, usize::MAX);
}
