//! Vela UI: a dependency-light software renderer plus the recovery screens.
//!
//! The renderer targets a 360x800 dp viewport. Nothing here talks to a device:
//! screens read a [`vela_core::State`] snapshot, so the same code draws the host
//! preview PNGs and (later) the on-device framebuffer.

pub mod action;
pub mod canvas;
pub mod fonts;
pub mod icons;
pub mod keyboard;
pub mod logo;
pub mod screens;
pub mod widgets;

pub use action::{hit_at, nav_hits, with_nav, Act, Hit};
pub use canvas::Canvas;
pub use fonts::{FontBook, Fonts, Weight};
pub use vela_core::tokens;
