//! Custom `mod_screen_open` Helm Dashboard & in-flight Pilot HUD built on `toolkit::screen_kit`.
//!
//! Two tabs:
//! - `Flight`: buoyancy vs. mass, rocket VTOL TWR, thruster tier, atmosphere regime, FE/fuel,
//!   pressurized cabin seal, Launch / Pilot / Hover / Snap-Dock controls, and quick-fire link bar.
//! - `Controls`: rebindable flight keybinds + 6 Signal Link slots (insert bound item, rebind
//!   trigger key, PULSE/TOG mode, test fire, eject).

use crate::game::{self, HelmAction, HelmSnapshot, lock};
use crate::keybinds::{self, FlightControl};
use crate::pilot;
use crate::render;
use crate::sim::vessel::{MAX_SIGNAL_LINKS, THIN_ATMO_Y, flight_regime};
use crate::toolkit::screen_kit::{self, Button, GaugeBar, Palette, Rect};
use mod_api::{ClientHost, Corner, Corners, DrawContext, ScreenView};
use std::sync::Mutex;

const PANEL_W: f32 = 344.0;
const PANEL_H: f32 = 252.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Flight,
    Controls,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaptureTarget {
    Flight(FlightControl),
    LinkSlot(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UiAction {
    TabFlight,
    TabControls,
    Launch,
    Pilot,
    Hover,
    Dock,
    Close,
    BindFlight(FlightControl),
    ResetBinds,
    InsertLink(u8),
    RemoveLink(u8),
    BindLink(u8),
    ModeLink(u8),
    TriggerLink(u8),
    SetRamp(u8),
}

static CURRENT: Mutex<Option<HelmSnapshot>> = Mutex::new(None);
static OUTBOX: Mutex<Vec<HelmAction>> = Mutex::new(Vec::new());
static CLOSE_REQUESTED: Mutex<bool> = Mutex::new(false);
static ACTIVE_TAB: Mutex<Tab> = Mutex::new(Tab::Flight);
static CAPTURING: Mutex<Option<CaptureTarget>> = Mutex::new(None);

/// Stores the latest snapshot from the server and marks the dashboard open.
pub fn set_snapshot(snap: HelmSnapshot) {
    *lock(&CURRENT) = Some(snap);
}

pub fn is_open() -> bool {
    lock(&CURRENT).is_some()
}

pub fn clear() {
    *lock(&CURRENT) = None;
    *lock(&CAPTURING) = None;
}

pub fn drain_outbox() -> Vec<HelmAction> {
    std::mem::take(&mut *lock(&OUTBOX))
}

fn layout_buttons(panel: Rect, snap: &HelmSnapshot) -> Vec<Button<UiAction>> {
    let tab = *lock(&ACTIVE_TAB);
    let capturing = *lock(&CAPTURING);
    let mut btns = vec![
        Button::new(
            Rect::new(panel.x + panel.w - 134.0, panel.y + 4.0, 48.0, 15.0),
            "Flight",
            true,
            tab == Tab::Flight,
            UiAction::TabFlight,
        ),
        Button::new(
            Rect::new(panel.x + panel.w - 82.0, panel.y + 4.0, 56.0, 15.0),
            "Controls",
            true,
            tab == Tab::Controls,
            UiAction::TabControls,
        ),
        Button::new(
            Rect::new(panel.x + panel.w - 22.0, panel.y + 4.0, 16.0, 15.0),
            "X",
            true,
            false,
            UiAction::Close,
        ),
    ];

    match tab {
        Tab::Flight => {
            let bx = panel.x + 12.0;
            let bw = (panel.w - 30.0) * 0.5;

            // Ramp rate tuning buttons (`1%/s` to `100` instant full-on).
            let cur_ramp = snap.ramp_rate_pct_per_sec.clamp(1, 100);
            let ramp_y = panel.y + 130.0;
            let rb_start = panel.x + panel.w - 156.0;
            btns.push(Button::new(
                Rect::new(rb_start, ramp_y, 28.0, 16.0),
                "-10",
                cur_ramp > 1,
                false,
                UiAction::SetRamp(cur_ramp.saturating_sub(10).max(1)),
            ));
            btns.push(Button::new(
                Rect::new(rb_start + 30.0, ramp_y, 24.0, 16.0),
                "-1",
                cur_ramp > 1,
                false,
                UiAction::SetRamp(cur_ramp.saturating_sub(1).max(1)),
            ));
            btns.push(Button::new(
                Rect::new(rb_start + 56.0, ramp_y, 24.0, 16.0),
                "+1",
                cur_ramp < 100,
                false,
                UiAction::SetRamp(cur_ramp.saturating_add(1).min(100)),
            ));
            btns.push(Button::new(
                Rect::new(rb_start + 82.0, ramp_y, 28.0, 16.0),
                "+10",
                cur_ramp < 100,
                false,
                UiAction::SetRamp(cur_ramp.saturating_add(10).min(100)),
            ));
            btns.push(Button::new(
                Rect::new(rb_start + 112.0, ramp_y, 32.0, 16.0),
                "FULL",
                cur_ramp < 100,
                cur_ramp == 100,
                UiAction::SetRamp(100),
            ));

            let row1_y = panel.y + 168.0;
            let row2_y = panel.y + 190.0;
            let launch_label = if snap.flying { "In Flight" } else { "Launch Ship" };
            let pilot_label = if snap.piloting { "Release Helm" } else { "Take Helm" };
            let hover_label = if snap.hover_lock { "Hover: ON" } else { "Hover: OFF" };

            btns.push(Button::new(
                Rect::new(bx, row1_y, bw, 20.0),
                launch_label,
                !snap.flying && snap.can_fly,
                snap.flying,
                UiAction::Launch,
            ));
            btns.push(Button::new(
                Rect::new(bx + bw + 6.0, row1_y, bw, 20.0),
                pilot_label,
                snap.flying,
                snap.piloting,
                UiAction::Pilot,
            ));
            btns.push(Button::new(
                Rect::new(bx, row2_y, bw, 20.0),
                hover_label,
                snap.flying,
                snap.hover_lock,
                UiAction::Hover,
            ));
            btns.push(Button::new(
                Rect::new(bx + bw + 6.0, row2_y, bw, 20.0),
                "Snap-Dock",
                snap.flying,
                false,
                UiAction::Dock,
            ));

            // Quick-fire buttons for any slotted Signal Links.
            if !snap.signal_links.is_empty() {
                let count = snap.signal_links.len().min(MAX_SIGNAL_LINKS);
                let qgap = 4.0;
                let qw = (panel.w - 24.0 - qgap * (count as f32 - 1.0)) / count as f32;
                let qy = panel.y + 214.0;
                for (i, link) in snap.signal_links.iter().take(MAX_SIGNAL_LINKS).enumerate() {
                    let lbl = format!("[{}]", keybinds::short_key_label(&link.key));
                    btns.push(Button::new(
                        Rect::new(bx + i as f32 * (qw + qgap), qy, qw, 18.0),
                        lbl,
                        true,
                        link.active,
                        UiAction::TriggerLink(link.slot),
                    ));
                }
            }
        }
        Tab::Controls => {
            let binds = keybinds::snapshot();
            let lx = panel.x + 10.0;
            let row_h = 22.0;
            let start_y = panel.y + 42.0;
            for (i, ctrl) in FlightControl::ALL.iter().enumerate() {
                let y = start_y + i as f32 * row_h;
                let is_cap = capturing == Some(CaptureTarget::Flight(*ctrl));
                let key_lbl = if is_cap {
                    "...".to_owned()
                } else {
                    keybinds::short_key_label(binds.get(*ctrl))
                };
                btns.push(Button::new(
                    Rect::new(lx + 68.0, y, 48.0, 18.0),
                    key_lbl,
                    true,
                    is_cap,
                    UiAction::BindFlight(*ctrl),
                ));
            }
            btns.push(Button::new(
                Rect::new(lx, start_y + 7.0 * row_h + 6.0, 116.0, 18.0),
                "Reset Defaults",
                true,
                false,
                UiAction::ResetBinds,
            ));

            // Right column: 6 Signal Link slots.
            let rx = panel.x + 136.0;
            let rw = panel.w - 146.0;
            for slot_idx in 0..MAX_SIGNAL_LINKS {
                let slot = slot_idx as u8;
                let y = start_y + slot_idx as f32 * 28.0;
                if let Some(link) = snap.signal_links.iter().find(|l| l.slot == slot) {
                    let is_cap = capturing == Some(CaptureTarget::LinkSlot(slot));
                    let key_lbl = if is_cap {
                        "...".to_owned()
                    } else {
                        keybinds::short_key_label(&link.key)
                    };
                    btns.push(Button::new(
                        Rect::new(rx + rw - 114.0, y + 2.0, 32.0, 18.0),
                        key_lbl,
                        true,
                        is_cap,
                        UiAction::BindLink(slot),
                    ));
                    btns.push(Button::new(
                        Rect::new(rx + rw - 80.0, y + 2.0, 34.0, 18.0),
                        link.mode.label(),
                        true,
                        link.active,
                        UiAction::ModeLink(slot),
                    ));
                    btns.push(Button::new(
                        Rect::new(rx + rw - 44.0, y + 2.0, 26.0, 18.0),
                        "Go",
                        true,
                        link.active,
                        UiAction::TriggerLink(slot),
                    ));
                    btns.push(Button::new(
                        Rect::new(rx + rw - 16.0, y + 2.0, 16.0, 18.0),
                        "x",
                        true,
                        false,
                        UiAction::RemoveLink(slot),
                    ));
                } else {
                    btns.push(Button::new(
                        Rect::new(rx, y + 2.0, rw, 18.0),
                        format!("+ Insert Link (Slot {})", slot + 1),
                        true,
                        false,
                        UiAction::InsertLink(slot),
                    ));
                }
            }
        }
    }

    btns
}

/// Renders the custom Helm Dashboard over the world.
pub fn render(draw: &mut dyn DrawContext, screen: &ScreenView<'_>) {
    let Some(snap) = lock(&CURRENT).clone() else {
        return;
    };
    let pal = Palette::default();
    let [sx, sy] = draw.size();
    let panel = screen_kit::center_panel(sx, sy, PANEL_W, PANEL_H);
    let tab = *lock(&ACTIVE_TAB);

    // Backdrop + framed brass panel.
    draw.fill([0.0, 0.0, sx, sy], pal.backdrop);
    draw.fill(panel.bounds(), pal.panel_border);
    draw.fill(panel.inset(1.0).bounds(), pal.panel_bg);

    // Header bar.
    let header = Rect::new(panel.x + 1.0, panel.y + 1.0, panel.w - 2.0, 22.0);
    draw.fill(header.bounds(), pal.header_bg);
    let title = if snap.ship_id.is_empty() {
        "Skycraft Helm".to_owned()
    } else {
        format!("Helm • {}", snap.ship_id)
    };
    draw.text(&title, [panel.x + 10.0, panel.y + 8.0], pal.text, true);

    match tab {
        Tab::Flight => render_flight_tab(draw, panel, &snap, &pal),
        Tab::Controls => render_controls_tab(draw, panel, &snap, &pal),
    }

    // Interactive buttons (tabs, close, active tab buttons).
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

    // Footer hint.
    let hint = if lock(&CAPTURING).is_some() {
        "Press any key to bind  •  Esc to cancel"
    } else if tab == Tab::Controls {
        "Shift+Right-Click any block with Signal Link to bind"
    } else {
        "Controls tab: rebind keys & Signal Links  •  Esc close"
    };
    draw.text(hint, [panel.x + 12.0, panel.y + panel.h - 14.0], pal.text_dim, false);
}

fn render_flight_tab(
    draw: &mut dyn DrawContext,
    panel: Rect,
    snap: &HelmSnapshot,
    pal: &Palette,
) {
    let regime = flight_regime(snap.altitude);
    let atmo_pct = (snap.atmo_density * 100.0).round() as i32;
    let tier_str = if snap.max_thruster_tier > 0 {
        format!("T{}", snap.max_thruster_tier)
    } else {
        "NO-T".to_owned()
    };
    let badge = format!("{} {}%  •  {}", regime.label(), atmo_pct, tier_str);
    let badge_color = match regime {
        crate::sim::vessel::FlightRegime::Atmosphere => pal.gauge_ok,
        crate::sim::vessel::FlightRegime::Stratosphere => pal.gauge_warn,
        crate::sim::vessel::FlightRegime::Space => pal.accent,
    };
    draw.text(&badge, [panel.x + 12.0, panel.y + 27.0], badge_color, true);

    // Buoyancy / Rocket TWR gauge.
    let effective_ratio = (snap.lift_capacity / snap.mass.max(1.0)).max(snap.vertical_twr);
    let lift_gauge = GaugeBar::new(
        Rect::new(panel.x + 12.0, panel.y + 50.0, panel.w - 24.0, 11.0),
        "Lift",
        effective_ratio.min(1.0),
        1.0,
        "",
    );
    draw.text(
        &format!(
            "Lift: {:.1}/{:.1}  •  TWR: {:.2}  •  {} blks",
            snap.lift_capacity, snap.mass, snap.vertical_twr, snap.block_count
        ),
        [panel.x + 12.0, panel.y + 39.0],
        pal.text_dim,
        false,
    );
    draw.fill(lift_gauge.rect.bounds(), pal.gauge_bg);
    let lift_color = if snap.can_fly { pal.gauge_ok } else { pal.gauge_danger };
    draw.fill(lift_gauge.fill_rect().bounds(), lift_color);

    // Power / Energy gauge.
    let fe_gauge = GaugeBar::new(
        Rect::new(panel.x + 12.0, panel.y + 79.0, panel.w - 24.0, 11.0),
        "Aether",
        snap.energy_fe as f64,
        snap.energy_cap_fe.max(1) as f64,
        "FE",
    );
    draw.text(
        &format!(
            "FE: {} / {}  •  Fuel: {}t",
            snap.energy_fe, snap.energy_cap_fe, snap.fuel_ticks
        ),
        [panel.x + 12.0, panel.y + 68.0],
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
        [panel.x + 12.0, panel.y + 98.0],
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
            "Cabin: {cabin_text}  •  Caps: {}  •  Gyros: {}  •  Links: {}",
            snap.capacitor_count,
            snap.gyro_count,
            snap.signal_links.len()
        ),
        [panel.x + 12.0, panel.y + 114.0],
        cabin_color,
        false,
    );

    // Ramp rate control label + live spool indicator.
    let ramp_label = if snap.ramp_rate_pct_per_sec >= 100 {
        "Ramp: FULL (instant)".to_owned()
    } else if snap.flying {
        format!(
            "Ramp: {}%/s  ({:.0}%)",
            snap.ramp_rate_pct_per_sec,
            snap.thrust_output * 100.0
        )
    } else {
        format!("Ramp: {}%/s (1-100)", snap.ramp_rate_pct_per_sec)
    };
    draw.text(&ramp_label, [panel.x + 12.0, panel.y + 134.0], pal.text, false);

    // Status line.
    let status_color = if snap.can_fly { pal.gauge_ok } else { pal.gauge_warn };
    draw.text(&snap.message, [panel.x + 12.0, panel.y + 153.0], status_color, false);
}

fn render_controls_tab(
    draw: &mut dyn DrawContext,
    panel: Rect,
    snap: &HelmSnapshot,
    pal: &Palette,
) {
    let lx = panel.x + 10.0;
    let rx = panel.x + 136.0;
    let start_y = panel.y + 42.0;

    draw.text("FLIGHT KEYS", [lx, panel.y + 28.0], pal.accent, true);
    draw.text("SIGNAL LINKS (REDSTONE)", [rx, panel.y + 28.0], pal.accent, true);

    for (i, ctrl) in FlightControl::ALL.iter().enumerate() {
        let y = start_y + i as f32 * 22.0 + 5.0;
        draw.text(ctrl.label(), [lx, y], pal.text, false);
    }

    // Divider line.
    draw.fill([rx - 8.0, panel.y + 28.0, 1.0, panel.h - 48.0], pal.panel_border);

    let rw = panel.w - 146.0;
    for slot_idx in 0..MAX_SIGNAL_LINKS {
        let slot = slot_idx as u8;
        let y = start_y + slot_idx as f32 * 28.0;
        if let Some(link) = snap.signal_links.iter().find(|l| l.slot == slot) {
            draw.fill([rx, y, rw, 22.0], 0xFF1A_2029);
            let max_chars = 14usize;
            let short_lbl: String = link.label.chars().take(max_chars).collect();
            let col = if link.active { pal.gauge_ok } else { pal.text };
            draw.text(&short_lbl, [rx + 3.0, y + 7.0], col, false);
        }
    }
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

    let binds = keybinds::snapshot();
    let spool_pct = (v.thrust_output * 100.0).round() as i32;
    let ramp_tag = if v.ramp_rate_pct_per_sec >= 100 {
        "FULL".to_owned()
    } else {
        format!("{}%/s", v.ramp_rate_pct_per_sec)
    };
    draw.text(
        &format!(
            "Spool {spool_pct}% ({ramp_tag}) • {}t • {}/{}/{}/{}",
            v.fuel_ticks,
            keybinds::short_key_label(&binds.forward),
            keybinds::short_key_label(&binds.backward),
            keybinds::short_key_label(&binds.left),
            keybinds::short_key_label(&binds.right),
        ),
        [x + 6.0, y + 48.0],
        pal.text_dim,
        false,
    );
}

/// Handles key presses inside the Helm Dashboard (for rebinding flight keys and Signal Links).
/// Returns `true` if the key press was consumed (cancels closing on Escape during rebind).
pub fn handle_key(host: &dyn ClientHost, raw_key: &str) -> bool {
    let target = {
        let mut cap = lock(&CAPTURING);
        cap.take()
    };
    let Some(target) = target else {
        if raw_key.eq_ignore_ascii_case("escape") {
            clear();
        }
        return false;
    };

    if raw_key.eq_ignore_ascii_case("escape") {
        // Cancelled rebind without closing the Helm Dashboard.
        return true;
    }

    match target {
        CaptureTarget::Flight(ctrl) => {
            keybinds::set_binding(host, ctrl, raw_key);
        }
        CaptureTarget::LinkSlot(slot) => {
            if let Some(snap) = lock(&CURRENT).as_ref() {
                let norm = keybinds::normalize_key_name(raw_key);
                lock(&OUTBOX).push(HelmAction::BindLinkKey {
                    helm_pos: snap.helm_pos,
                    ship_id: snap.ship_id.clone(),
                    slot,
                    key: norm,
                });
            }
        }
    }
    true
}

/// Handles left-click inside the custom Helm Dashboard. Returns `true` if handled.
pub fn handle_click(host: &dyn ClientHost, screen: &ScreenView<'_>) -> bool {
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
        UiAction::TabFlight => {
            *lock(&ACTIVE_TAB) = Tab::Flight;
            *lock(&CAPTURING) = None;
        }
        UiAction::TabControls => {
            *lock(&ACTIVE_TAB) = Tab::Controls;
            *lock(&CAPTURING) = None;
        }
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
        UiAction::BindFlight(ctrl) => {
            *lock(&CAPTURING) = Some(CaptureTarget::Flight(ctrl));
        }
        UiAction::ResetBinds => {
            keybinds::reset_defaults(host);
            *lock(&CAPTURING) = None;
        }
        UiAction::InsertLink(slot) => lock(&OUTBOX).push(HelmAction::InsertLink {
            helm_pos: snap.helm_pos,
            ship_id: snap.ship_id,
            slot,
        }),
        UiAction::RemoveLink(slot) => lock(&OUTBOX).push(HelmAction::RemoveLink {
            helm_pos: snap.helm_pos,
            ship_id: snap.ship_id,
            slot,
        }),
        UiAction::BindLink(slot) => {
            *lock(&CAPTURING) = Some(CaptureTarget::LinkSlot(slot));
        }
        UiAction::ModeLink(slot) => lock(&OUTBOX).push(HelmAction::ToggleLinkMode {
            helm_pos: snap.helm_pos,
            ship_id: snap.ship_id,
            slot,
        }),
        UiAction::TriggerLink(slot) => lock(&OUTBOX).push(HelmAction::TriggerLink {
            helm_pos: snap.helm_pos,
            ship_id: snap.ship_id,
            slot,
        }),
        UiAction::SetRamp(pct) => {
            let clamped = pct.clamp(1, 100);
            if let Some(cur) = lock(&CURRENT).as_mut() {
                cur.ramp_rate_pct_per_sec = clamped;
            }
            lock(&OUTBOX).push(HelmAction::SetRampRate {
                helm_pos: snap.helm_pos,
                ship_id: snap.ship_id,
                pct_per_sec: clamped,
            });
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
