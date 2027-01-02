//! Custom `mod_screen_open` control screen for `skycraft:portal_generator`.
//!
//! Allows configuring the target dimension (Overworld / The Nether / The End / any loaded modded
//! dimension), arrival coordinates (`Auto Linked` or custom X/Z), portal passage size (`Auto-Fit`
//! or manual override), inspecting jump energy (`50,000 FE`), and manually opening/closing a rift
//! in addition to Redstone / Signal Link triggering.

use crate::game::{self, MOD_ID, PortalAction, PortalSnapshot, lock};
use crate::sim::vessel::PORTAL_OPEN_COST_FE;
use crate::toolkit::screen_kit::{self, Button, GaugeBar, Palette, Rect};
use mod_api::{ClientHost, DrawContext, ScreenView};
use std::sync::Mutex;

const PANEL_W: f32 = 360.0;
const PANEL_H: f32 = 236.0;
const HEADER_H: f32 = 24.0;

const COLOR_VIOLET_ACCENT: u32 = 0xFF9E_5EFF;
const COLOR_CYAN_ACCENT: u32 = 0xFF56_DCEB;
const COLOR_DIVIDER: u32 = 0xFF34_2D4A;
const COLOR_TRACK_BORDER: u32 = 0xFF42_385C;
const COLOR_BTN_BORDER: u32 = 0xFF52_4673;
const COLOR_BTN_BORDER_HOVER: u32 = 0xFF9E_5EFF;
const COLOR_BTN_BORDER_ACTIVE: u32 = 0xFF56_DCEB;
const COLOR_BTN_BORDER_DISABLED: u32 = 0xFF2D_2A38;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UiAction {
    PrevDim,
    NextDim,
    ToggleAutoXz,
    StepX(i32),
    StepZ(i32),
    RadiusDown,
    RadiusUp,
    RadiusAuto,
    ToggleRift,
    Close,
}

static CURRENT: Mutex<Option<PortalSnapshot>> = Mutex::new(None);
static OUTBOX: Mutex<Vec<PortalAction>> = Mutex::new(Vec::new());
static CLOSE_REQUESTED: Mutex<bool> = Mutex::new(false);

pub fn set_snapshot(snap: PortalSnapshot) {
    *lock(&CURRENT) = Some(snap);
}

pub fn is_open() -> bool {
    lock(&CURRENT).is_some()
}

pub fn clear() {
    *lock(&CURRENT) = None;
}

pub fn flush_outbox(host: &mut dyn ClientHost) {
    let actions = std::mem::take(&mut *lock(&OUTBOX));
    let ch = game::portal_ui_action_channel();
    for act in actions {
        let _ = host.send_payload_to_server(&ch, act.to_payload());
    }
    let want_close = {
        let mut c = lock(&CLOSE_REQUESTED);
        let v = *c;
        *c = false;
        v
    };
    if want_close {
        clear();
        if host.mod_screen() == Some(MOD_ID) {
            let _ = host.mod_screen_close(MOD_ID);
        }
    }
}

fn panel_rect(screen_rect: [f32; 4]) -> Rect {
    let base = screen_kit::center_panel(screen_rect[2], screen_rect[3], PANEL_W, PANEL_H);
    Rect::new(screen_rect[0] + base.x, screen_rect[1] + base.y, base.w, base.h)
}

fn pretty_dim(id: &str) -> String {
    match id {
        "minecraft:overworld" => "Overworld".to_owned(),
        "minecraft:the_nether" => "The Nether".to_owned(),
        "minecraft:the_end" => "The End".to_owned(),
        other => other
            .split_once(':')
            .map_or(other, |(_, path)| path)
            .replace('_', " "),
    }
}

fn build_buttons(snap: &PortalSnapshot, p: Rect) -> Vec<Button<UiAction>> {
    let x = p.x + 14.0;
    let w = p.w - 28.0;
    let mut btns = Vec::new();

    // Row 1: Target Dimension cycle `<` / `>`
    let y_dim = p.y + HEADER_H + 22.0;
    btns.push(Button::new(Rect::new(x, y_dim, 26.0, 20.0), "<", true, false, UiAction::PrevDim));
    btns.push(Button::new(
        Rect::new(x + w - 26.0, y_dim, 26.0, 20.0),
        ">",
        true,
        false,
        UiAction::NextDim,
    ));

    // Row 2: Coordinates mode (`AUTO` vs `CUSTOM`) + X/Z step buttons
    let y_xz = y_dim + 38.0;
    let auto_lbl = if snap.custom_xz.is_none() {
        "Mode: Auto-Linked"
    } else {
        "Mode: Custom X/Z"
    };
    let custom_on = snap.custom_xz.is_some();
    btns.push(Button::new(
        Rect::new(x, y_xz, 118.0, 20.0),
        auto_lbl,
        true,
        custom_on,
        UiAction::ToggleAutoXz,
    ));
    btns.push(Button::new(
        Rect::new(x + 124.0, y_xz, 48.0, 20.0),
        "X -100",
        custom_on,
        false,
        UiAction::StepX(-100),
    ));
    btns.push(Button::new(
        Rect::new(x + 176.0, y_xz, 48.0, 20.0),
        "X +100",
        custom_on,
        false,
        UiAction::StepX(100),
    ));
    btns.push(Button::new(
        Rect::new(x + 230.0, y_xz, 48.0, 20.0),
        "Z -100",
        custom_on,
        false,
        UiAction::StepZ(-100),
    ));
    btns.push(Button::new(
        Rect::new(x + 282.0, y_xz, 50.0, 20.0),
        "Z +100",
        custom_on,
        false,
        UiAction::StepZ(100),
    ));

    // Row 3: Portal Radius (`Auto-Fit` / `-` / `+`)
    let y_rad = y_xz + 38.0;
    btns.push(Button::new(
        Rect::new(x, y_rad, 84.0, 20.0),
        "Auto-Fit",
        true,
        snap.radius_override == 0,
        UiAction::RadiusAuto,
    ));
    btns.push(Button::new(
        Rect::new(x + w - 60.0, y_rad, 28.0, 20.0),
        "-",
        true,
        false,
        UiAction::RadiusDown,
    ));
    btns.push(Button::new(
        Rect::new(x + w - 28.0, y_rad, 28.0, 20.0),
        "+",
        true,
        false,
        UiAction::RadiusUp,
    ));

    // Bottom action row: `[OPEN RIFT]` / `[CLOSE RIFT]` + `[Done]`
    let y_act = p.y + p.h - 32.0;
    let same_dim = snap.target_dim == snap.current_dim;
    let enough_fe = snap.energy_fe >= PORTAL_OPEN_COST_FE;
    let (rift_lbl, rift_enabled) = if snap.active_rift {
        ("Collapse Rift", true)
    } else if same_dim {
        ("Same Dimension", false)
    } else if !enough_fe {
        ("Need 50k FE", false)
    } else {
        ("Open Dimensional Rift", true)
    };
    btns.push(Button::new(
        Rect::new(x, y_act, 198.0, 22.0),
        rift_lbl,
        rift_enabled,
        snap.active_rift,
        UiAction::ToggleRift,
    ));
    btns.push(Button::new(
        Rect::new(x + w - 82.0, y_act, 82.0, 22.0),
        "Done",
        true,
        false,
        UiAction::Close,
    ));

    btns
}

fn draw_button(draw: &mut dyn DrawContext, b: &Button<UiAction>, hovered: bool, pal: &Palette) {
    let (bg, border, fg) = if !b.enabled {
        (0xFF1A_1C24, COLOR_BTN_BORDER_DISABLED, pal.text_dim)
    } else if b.active {
        (0xFF28_2046, COLOR_BTN_BORDER_ACTIVE, COLOR_CYAN_ACCENT)
    } else if hovered {
        (0xFF2C_2448, COLOR_BTN_BORDER_HOVER, pal.text)
    } else {
        (0xFF1E_2030, COLOR_BTN_BORDER, pal.text)
    };
    draw.fill(b.rect.bounds(), border);
    draw.fill(b.rect.inset(1.0).bounds(), bg);
    let tw = draw.text_width(&b.label);
    let tx = (b.rect.x + (b.rect.w - tw) * 0.5).max(b.rect.x + 3.0);
    let ty = b.rect.y + (b.rect.h - 8.0) * 0.5;
    draw.text(&b.label, [tx, ty], fg, true);
}

pub fn render(draw: &mut dyn DrawContext, screen: &ScreenView) {
    let Some(snap) = lock(&CURRENT).clone() else {
        return;
    };
    let pal = Palette::default();
    let p = panel_rect(screen.rect);

    // Subtle full-screen dimmed backdrop
    draw.fill(
        [screen.rect[0], screen.rect[1], screen.rect[2], screen.rect[3]],
        pal.backdrop,
    );

    // Outer frame & dark cosmic slate body
    draw.fill(p.bounds(), COLOR_VIOLET_ACCENT);
    draw.fill(p.inset(1.0).bounds(), 0xEE14_1624);

    // Header bar
    let header = Rect::new(p.x + 1.0, p.y + 1.0, p.w - 2.0, HEADER_H);
    draw.fill(header.bounds(), 0xFF1E_1934);
    draw.fill(
        [p.x + 1.0, p.y + HEADER_H + 1.0, p.w - 2.0, 1.0],
        COLOR_DIVIDER,
    );
    let title = if snap.ship_id.is_empty() {
        "DIMENSIONAL PORTAL GENERATOR"
    } else {
        "SHIP PORTAL GENERATOR (ONBOARD)"
    };
    draw.text(title, [p.x + 12.0, p.y + 9.0], COLOR_CYAN_ACCENT, true);
    let from_lbl = format!("From: {}", pretty_dim(&snap.current_dim));
    let fw = draw.text_width(&from_lbl);
    draw.text(&from_lbl, [p.x + p.w - fw - 12.0, p.y + 9.0], pal.text_dim, false);

    let x = p.x + 14.0;
    let w = p.w - 28.0;

    // Section 1: Target Dimension
    let y_dim_lbl = p.y + HEADER_H + 10.0;
    draw.text("TARGET DIMENSION", [x, y_dim_lbl], pal.text_dim, false);
    let y_dim = y_dim_lbl + 12.0;
    let dim_box = Rect::new(x + 30.0, y_dim, w - 60.0, 20.0);
    draw.fill(dim_box.bounds(), COLOR_TRACK_BORDER);
    draw.fill(dim_box.inset(1.0).bounds(), 0xFF11_1320);
    let target_name = format!("{}  ({})", pretty_dim(&snap.target_dim), snap.target_dim);
    let tw = draw.text_width(&target_name);
    let col = if snap.target_dim == snap.current_dim {
        0xFFFF_8866
    } else {
        0xFFE4_D2FF
    };
    draw.text(
        &target_name,
        [dim_box.x + (dim_box.w - tw) * 0.5, dim_box.y + 6.0],
        col,
        true,
    );

    // Section 2: Arrival Coordinates
    let y_xz_lbl = y_dim + 26.0;
    let xz_desc = match snap.custom_xz {
        Some([cx, cz]) => format!("DESTINATION COORDS:  X = {cx},  Z = {cz}  (Safe Airspace Scan)"),
        None => "DESTINATION COORDS:  Auto-Linked (8:1 Nether / Safe Airspace Scan)".to_owned(),
    };
    draw.text(&xz_desc, [x, y_xz_lbl], pal.text_dim, false);

    // Section 3: Portal Passage Diameter
    let y_rad_lbl = y_xz_lbl + 38.0;
    draw.text("PORTAL PASSAGE SIZE", [x, y_rad_lbl], pal.text_dim, false);
    let y_rad = y_rad_lbl + 12.0;
    let eff_rad = if snap.radius_override >= 3 {
        snap.radius_override
    } else {
        snap.auto_radius.max(6)
    };
    let rad_txt = if snap.radius_override == 0 {
        format!("Auto-Fit: {} blocks wide (r={})", eff_rad * 2, eff_rad)
    } else {
        format!("Manual: {} blocks wide (r={})", eff_rad * 2, eff_rad)
    };
    draw.text(&rad_txt, [x + 92.0, y_rad + 6.0], COLOR_CYAN_ACCENT, true);

    // Section 4: Jump Energy Gauge
    let y_fe = y_rad + 28.0;
    let fe_label = format!(
        "JUMP ENERGY:  {} / {} FE  (Cost: {} FE)",
        snap.energy_fe, snap.energy_cap_fe, PORTAL_OPEN_COST_FE
    );
    draw.text(&fe_label, [x, y_fe], pal.text, false);
    let gauge_rect = Rect::new(x, y_fe + 11.0, w, 10.0);
    let gauge = GaugeBar::new(
        gauge_rect,
        "FE",
        snap.energy_fe as f64,
        snap.energy_cap_fe.max(1) as f64,
        "FE",
    );
    draw.fill(gauge.rect.bounds(), COLOR_TRACK_BORDER);
    draw.fill(gauge.rect.inset(1.0).bounds(), 0xFF10_121E);
    let fill = gauge.fill_rect();
    if fill.w >= 1.0 && fill.h >= 1.0 {
        let gcol = if snap.energy_fe >= PORTAL_OPEN_COST_FE {
            COLOR_VIOLET_ACCENT
        } else {
            0xFFD8_7442
        };
        draw.fill(fill.bounds(), gcol);
    }

    // Status / Redstone hint (clipped cleanly inside panel width)
    let raw_hint = if !snap.status_line.is_empty() {
        snap.status_line.as_str()
    } else {
        "Redstone or Signal Link opens this rift ahead of your ship!"
    };
    let mut hint = raw_hint.to_owned();
    while hint.len() > 4 && draw.text_width(&hint) > w {
        hint.pop();
    }
    if hint.len() < raw_hint.len() && hint.len() > 3 {
        hint.truncate(hint.len().saturating_sub(3));
        hint.push_str("...");
    }
    draw.text(&hint, [x, y_fe + 26.0], 0xFF9E_B2CC, false);

    // Buttons
    let btns = build_buttons(&snap, p);
    for b in &btns {
        let hovered = b.rect.contains(screen.mouse[0], screen.mouse[1]);
        draw_button(draw, b, hovered, &pal);
    }
}

pub fn handle_click(_host: &dyn ClientHost, screen: &ScreenView) -> bool {
    let Some(snap) = lock(&CURRENT).clone() else {
        return false;
    };
    let p = panel_rect(screen.rect);
    let btns = build_buttons(&snap, p);
    let Some(hit) = btns
        .iter()
        .find(|b| b.hit(screen.mouse[0], screen.mouse[1]))
        .map(|b| b.action)
    else {
        return false;
    };

    let dims = if snap.available_dims.is_empty() {
        vec![
            "minecraft:overworld".to_owned(),
            "minecraft:the_nether".to_owned(),
            "minecraft:the_end".to_owned(),
        ]
    } else {
        snap.available_dims.clone()
    };
    let cur_idx = dims
        .iter()
        .position(|d| d == &snap.target_dim)
        .unwrap_or(0);

    let act = match hit {
        UiAction::PrevDim => {
            let next = (cur_idx + dims.len() - 1) % dims.len();
            Some(PortalAction::SetTargetDim {
                ship_id: snap.ship_id,
                block_pos: snap.block_pos,
                target_dim: dims[next].clone(),
            })
        }
        UiAction::NextDim => {
            let next = (cur_idx + 1) % dims.len();
            Some(PortalAction::SetTargetDim {
                ship_id: snap.ship_id,
                block_pos: snap.block_pos,
                target_dim: dims[next].clone(),
            })
        }
        UiAction::ToggleAutoXz => Some(PortalAction::SetCustomXz {
            ship_id: snap.ship_id,
            block_pos: snap.block_pos,
            custom_xz: if snap.custom_xz.is_some() {
                None
            } else {
                Some([0, 0])
            },
        }),
        UiAction::StepX(dx) => {
            let [cx, cz] = snap.custom_xz.unwrap_or([0, 0]);
            Some(PortalAction::SetCustomXz {
                ship_id: snap.ship_id,
                block_pos: snap.block_pos,
                custom_xz: Some([cx.saturating_add(dx), cz]),
            })
        }
        UiAction::StepZ(dz) => {
            let [cx, cz] = snap.custom_xz.unwrap_or([0, 0]);
            Some(PortalAction::SetCustomXz {
                ship_id: snap.ship_id,
                block_pos: snap.block_pos,
                custom_xz: Some([cx, cz.saturating_add(dz)]),
            })
        }
        UiAction::RadiusAuto => Some(PortalAction::SetRadius {
            ship_id: snap.ship_id,
            block_pos: snap.block_pos,
            radius: 0,
        }),
        UiAction::RadiusDown => {
            let cur = if snap.radius_override == 0 {
                snap.auto_radius.max(6)
            } else {
                snap.radius_override
            };
            Some(PortalAction::SetRadius {
                ship_id: snap.ship_id,
                block_pos: snap.block_pos,
                radius: cur.saturating_sub(2).max(4),
            })
        }
        UiAction::RadiusUp => {
            let cur = if snap.radius_override == 0 {
                snap.auto_radius.max(6)
            } else {
                snap.radius_override
            };
            Some(PortalAction::SetRadius {
                ship_id: snap.ship_id,
                block_pos: snap.block_pos,
                radius: (cur + 2).min(24),
            })
        }
        UiAction::ToggleRift => Some(PortalAction::ToggleRift {
            ship_id: snap.ship_id,
            block_pos: snap.block_pos,
        }),
        UiAction::Close => {
            *lock(&CLOSE_REQUESTED) = true;
            None
        }
    };

    if let Some(a) = act {
        lock(&OUTBOX).push(a);
    }
    true
}

pub fn handle_key(_host: &dyn ClientHost, key: &str) -> bool {
    if key == "key.keyboard.escape" || key == "key.keyboard.e" {
        *lock(&CLOSE_REQUESTED) = true;
        return true;
    }
    false
}
