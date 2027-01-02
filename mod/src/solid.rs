//! Solid OBB collision & entity carry on flying ships (server mobs + client local player).

use crate::game::{self, lock};
use crate::pilot;
use crate::render;
use crate::sim::obb;
use crate::sim::physics::{self, VesselPose};
use crate::world_store::SkycraftState;
use mod_api::{ClientHost, LevelRef, ServerHost};
use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

/// Server-side `level_tick_post`: carries non-player entities standing on or colliding with ships
/// and holds up grounded/piloting players via `PlayerRef::hold_up` so the server never fall-kicks.
pub fn server_level_tick(state: &SkycraftState, host: &mut dyn ServerHost, level: LevelRef) {
    let now = state.server_tick.load(Ordering::Relaxed);
    let mut hold_players: Vec<u128> = lock(&state.vessels)
        .values()
        .filter_map(|v| v.pilot_uuid)
        .collect();
    {
        let mut gp = lock(&state.grounded_players);
        gp.retain(|_, (_, _, tick)| now.saturating_sub(*tick) <= 10);
        for (&uuid, &(on_ship, _, _)) in gp.iter() {
            if on_ship && !hold_players.contains(&uuid) {
                hold_players.push(uuid);
            }
        }
    }
    for uuid in hold_players {
        if let Some(player) = host.player(uuid) {
            let _ = player.hold_up(host);
            let _ = player.entity().reset_fall_distance(host);
        }
    }

    let vessels: Vec<_> = lock(&state.vessels)
        .values()
        .map(|v| {
            (
                v.record.pose,
                v.record.blocks.clone(),
                v.record.stats.min_local,
                v.record.stats.max_local,
            )
        })
        .collect();
    if vessels.is_empty() {
        return;
    }
    let Some(entities) = level.all_entities(host) else {
        return;
    };

    // Never teleport players or managed `skycraft:seat` entities from the server OBB pass:
    // players ride via `skycraft:seat` / client `local_player_moved`, and seats are positioned
    // directly by `seats::sync_vessel_seats`.
    let mut skip_entity_ids: BTreeSet<u32> = host
        .players()
        .server_players()
        .into_iter()
        .map(|p| p.entity().id())
        .collect();
    skip_entity_ids.extend(lock(&state.seat_bindings).keys().copied());
    skip_entity_ids.extend(lock(&state.rift_portals).keys().copied());

    for entity in entities {
        if skip_entity_ids.contains(&entity.id()) {
            continue;
        }
        let Some(pos) = entity.position(host) else {
            continue;
        };
        let vel = entity.velocity(host).unwrap_or([0.0; 3]);
        for (pose, blocks, min_l, max_l) in &vessels {
            // Fast broad-phase radius reject before exact OBB test.
            let dx = pos[0] - pose.pos[0];
            let dy = pos[1] - pose.pos[1];
            let dz = pos[2] - pose.pos[2];
            let radius = ((max_l[0] - min_l[0])
                .abs()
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

/// Client-side `local_player_moved` (runs AFTER vanilla walking & gravity, BEFORE `sendChanges`
/// and BEFORE `tick_player_model`): advances ship render interpolation on this exact tick so
/// ship, player model, and camera stay 100% phase-locked with zero jitter, keeps pilots attached
/// and rotates camera facing with the ship, and resolves solid OBB collision for walking on deck.
pub fn client_local_player_moved(host: &mut dyn ClientHost) {
    // Advance ship render endpoints right here so `v.render_prev_* -> v.render_*` matches
    // `player.previous_position -> player.position` on the exact same tick!
    render::advance_client_tick();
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

    // 1. Active pilot lock: keep the captain phase-locked to their Helm/Pilot Seat and rotate
    //    the camera smoothly alongside the ship's yaw so they never chase visual alignment.
    let riding_vehicle = player.entity().vehicle(host).is_some();
    if let Some(active_id) = pilot::active_ship()
        && let Some(v) = vessels.iter().find(|v| v.id == active_id)
    {
        // When seated in our `skycraft:seat` entity, Horizon's `remote_ride()` ALREADY updated
        // `previous_position -> player.position` BEFORE `tick_player_model()`, so skipping
        // `move_local_player_by` guarantees 100% stutter-free ship + camera + player model lock!
        let mut reported_pos = pos;
        if !riding_vehicle {
            let local_offset = match pilot::pilot_local_offset() {
                Some(off) => off,
                None => {
                    let raw_local = obb::world_to_local(pos, v.render_pos, v.render_yaw);
                    let in_hull = raw_local[0] >= f64::from(v.min_local[0]) - 2.0
                        && raw_local[0] <= f64::from(v.max_local[0]) + 3.0
                        && raw_local[1] >= f64::from(v.min_local[1]) - 1.0
                        && raw_local[1] <= f64::from(v.max_local[1]) + 4.0
                        && raw_local[2] >= f64::from(v.min_local[2]) - 2.0
                        && raw_local[2] <= f64::from(v.max_local[2]) + 3.0;
                    let chosen = if in_hull {
                        let static_pose = VesselPose {
                            pos: v.render_pos,
                            prev_pos: v.render_pos,
                            yaw_deg: v.render_yaw,
                            prev_yaw_deg: v.render_yaw,
                            ..v.pose
                        };
                        let res = obb::collide_entity_with_vessel(
                            pos,
                            [0.0; 3],
                            0.3,
                            1.8,
                            0.6,
                            &static_pose,
                            &v.blocks,
                        );
                        obb::world_to_local(res.position, v.render_pos, v.render_yaw)
                    } else {
                        [0.5, 1.0, 0.5]
                    };
                    pilot::set_pilot_local_offset(chosen);
                    chosen
                }
            };

            let target = obb::local_to_world(local_offset, v.render_pos, v.render_yaw);
            let delta = [target[0] - pos[0], target[1] - pos[1], target[2] - pos[2]];
            if delta.iter().all(|c| c.is_finite() && c.abs() <= 48.0)
                && (delta[0].abs() > 1e-4 || delta[1].abs() > 1e-4 || delta[2].abs() > 1e-4)
            {
                let _ = host.move_local_player_by(delta);
            }
            host.set_local_player_velocity([0.0, 0.0, 0.0]);
            host.set_local_player_on_ground(true);
            let _ = host.reset_local_fall_distance();
            reported_pos = target;
        }

        // Smoothly rotate camera yaw by the ship's exact tick turn delta; `Hooks::camera_pose`
        // smoothly eases this tick's `dyaw` across `partial in 0..1` at full FPS with zero drag stutter.
        let dyaw = physics::shortest_angle_delta_deg(v.render_prev_yaw, v.render_yaw);
        pilot::set_camera_turn_delta(dyaw);
        if let Some([cur_yaw, cur_pitch]) = host.local_rotation() {
            let new_yaw = cur_yaw + dyaw;
            if dyaw.abs() > 1e-4 {
                let _ = host.set_local_rotation(new_yaw, cur_pitch);
                let _ = host.set_local_rotation_previous(cur_yaw, cur_pitch);
            }
            pilot::set_pilot_body_yaw(cur_yaw, new_yaw);
        }

        let payload = game::encode_client_motion(true, reported_pos);
        let _ = host.send_payload_to_server(&game::client_motion_channel(), payload);
        return;
    }

    // 1b. Seated crew passengers riding a `skycraft:seat` on a flying ship already ride smoothly
    //     via Horizon's `remote_ride()`, so skip OBB walking displacement and just turn smoothly.
    if riding_vehicle {
        for v in &vessels {
            let dx = pos[0] - v.render_pos[0];
            let dy = pos[1] - v.render_pos[1];
            let dz = pos[2] - v.render_pos[2];
            let radius = ((v.max_local[0] - v.min_local[0])
                .abs()
                .max((v.max_local[1] - v.min_local[1]).abs())
                .max((v.max_local[2] - v.min_local[2]).abs()) as f64)
                + 6.0;
            if dx * dx + dy * dy + dz * dz <= radius * radius {
                let dyaw = physics::shortest_angle_delta_deg(v.render_prev_yaw, v.render_yaw);
                if dyaw.abs() > 1e-4
                    && let Some([cur_yaw, cur_pitch]) = host.local_rotation()
                {
                    let _ = host.set_local_rotation(cur_yaw + dyaw, cur_pitch);
                    let _ = host.set_local_rotation_previous(cur_yaw, cur_pitch);
                }
                let payload = game::encode_client_motion(true, pos);
                let _ = host.send_payload_to_server(&game::client_motion_channel(), payload);
                return;
            }
        }
        return;
    }

    // 2. Free-walk OBB deck collision & carry for non-piloting players on/near any flying ship.
    let mut on_ship = false;
    let mut out_pos = pos;
    let mut out_vel = vel;
    let mut touched = false;

    for v in &vessels {
        let dx = pos[0] - v.render_pos[0];
        let dy = pos[1] - v.render_pos[1];
        let dz = pos[2] - v.render_pos[2];
        let radius = ((v.max_local[0] - v.min_local[0])
            .abs()
            .max((v.max_local[1] - v.min_local[1]).abs())
            .max((v.max_local[2] - v.min_local[2]).abs()) as f64)
            + 6.0;
        if dx * dx + dy * dy + dz * dz > radius * radius {
            continue;
        }
        let step_pose = VesselPose {
            pos: v.render_pos,
            prev_pos: v.render_prev_pos,
            yaw_deg: v.render_yaw,
            prev_yaw_deg: v.render_prev_yaw,
            ..v.pose
        };
        let res = obb::collide_entity_with_vessel(pos, vel, 0.3, 1.8, 0.6, &step_pose, &v.blocks);
        if res.touched || res.on_ship_ground {
            touched = true;
            on_ship = res.on_ship_ground;
            out_pos = res.position;
            out_vel = res.velocity;
            break;
        }
    }

    if touched {
        let delta = [
            out_pos[0] - pos[0],
            out_pos[1] - pos[1],
            out_pos[2] - pos[2],
        ];
        if delta.iter().all(|c| c.is_finite() && c.abs() <= 16.0)
            && (delta[0].abs() > 1e-5 || delta[1].abs() > 1e-5 || delta[2].abs() > 1e-5)
        {
            let _ = host.move_local_player_by(delta);
        }
        if on_ship {
            host.set_local_player_on_ground(true);
            if out_vel[1] < 0.0 || vel[1] < 0.0 {
                host.set_local_player_velocity([out_vel[0], out_vel[1].max(0.0), out_vel[2]]);
            }
            let _ = host.reset_local_fall_distance();
        }
    }

    if touched || on_ship {
        let payload = game::encode_client_motion(on_ship, out_pos);
        let _ = host.send_payload_to_server(&game::client_motion_channel(), payload);
    }
}
