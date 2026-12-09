//! Vela UI: a dependency-light software renderer plus the recovery screens.
//!
//! The renderer targets a 360x800 dp viewport. Nothing here talks to a device:
//! screens read a [`vela_core::State`] snapshot, so the same code draws the host
//! preview PNGs and (later) the on-device framebuffer.

// The drawing helpers mirror the shape of the canvas API they wrap (x, y, w, h,
// radius, colours, text): collapsing them into structs would make every call
// site noisier than the lint is worth.
#![allow(clippy::too_many_arguments)]
// Widget style structs are built by starting from `Default` and overriding the
// few fields a call site cares about.
#![allow(clippy::field_reassign_with_default)]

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
