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

/// Client-side `player_tick_pre`: physically moves the local player smoothly across moving and
/// rotating ship decks via `ClientHost::move_local_player_by`, resets local fall distance, and
/// sends a compact grounding notification so the server never fall-kicks them.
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
    let vel = player.entity().velocity(host).unwrap_or([0.0; 3]);
    let mut on_ship = false;
    let mut out_pos = pos;
    let mut touched = false;

    for v in &vessels {
        // Broad-phase radius reject before exact OBB sweep.
        let dx = pos[0] - v.pose.pos[0];
        let dy = pos[1] - v.pose.pos[1];
        let dz = pos[2] - v.pose.pos[2];
        let radius = ((v.max_local[0] - v.min_local[0]).abs()
            .max((v.max_local[1] - v.min_local[1]).abs())
            .max((v.max_local[2] - v.min_local[2]).abs()) as f64)
            + 6.0;
        if dx * dx + dy * dy + dz * dz > radius * radius {
            continue;
        }
        let res = obb::collide_entity_with_vessel(pos, vel, 0.3, 1.8, 0.6, &v.pose, &v.blocks);
        if res.touched {
            touched = true;
            on_ship = res.on_ship_ground;
            out_pos = res.position;
            break;
        }
    }

    if touched {
        let delta = [
            out_pos[0] - pos[0],
            out_pos[1] - pos[1],
            out_pos[2] - pos[2],
        ];
        if delta.iter().all(|c| c.is_finite() && c.abs() <= 16.0) {
            let _ = host.move_local_player_by(delta);
        }
        if on_ship {
            let _ = host.reset_local_fall_distance();
        }
    }

    if touched || on_ship {
        let payload = game::encode_client_motion(on_ship, out_pos);
        let _ = host.send_payload_to_server(&game::client_motion_channel(), payload);
    }
}
