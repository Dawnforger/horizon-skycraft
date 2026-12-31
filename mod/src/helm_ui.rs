//! Custom `mod_screen_open` Helm Dashboard & in-flight Pilot HUD built on `toolkit::screen_kit`.
//!
//! Displays buoyancy vs. mass, rocket VTOL TWR, atmospheric regime (`ATMO` / `STRATO` / `SPACE`),
//! pressurized cabin seal status, FE/fuel gauges, and interactive Launch/Pilot/Hover/Dock controls.

use crate::game::{self, HelmAction, HelmSnapshot, lock};
use crate::pilot;
use crate::render;
use crate::sim::vessel::{THIN_ATMO_Y, flight_regime};
use crate::toolkit::screen_kit::{self, Button, GaugeBar, Palette, Rect};
use mod_api::{ClientHost, Corner, Corners, DrawContext, ScreenView};
use std::sync::Mutex;

const PANEL_W: f32 = 296.0;
const PANEL_H: f32 = 228.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UiAction {
    Launch,
    Pilot,
    Hover,
    Dock,
    Close,
}

static CURRENT: Mutex<Option<HelmSnapshot>> = Mutex::new(None);
static OUTBOX: Mutex<Vec<HelmAction>> = Mutex::new(Vec::new());
static CLOSE_REQUESTED: Mutex<bool> = Mutex::new(false);

/// Stores the latest snapshot from the server and marks the dashboard open.
pub fn set_snapshot(snap: HelmSnapshot) {
    *lock(&CURRENT) = Some(snap);
}

pub fn is_open() -> bool {
    lock(&CURRENT).is_some()
}

pub fn clear() {
    *lock(&CURRENT) = None;
}

pub fn drain_outbox() -> Vec<HelmAction> {
    std::mem::take(&mut *lock(&OUTBOX))
}

fn layout_buttons(panel: Rect, snap: &HelmSnapshot) -> Vec<Button<UiAction>> {
    let bx = panel.x + 12.0;
    let bw = (panel.w - 30.0) * 0.5;
    let row1_y = panel.y + 158.0;
    let row2_y = panel.y + 184.0;

    let launch_label = if snap.flying { "In Flight" } else { "Launch Ship" };
    let pilot_label = if snap.piloting { "Release Helm" } else { "Take Helm" };
    let hover_label = if snap.hover_lock { "Hover: ON" } else { "Hover: OFF" };

    vec![
        Button::new(
            Rect::new(bx, row1_y, bw, 20.0),
            launch_label,
            !snap.flying && snap.can_fly,
            snap.flying,
            UiAction::Launch,
        ),
        Button::new(
            Rect::new(bx + bw + 6.0, row1_y, bw, 20.0),
            pilot_label,
            snap.flying,
            snap.piloting,
            UiAction::Pilot,
        ),
        Button::new(
            Rect::new(bx, row2_y, bw, 20.0),
            hover_label,
            snap.flying,
            snap.hover_lock,
            UiAction::Hover,
        ),
        Button::new(
            Rect::new(bx + bw + 6.0, row2_y, bw, 20.0),
            "Snap-Dock",
            snap.flying,
            false,
            UiAction::Dock,
        ),
        Button::new(
            Rect::new(panel.x + panel.w - 22.0, panel.y + 5.0, 16.0, 14.0),
            "X",
            true,
            false,
            UiAction::Close,
        ),
    ]
}

/// Renders the custom Helm Dashboard over the world.
pub fn render(draw: &mut dyn DrawContext, screen: &ScreenView<'_>) {
    let Some(snap) = lock(&CURRENT).clone() else {
        return;
    };
    let pal = Palette::default();
    let [sx, sy] = draw.size();
    let panel = screen_kit::center_panel(sx, sy, PANEL_W, PANEL_H);

    // Backdrop + framed brass panel.
    draw.fill([0.0, 0.0, sx, sy], pal.backdrop);
    draw.fill(panel.bounds(), pal.panel_border);
    draw.fill(panel.inset(1.0).bounds(), pal.panel_bg);

    // Header bar + atmospheric regime badge.
    let header = Rect::new(panel.x + 1.0, panel.y + 1.0, panel.w - 2.0, 22.0);
    draw.fill(header.bounds(), pal.header_bg);
    let title = if snap.ship_id.is_empty() {
        "Skycraft Helm".to_owned()
    } else {
        format!("Helm  •  {}", snap.ship_id)
    };
    draw.text(&title, [panel.x + 10.0, panel.y + 8.0], pal.text, true);

    let regime = flight_regime(snap.altitude);
    let atmo_pct = (snap.atmo_density * 100.0).round() as i32;
    let badge = format!("{} {}%", regime.label(), atmo_pct);
    let bw = draw.text_width(&badge);
    let badge_color = match regime {
        crate::sim::vessel::FlightRegime::Atmosphere => pal.gauge_ok,
        crate::sim::vessel::FlightRegime::Stratosphere => pal.gauge_warn,
        crate::sim::vessel::FlightRegime::Space => pal.accent,
    };
    draw.text(&badge, [panel.x + panel.w - bw - 30.0, panel.y + 8.0], badge_color, true);

    // Buoyancy / Rocket TWR gauge (fills to 100% if either buoyant OR vertical TWR >= 1.0).
    let effective_ratio = (snap.lift_capacity / snap.mass.max(1.0)).max(snap.vertical_twr);
    let lift_gauge = GaugeBar::new(
        Rect::new(panel.x + 12.0, panel.y + 40.0, panel.w - 24.0, 12.0),
        "Lift",
        effective_ratio.min(1.0),
        1.0,
        "",
    );
    draw.text(
        &format!(
            "Lift: {:.1}/{:.1}  •  Rocket TWR: {:.2}  ({} blks)",
            snap.lift_capacity, snap.mass, snap.vertical_twr, snap.block_count
        ),
        [panel.x + 12.0, panel.y + 29.0],
        pal.text_dim,
        false,
    );
    draw.fill(lift_gauge.rect.bounds(), pal.gauge_bg);
    let lift_color = if snap.can_fly {
        pal.gauge_ok
    } else {
        pal.gauge_danger
    };
    draw.fill(lift_gauge.fill_rect().bounds(), lift_color);

    // Power / Energy gauge.
    let fe_gauge = GaugeBar::new(
        Rect::new(panel.x + 12.0, panel.y + 70.0, panel.w - 24.0, 12.0),
        "Aether",
        snap.energy_fe as f64,
        snap.energy_cap_fe.max(1) as f64,
        "FE",
    );
    draw.text(
        &format!(
            "Aether FE: {} / {}  •  Fuel: {}t",
            snap.energy_fe, snap.energy_cap_fe, snap.fuel_ticks
        ),
        [panel.x + 12.0, panel.y + 59.0],
        pal.text_dim,
        false,
    );
    draw.fill(fe_gauge.rect.bounds(), pal.gauge_bg);
    draw.fill(fe_gauge.fill_rect().bounds(), pal.accent);

    // Flight telemetry readout.
    draw.text(
        &format!(
            "Thrust: {:.0}  •  Speed: {:.1} b/s  •  Alt: Y {:.1}",
            snap.forward_thrust,
            snap.speed * 20.0,
            snap.altitude
        ),
        [panel.x + 12.0, panel.y + 92.0],
        pal.text,
        false,
    );

    // Pressurization & space modules row.
    let cabin_text = if snap.cabin_sealed {
        "SEALED"
    } else if snap.altitude >= THIN_ATMO_Y {
        "OPEN (THIN AIR!)"
    } else {
        "OPEN DECK"
    };
    let cabin_color = if snap.cabin_sealed {
        pal.gauge_ok
    } else if snap.altitude >= THIN_ATMO_Y {
        pal.gauge_danger
    } else {
        pal.text_dim
    };
    draw.text(
        &format!(
            "Cabin: {cabin_text}   •   Caps: {}   •   Gyros: {}",
            snap.capacitor_count, snap.gyro_count
        ),
        [panel.x + 12.0, panel.y + 109.0],
        cabin_color,
        false,
    );

    // Status message line.
    let status_color = if snap.can_fly {
        pal.gauge_ok
    } else {
        pal.gauge_warn
    };
    draw.text(
        &snap.message,
        [panel.x + 12.0, panel.y + 130.0],
        status_color,
        false,
    );

    // Interactive buttons.
    let [mx, my] = screen.mouse;
    for btn in layout_buttons(panel, &snap) {
        let hovered = btn.rect.contains(mx, my);
        draw.fill(btn.rect.bounds(), btn.fill_color(&pal, hovered));
        let tw = draw.text_width(&btn.label);
        let tx = btn.rect.x + ((btn.rect.w - tw) * 0.5).max(2.0);
        let ty = btn.rect.y + ((btn.rect.h - 8.0) * 0.5).max(1.0);
        let tc = if btn.enabled { pal.text } else { pal.text_dim };
        draw.text(&btn.label, [tx, ty], tc, true);
    }

    // Subtle control hint footer.
    draw.text(
        "WASD steer  •  Space/Shift climb/descend  •  Esc close",
        [panel.x + 12.0, panel.y + panel.h - 14.0],
        pal.text_dim,
        false,
    );
}

/// Renders a compact translucent in-flight Pilot HUD in the top-left corner while piloting.
pub fn render_flight_hud(draw: &mut dyn DrawContext, corners: &mut Corners) {
    if is_open() {
        return;
    }
    let Some(ship_id) = pilot::active_ship() else {
        return;
    };
    let Some(v) = render::find(&ship_id) else {
        return;
    };

    let pal = Palette::default();
    let w = 188.0;
    let h = 62.0;
    let (x, y) = corners.place(Corner::TopLeft, w, h);
    let card = Rect::new(x, y, w, h);

    draw.fill(card.bounds(), pal.panel_border);
    draw.fill(card.inset(1.0).bounds(), 0xDC17_1C24);

    let regime = flight_regime(v.pose.pos[1]);
    let regime_color = match regime {
        crate::sim::vessel::FlightRegime::Atmosphere => pal.gauge_ok,
        crate::sim::vessel::FlightRegime::Stratosphere => pal.gauge_warn,
        crate::sim::vessel::FlightRegime::Space => pal.accent,
    };
    draw.text("SKYCRAFT", [x + 6.0, y + 5.0], pal.text, true);
    draw.text(regime.label(), [x + 68.0, y + 5.0], regime_color, true);
    if v.hover_lock {
        draw.text("HOVER", [x + w - 40.0, y + 5.0], pal.gauge_ok, true);
    }

    draw.text(
        &format!(
            "Y {:.1}  {:.1}b/s  HDG {:03.0}°  TWR {:.1}",
            v.pose.pos[1],
            v.speed * 20.0,
            v.pose.yaw_deg.rem_euclid(360.0),
            v.vertical_twr
        ),
        [x + 6.0, y + 19.0],
        pal.text,
        false,
    );

    // Compact FE bar + cabin seal chip.
    let fe_bar = GaugeBar::new(
        Rect::new(x + 6.0, y + 34.0, 96.0, 7.0),
        "FE",
        v.energy_fe as f64,
        v.energy_cap_fe.max(1) as f64,
        "FE",
    );
    draw.fill(fe_bar.rect.bounds(), pal.gauge_bg);
    draw.fill(fe_bar.fill_rect().bounds(), pal.accent);

    let cabin_lbl = if v.cabin_sealed {
        "SEALED"
    } else if v.pose.pos[1] >= THIN_ATMO_Y {
        "THIN!"
    } else {
        "OPEN"
    };
    let cabin_col = if v.cabin_sealed {
        pal.gauge_ok
    } else if v.pose.pos[1] >= THIN_ATMO_Y {
        pal.gauge_danger
    } else {
        pal.text_dim
    };
    draw.text(cabin_lbl, [x + 108.0, y + 33.0], cabin_col, true);

    draw.text(
        &format!("Fuel {}t  •  W/S A/D Spc/Shf", v.fuel_ticks),
        [x + 6.0, y + 48.0],
        pal.text_dim,
        false,
    );
}

/// Handles left-click inside the custom Helm Dashboard. Returns `true` if handled.
pub fn handle_click(_host: &dyn ClientHost, screen: &ScreenView<'_>) -> bool {
    let Some(snap) = lock(&CURRENT).clone() else {
        return false;
    };
    let panel = screen_kit::center_panel(screen.rect[2], screen.rect[3], PANEL_W, PANEL_H);
    let [mx, my] = screen.mouse;
    let btns = layout_buttons(panel, &snap);
    let Some(action) = screen_kit::hit_test_buttons(&btns, mx, my) else {
        return true;
    };
    match action {
        UiAction::Launch => lock(&OUTBOX).push(HelmAction::Launch {
            helm_pos: snap.helm_pos,
        }),
        UiAction::Pilot => lock(&OUTBOX).push(HelmAction::TogglePilot {
            ship_id: snap.ship_id,
        }),
        UiAction::Hover => lock(&OUTBOX).push(HelmAction::ToggleHover {
            ship_id: snap.ship_id,
        }),
        UiAction::Dock => {
            lock(&OUTBOX).push(HelmAction::SnapDock {
                ship_id: snap.ship_id,
            });
            clear();
            *lock(&CLOSE_REQUESTED) = true;
        }
        UiAction::Close => {
            clear();
            *lock(&CLOSE_REQUESTED) = true;
        }
    }
    true
}

/// Sends queued Helm UI actions from client tick (where `send_payload_to_server` is allowed).
pub fn flush_outbox(host: &mut dyn ClientHost) {
    if *lock(&CLOSE_REQUESTED) {
        *lock(&CLOSE_REQUESTED) = false;
        host.mod_screen_close(game::MOD_ID);
    }
    for action in drain_outbox() {
        let _ = host.send_payload_to_server(&game::helm_action_channel(), action.to_payload());
    }
}
