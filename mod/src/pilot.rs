//! Client-side helm input capture (`movement_input_v2`) and ship steering sync.

use crate::game::{self, lock};
use crate::sim::physics::PilotInput;
use mod_api::{ClientHost, MovementInputV2Event};
use std::sync::Mutex;

#[derive(Clone, Debug, Default)]
struct PilotClient {
    ship_id: Option<String>,
    hover_lock: bool,
    pending: PilotInput,
    last_sent: Option<PilotInput>,
    keepalive: u32,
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
});

pub fn set_piloting(ship_id: Option<String>, hover_lock: bool) {
    let mut s = lock(&STATE);
    s.ship_id = ship_id;
    s.hover_lock = hover_lock;
    s.pending = PilotInput {
        throttle: 0,
        yaw: 0,
        climb: 0,
        hover_lock,
    };
    s.last_sent = None;
    s.keepalive = 0;
}

pub fn active_ship() -> Option<String> {
    lock(&STATE).ship_id.clone()
}

/// Captures movement keys on the client when piloting an airship and holds the pilot steady.
pub fn on_movement_input(event: &mut MovementInputV2Event) {
    let mut s = lock(&STATE);
    if s.ship_id.is_none() {
        return;
    }
    let throttle = (i8::from(event.forward_key) - i8::from(event.backward_key)).clamp(-1, 1);
    let yaw = (i8::from(event.right_key) - i8::from(event.left_key)).clamp(-1, 1);
    let climb = (i8::from(event.jump) - i8::from(event.sneak)).clamp(-1, 1);
    s.pending = PilotInput {
        throttle,
        yaw,
        climb,
        hover_lock: s.hover_lock,
    };
    event.forward = 0.0;
    event.strafe = 0.0;
    event.jump = false;
    event.sneak = false;
}

/// Sends changed or periodic keepalive pilot inputs to the server from `client_tick_post`.
pub fn flush(host: &mut dyn ClientHost) {
    let payload = {
        let mut s = lock(&STATE);
        let Some(ship_id) = s.ship_id.clone() else {
            return;
        };
        s.keepalive += 1;
        if s.last_sent == Some(s.pending) && s.keepalive < 10 {
            return;
        }
        s.last_sent = Some(s.pending);
        s.keepalive = 0;
        game::encode_pilot_input(&ship_id, s.pending)
    };
    let _ = host.send_payload_to_server(&game::pilot_input_channel(), payload);
}
