//! Reusable dark-brass & slate custom screen layout toolkit (zero Horizon types in core).
//!
//! Generalized from `occultism-port/mod/src/terminal_ui.rs` and `lumenlance/mod/src/screens.rs`
//! so every Dawnforger suite shares crisp, interactive `mod_screen_open` UIs instead of falling
//! back to slash commands.

/// Screen-space rectangle in GUI logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Returns `true` if point `(px, py)` lies inside this rectangle.
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }

    /// Returns `[x, y, x + w, y + h]` matching Horizon's `DrawContext::fill`.
    pub fn bounds(&self) -> [f32; 4] {
        [self.x, self.y, self.x + self.w, self.y + self.h]
    }

    /// Sub-rectangle inset by `pad` pixels on all four sides.
    pub fn inset(&self, pad: f32) -> Self {
        Self {
            x: self.x + pad,
            y: self.y + pad,
            w: (self.w - 2.0 * pad).max(0.0),
            h: (self.h - 2.0 * pad).max(0.0),
        }
    }
}

/// Cohesive brass-and-slate palette shared by Horizon Skycraft and future Dawnforger UIs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub backdrop: u32,
    pub panel_bg: u32,
    pub panel_border: u32,
    pub header_bg: u32,
    pub button_bg: u32,
    pub button_hover: u32,
    pub button_active: u32,
    pub button_disabled: u32,
    pub gauge_bg: u32,
    pub gauge_ok: u32,
    pub gauge_warn: u32,
    pub gauge_danger: u32,
    pub text: u32,
    pub text_dim: u32,
    pub accent: u32,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            backdrop: 0xAA0C_0F14,
            panel_bg: 0xF21D_222B,
            panel_border: 0xFFB8_893C,
            header_bg: 0xFF28_2F3C,
            button_bg: 0xFF34_3D4E,
            button_hover: 0xFF47_546B,
            button_active: 0xFF2C_6E63,
            button_disabled: 0xFF23_272E,
            gauge_bg: 0xFF10_141B,
            gauge_ok: 0xFF3F_B984,
            gauge_warn: 0xFFE3_A83B,
            gauge_danger: 0xFFD9_534F,
            text: 0xFFF0_ECE2,
            text_dim: 0xFF9C_A6B5,
            accent: 0xFF4C_C9D8,
        }
    }
}

/// Interactive clickable button definition with an action tag.
#[derive(Clone, Debug, PartialEq)]
pub struct Button<A> {
    pub rect: Rect,
    pub label: String,
    pub enabled: bool,
    pub active: bool,
    pub action: A,
}

impl<A> Button<A> {
    pub fn new(rect: Rect, label: impl Into<String>, enabled: bool, active: bool, action: A) -> Self {
        Self {
            rect,
            label: label.into(),
            enabled,
            active,
            action,
        }
    }

    pub fn hit(&self, px: f32, py: f32) -> bool {
        self.enabled && self.rect.contains(px, py)
    }

    pub fn fill_color(&self, palette: &Palette, hovered: bool) -> u32 {
        if !self.enabled {
            palette.button_disabled
        } else if self.active {
            palette.button_active
        } else if hovered {
            palette.button_hover
        } else {
            palette.button_bg
        }
    }
}

/// Horizontal progress/resource gauge with semantic fill fraction (`0.0..=1.0`).
#[derive(Clone, Debug, PartialEq)]
pub struct GaugeBar {
    pub rect: Rect,
    pub label: String,
    pub value: f64,
    pub max: f64,
    pub unit: String,
}

impl GaugeBar {
    pub fn new(
        rect: Rect,
        label: impl Into<String>,
        value: f64,
        max: f64,
        unit: impl Into<String>,
    ) -> Self {
        Self {
            rect,
            label: label.into(),
            value,
            max,
            unit: unit.into(),
        }
    }

    pub fn fraction(&self) -> f32 {
        if self.max <= 0.0 {
            0.0
        } else {
            (self.value / self.max).clamp(0.0, 1.0) as f32
        }
    }

    pub fn fill_rect(&self) -> Rect {
        let inner = self.rect.inset(1.0);
        Rect::new(inner.x, inner.y, inner.w * self.fraction(), inner.h)
    }
}

/// Centered panel rectangle inside a viewport of `(vw, vh)`.
pub fn center_panel(vw: f32, vh: f32, panel_w: f32, panel_h: f32) -> Rect {
    let x = ((vw - panel_w) * 0.5).floor().max(4.0);
    let y = ((vh - panel_h) * 0.5).floor().max(4.0);
    Rect::new(x, y, panel_w, panel_h)
}

/// Finds the action of the first enabled button hit by `(px, py)`.
pub fn hit_test_buttons<A: Copy>(buttons: &[Button<A>], px: f32, py: f32) -> Option<A> {
    buttons.iter().find(|b| b.hit(px, py)).map(|b| b.action)
}
