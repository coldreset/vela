//! Screen registry. Every page is a pure function of the state snapshot and the
//! language, drawn onto a fresh 360x800 dp canvas.

use vela_core::tokens::{SCREEN_H, SCREEN_W};
use vela_core::{Lang, State};

use crate::action::Hit;
use crate::canvas::Canvas;
use crate::fonts::Fonts;
use crate::widgets;

pub mod boot;
pub mod home;
pub mod install;
pub mod plan;
pub mod progress;
pub mod settings;
pub mod storage;
pub mod timeline;
pub mod tools;
pub mod transfer;
pub mod triage;
pub mod wifi;

pub struct Page {
    /// Stable id used on the command line and in file names.
    pub id: &'static str,
    pub zh: &'static str,
    pub en: &'static str,
    pub draw: fn(&mut Canvas, &State, Lang),
    /// Control rectangles in the same order the focus cursor walks them.
    pub hits: fn(&State, Lang) -> Vec<Hit>,
}

pub const PAGES: &[Page] = &[
    Page {
        id: "home",
        zh: "系统状态",
        en: "Home",
        draw: home::draw,
        hits: home::hits,
    },
    Page {
        id: "install",
        zh: "安装系统",
        en: "Install",
        draw: install::draw,
        hits: install::hits,
    },
    Page {
        id: "progress",
        zh: "正在安装",
        en: "Progress",
        draw: progress::draw,
        hits: progress::hits,
    },
    Page {
        id: "transfer",
        zh: "传输",
        en: "Transfer",
        draw: transfer::draw,
        hits: transfer::hits,
    },
    Page {
        id: "boot",
        zh: "启动管理",
        en: "Boot slots",
        draw: boot::draw,
        hits: boot::hits,
    },
    Page {
        id: "storage",
        zh: "DSU 访客",
        en: "DSU guest",
        draw: storage::draw,
        hits: storage::hits,
    },
    Page {
        id: "tools",
        zh: "工具箱",
        en: "Toolbox",
        draw: tools::draw,
        hits: tools::hits,
    },
    Page {
        id: "settings",
        zh: "设置",
        en: "Settings",
        draw: settings::draw,
        hits: settings::hits,
    },
    Page {
        id: "triage",
        zh: "诊断台",
        en: "Triage",
        draw: triage::draw,
        hits: triage::hits,
    },
    Page {
        id: "timeline",
        zh: "变更记录",
        en: "Ledger",
        draw: timeline::draw,
        hits: timeline::hits,
    },
    Page {
        id: "plan",
        zh: "写入预演",
        en: "Write plan",
        draw: plan::draw,
        hits: plan::hits,
    },
];

pub fn page_ids() -> Vec<&'static str> {
    PAGES.iter().map(|p| p.id).collect()
}

pub fn find(id: &str) -> Option<&'static Page> {
    PAGES.iter().find(|p| p.id == id)
}

/// Index of a page in [`PAGES`].
pub fn index_of(id: &str) -> Option<usize> {
    PAGES.iter().position(|p| p.id == id)
}

/// Controls of one page, in focus order.
pub fn hits(id: &str, st: &State, lang: Lang) -> Vec<Hit> {
    match find(id) {
        Some(page) => (page.hits)(st, lang),
        None => Vec::new(),
    }
}

/// Paint one page onto an existing canvas, including the focus ring and toast.
pub fn draw_into(c: &mut Canvas, id: &str, st: &State, lang: Lang) {
    let Some(page) = find(id) else { return };
    c.clear(vela_core::tokens::BG);
    (page.draw)(c, st, lang);

    if st.focus != usize::MAX && st.focus_visible {
        let areas = (page.hits)(st, lang);
        if let Some(h) = areas.get(st.focus) {
            widgets::focus_ring(c, h.x, h.y, h.w, h.h, h.radius);
        }
    }

    if let Some(toast) = &st.toast {
        widgets::toast(c, &toast.text, toast.level);
    }
}

/// Render one page onto a fresh canvas.
pub fn render(
    id: &str,
    st: &State,
    lang: Lang,
    scale: f32,
    fonts: &Fonts,
) -> Result<Canvas, String> {
    if find(id).is_none() {
        return Err(format!("unknown page '{id}'"));
    }
    let mut c = Canvas::new(SCREEN_W, SCREEN_H, scale, fonts.clone());
    draw_into(&mut c, id, st, lang);
    Ok(c)
}
