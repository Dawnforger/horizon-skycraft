//! Solid OBB collision & entity carry on flying ships (server mobs + client local player).

use crate::game::{self, lock};
use crate::render;
use crate::sim::obb;
use crate::world_store::SkycraftState;
use mod_api::{ClientHost, LevelRef, ServerHost};

/// Server-side `level_tick_post`: carries non-player entities standing on or colliding with ships.
pub fn server_level_tick(state: &SkycraftState, host: &mut dyn ServerHost, level: LevelRef) {
    let vessels: Vec<_> = lock(&state.vessels)
        .values()
        .map(|v| (v.record.pose, v.record.blocks.clone(), v.record.stats.min_local, v.record.stats.max_local))
        .collect();
    if vessels.is_empty() {
        return;
    }
    let Some(entities) = level.all_entities(host) else {
        return;
    };

    for entity in entities {
        let Some(pos) = entity.position(host) else {
            continue;
        };
        let vel = entity.velocity(host).unwrap_or([0.0; 3]);
        for (pose, blocks, min_l, max_l) in &vessels {
            // Fast broad-phase radius reject before exact OBB test.
            let dx = pos[0] - pose.pos[0];
            let dy = pos[1] - pose.pos[1];
            let dz = pos[2] - pose.pos[2];
            let radius = ((max_l[0] - min_l[0]).abs()
                .max((max_l[1] - min_l[1]).abs())
                .max((max_l[2] - min_l[2]).abs()) as f64)
                + 6.0;
            if dx * dx + dy * dy + dz * dz > radius * radius {
                continue;
            }
            let res = obb::collide_entity_with_vessel(pos, vel, 0.35, 1.5, 0.6, pose, blocks);
            if res.touched {
                let _ = entity.teleport_to(host, res.position, None);
                let _ = entity.set_velocity(host, res.velocity);
                if res.on_ship_ground {
                    let _ = entity.reset_fall_distance(host);
                }
                break;
            }
        }
    }
}

/// Client-side `player_tick_post`: carries the local player smoothly across moving/turning decks
/// and sends a compact grounding notification so the server never fall-kicks them.
pub fn client_player_tick(host: &mut dyn ClientHost) {
    let vessels = render::all();
    if vessels.is_empty() {
        return;
    }
    let Some(player) = host.local_player() else {
        return;
    };
    let Some(pos) = player.entity().position(host) else {
        return;
    };
    let vel = [0.0; 3];
    let mut on_ship = false;
    let mut out_pos = pos;
    for v in &vessels {
        let res = obb::collide_entity_with_vessel(pos, vel, 0.3, 1.8, 0.6, &v.pose, &v.blocks);
        if res.on_ship_ground {
            on_ship = true;
            out_pos = res.position;
            break;
        }
    }
    let payload = game::encode_client_motion(on_ship, out_pos);
    let _ = host.send_payload_to_server(&game::client_motion_channel(), payload);
}
