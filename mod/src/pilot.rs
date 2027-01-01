//! Client-side helm input capture using rebindable controls + Signal Link key triggers.

use crate::game::{self, HelmAction, lock};
use crate::keybinds;
use crate::render;
use crate::sim::physics::PilotInput;
use mod_api::{CameraType, ClientHost, InputKeyEvent, KeyAction, MovementInputV2Event};
use std::sync::Mutex;

#[derive(Clone, Debug, Default)]
struct PilotClient {
    ship_id: Option<String>,
    hover_lock: bool,
    pending: PilotInput,
    last_sent: Option<PilotInput>,
    keepalive: u32,
    /// `(slot, normalized_key)` pairs synced from the active vessel's Helm.
    link_keys: Vec<(u8, String)>,
    pending_actions: Vec<HelmAction>,
    /// Player's ship-local standing offset captured when taking the Helm so they stay attached.
    pilot_local: Option<[f64; 3]>,
    /// Camera perspective saved before automatically zooming out for flight.
    saved_camera: Option<CameraType>,
    /// Pending camera mode change applied on the client tick.
    pending_camera: Option<CameraType>,
    /// `(prev_yaw, cur_yaw)` applied to the pilot's body model after `tick_player_model` so
    /// the player's torso stays steadily aligned instead of twisting toward ship velocity.
    pilot_body_yaw: Option<(f32, f32)>,
}

static STATE: Mutex<PilotClient> = Mutex::new(PilotClient {
    ship_id: None,
    hover_lock: true,
    pending: PilotInput {
        throttle: 0,
        yaw: 0,
        climb: 0,
        hover_lock: true,
    },
    last_sent: None,
    keepalive: 0,
    link_keys: Vec::new(),
    pending_actions: Vec::new(),
    pilot_local: None,
    saved_camera: None,
    pending_camera: None,
    pilot_body_yaw: None,
});

pub fn set_piloting(ship_id: Option<String>, hover_lock: bool) {
    let mut s = lock(&STATE);
    let changed = s.ship_id != ship_id;
    let was_piloting = s.ship_id.is_some();
    let now_piloting = ship_id.is_some();
    s.ship_id = ship_id;
    s.hover_lock = hover_lock;
    if changed {
        s.pilot_local = None;
        s.pilot_body_yaw = None;
        if !was_piloting && now_piloting {
            s.pending_camera = Some(CameraType::ThirdPersonBack);
        } else if was_piloting && !now_piloting {
            s.pending_camera = s.saved_camera.take().or(Some(CameraType::FirstPerson));
        }
    }
    s.pending = PilotInput {
        throttle: 0,
        yaw: 0,
        climb: 0,
        hover_lock,
    };
    s.last_sent = None;
    s.keepalive = 0;
}

/// Applies any pending camera transition immediately on `ClientHost` (saving the prior view).
pub fn apply_camera_transition(host: &dyn ClientHost) {
    let mut s = lock(&STATE);
    let Some(target) = s.pending_camera.take() else {
        return;
    };
    if s.ship_id.is_some() && s.saved_camera.is_none() {
        s.saved_camera = Some(host.camera_type());
    }
    host.set_camera_type(target);
}

/// Computes the zoomed-out third-person flying camera distance while piloting, scaled to the
/// ship's bounding box so the entire craft stays comfortably framed in view.
pub fn desired_camera_distance() -> Option<f32> {
    let ship_id = lock(&STATE).ship_id.clone()?;
    let v = render::find(&ship_id)?;
    let sx = (v.max_local[0] - v.min_local[0] + 1).max(1) as f32;
    let sy = (v.max_local[1] - v.min_local[1] + 1).max(1) as f32;
    let sz = (v.max_local[2] - v.min_local[2] + 1).max(1) as f32;
    let radius = 0.5 * (sx * sx + sy * sy + sz * sz).sqrt();
    Some((radius * 1.6 + 6.5).clamp(11.0, 42.0))
}

pub fn pilot_local_offset() -> Option<[f64; 3]> {
    lock(&STATE).pilot_local
}

pub fn set_pilot_local_offset(offset: [f64; 3]) {
    lock(&STATE).pilot_local = Some(offset);
}

pub fn set_pilot_body_yaw(prev_yaw: f32, cur_yaw: f32) {
    lock(&STATE).pilot_body_yaw = Some((prev_yaw, cur_yaw));
}

pub fn set_link_keys(links: Vec<(u8, String)>) {
    lock(&STATE).link_keys = links;
}

pub fn active_ship() -> Option<String> {
    lock(&STATE).ship_id.clone()
}

/// Suppresses vanilla walk/jump/sneak movement while piloting so the player stays glued to the helm.
pub fn on_movement_input(event: &mut MovementInputV2Event) {
    if lock(&STATE).ship_id.is_none() {
        return;
    }
    event.forward = 0.0;
    event.strafe = 0.0;
    event.jump = false;
    event.sneak = false;
}

/// Handles one-shot key presses (`hover_toggle` and bound Signal Link triggers) while piloting.
pub fn on_input_key(host: &dyn ClientHost, event: &InputKeyEvent<'_>) {
    if event.action != KeyAction::Press || host.mod_screen().is_some() {
        return;
    }
    let pressed = keybinds::normalize_key_name(event.key);
    let binds = keybinds::snapshot();
    let mut s = lock(&STATE);
    let Some(ship_id) = s.ship_id.clone() else {
        return;
    };

    if pressed == binds.hover_toggle {
        s.pending_actions.push(HelmAction::ToggleHover {
            ship_id: ship_id.clone(),
        });
    }
    let matched_slots: Vec<u8> = s
        .link_keys
        .iter()
        .filter(|(_, k)| *k == pressed)
        .map(|(slot, _)| *slot)
        .collect();
    for slot in matched_slots {
        s.pending_actions.push(HelmAction::TriggerLink {
            helm_pos: [0; 3],
            ship_id: ship_id.clone(),
            slot,
        });
    }
}

/// Polls rebindable flight controls via `ClientHost::is_key_down` and sends steering + trigger actions.
pub fn flush(host: &mut dyn ClientHost) {
    apply_camera_transition(host);
    if let Some((prev_yaw, cur_yaw)) = lock(&STATE).pilot_body_yaw.take() {
        let _ = host.set_local_body_yaw(cur_yaw);
        let _ = host.set_local_body_yaw_previous(prev_yaw);
    }
    keybinds::ensure_loaded(host);
    let binds = keybinds::snapshot();
    let fwd = host.is_key_down(&binds.forward);
    let back = host.is_key_down(&binds.backward);
    let left = host.is_key_down(&binds.left);
    let right = host.is_key_down(&binds.right);
    let climb = host.is_key_down(&binds.climb);
    let descend = host.is_key_down(&binds.descend);

    let (input_payload, actions) = {
        let mut s = lock(&STATE);
        let actions = std::mem::take(&mut s.pending_actions);
        let Some(ship_id) = s.ship_id.clone() else {
            return;
        };
        s.pending = PilotInput {
            throttle: (i8::from(fwd) - i8::from(back)).clamp(-1, 1),
            yaw: (i8::from(right) - i8::from(left)).clamp(-1, 1),
            climb: (i8::from(climb) - i8::from(descend)).clamp(-1, 1),
            hover_lock: s.hover_lock,
        };
        s.keepalive += 1;
        let send_input = if s.last_sent != Some(s.pending) || s.keepalive >= 10 {
            s.last_sent = Some(s.pending);
            s.keepalive = 0;
            Some(game::encode_pilot_input(&ship_id, s.pending))
        } else {
            None
        };
        (send_input, actions)
    };

    if let Some(payload) = input_payload {
        let _ = host.send_payload_to_server(&game::pilot_input_channel(), payload);
    }
    for act in actions {
        let _ = host.send_payload_to_server(&game::helm_action_channel(), act.to_payload());
    }
}
