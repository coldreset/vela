//! Design tokens for the Vela recovery interface.
//!
//! Everything here is device independent: colours, spacing, radii and the type
//! scale. The renderer (`vela-ui`) consumes these directly in density
//! independent pixels (dp), so the same numbers work for the host preview and
//! for the on-device framebuffer.

/// Straight 8-bit sRGB colour with straight (non-premultiplied) alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self(r, g, b, 255)
    }

    #[allow(clippy::self_named_constructors)]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self(r, g, b, a)
    }

    /// Same colour at a different opacity (0.0 ..= 1.0).
    pub fn fade(self, k: f32) -> Self {
        let a = (self.3 as f32 * k.clamp(0.0, 1.0)).round();
        Self(self.0, self.1, self.2, a as u8)
    }

    /// Linear blend towards `other`, `t` in 0.0 ..= 1.0.
    pub fn mix(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let f = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Self(
            f(self.0, other.0),
            f(self.1, other.1),
            f(self.2, other.2),
            f(self.3, other.3),
        )
    }
}

// ---------------------------------------------------------------------------
// Surfaces
// ---------------------------------------------------------------------------

/// Page background. Near black, slightly blue.
pub const BG: Rgba = Rgba::rgb(0x07, 0x08, 0x0B);
/// Standard card.
pub const SURFACE: Rgba = Rgba::rgb(0x10, 0x13, 0x19);
/// Raised card / selected row.
pub const SURFACE_HI: Rgba = Rgba::rgb(0x17, 0x1C, 0x24);
/// Recessed well (console, log viewer).
pub const WELL: Rgba = Rgba::rgb(0x0A, 0x0C, 0x11);

// ---------------------------------------------------------------------------
// Lines and text
// ---------------------------------------------------------------------------

pub const BORDER: Rgba = Rgba::rgba(0xFF, 0xFF, 0xFF, 15);
pub const BORDER_HI: Rgba = Rgba::rgba(0xFF, 0xFF, 0xFF, 28);

pub const TEXT: Rgba = Rgba::rgb(0xEE, 0xF2, 0xF8);
pub const TEXT_MUTED: Rgba = Rgba::rgb(0xB6, 0xC0, 0xD0);
pub const TEXT_DIM: Rgba = Rgba::rgb(0x79, 0x85, 0x9A);
pub const TEXT_FAINT: Rgba = Rgba::rgb(0x4A, 0x54, 0x66);

// ---------------------------------------------------------------------------
// Accents
// ---------------------------------------------------------------------------

/// Primary: healthy / success / active.
pub const MINT: Rgba = Rgba::rgb(0x3B, 0xE3, 0xA8);
/// Secondary: installs, links, information.
pub const CYAN: Rgba = Rgba::rgb(0x56, 0xC8, 0xFF);
/// Warning: heat, low battery, unsigned packages.
pub const AMBER: Rgba = Rgba::rgb(0xFF, 0xB4, 0x4D);
/// Danger: destructive actions, failed verification.
pub const RED: Rgba = Rgba::rgb(0xFF, 0x6B, 0x6B);
/// Neutral accent for inactive tracks.
pub const TRACK: Rgba = Rgba::rgba(0xFF, 0xFF, 0xFF, 20);

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// Screen gutter.
pub const MARGIN: f32 = 16.0;
/// Standard gap between stacked blocks.
pub const GAP: f32 = 12.0;
/// Card radius.
pub const RADIUS: f32 = 22.0;
/// Inner card radius for nested surfaces.
pub const RADIUS_INNER: f32 = 16.0;
/// Small chip / icon tile radius.
pub const RADIUS_SM: f32 = 12.0;
/// Status bar height.
pub const STATUS_H: f32 = 30.0;
/// Floating bottom navigation height.
pub const NAV_H: f32 = 60.0;
/// Gap between content and the floating navigation.
pub const NAV_GAP: f32 = 14.0;

/// Reference screen size in dp (Xiaomi 17 Ultra-ish logical viewport).
pub const SCREEN_W: f32 = 360.0;
pub const SCREEN_H: f32 = 800.0;

// ---------------------------------------------------------------------------
// Type scale (dp)
// ---------------------------------------------------------------------------

pub const FS_DISPLAY: f32 = 27.0;
pub const FS_TITLE: f32 = 19.0;
pub const FS_HEADING: f32 = 16.0;
pub const FS_BODY: f32 = 14.0;
pub const FS_SMALL: f32 = 12.0;
pub const FS_MONO: f32 = 12.0;
pub const FS_LABEL: f32 = 9.5;

/// Tracking (dp per character) for the mono/tracking labels.
pub const TRACK_LABEL: f32 = 1.1;
