//! Smooth server-driven `skycraft:seat` general entity management for Pilot Seats & flying ships.
//!
//! Because Horizon updates ridden vehicle seats in `remote_ride()` *before* `tick_player_model()`,
//! seating pilots and passengers on a `skycraft:seat` general entity (`update_interval = 1`,
//! `GeneralSavePolicy::NoSave`) keeps the ship mesh, camera, and third-person player model 100%
//! phase-locked with zero visual stutter and puts riders in the clean seated cockpit pose.

use crate::game::lock;
use crate::sim::obb;
use crate::sim::physics::VesselPose;
use crate::sim::vessel::{self, ENTITY_SEAT, PILOT_SEAT_LOCAL_Y};
use crate::world_store::{SeatBinding, SkycraftState};
use mod_api::{EntityMountEvent, EntitySpawn, Flow, LevelRef, ServerHost, SpawnBody, Text};

fn spawn_seat_entity(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: [f64; 3],
    yaw: f32,
) -> Option<mod_api::EntityRef> {
    let mut spec = EntitySpawn::new(SpawnBody::General);
    spec.rotation = Some([yaw, 0.0]);
    let seat = level.spawn_entity(host, ENTITY_SEAT, pos, &spec)?;
    let _ = seat.set_invisible(host, true);
    let _ = seat.set_no_gravity(host, true);
    let _ = seat.set_invulnerable(host, true);
    let _ = seat.set_silent(host, true);
    Some(seat)
}

/// Seats a player in a docked `skycraft:pilot_seat` block in the world.
pub fn seat_player_on_docked_chair(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    player_id: u128,
    block_pos: [i32; 3],
    facing: &str,
) -> bool {
    let Some(player) = host.player(player_id) else {
        return false;
    };
    let Some(level) = player.level(host) else {
        return false;
    };

    // Check if someone else is already seated in this chair.
    let existing: Vec<(u32, u128)> = lock(&state.seat_bindings)
        .iter()
        .filter_map(|(&id, b)| match b {
            SeatBinding::Docked {
                block_pos: bp,
                rider_uuid,
            } if *bp == block_pos => Some((id, *rider_uuid)),
            _ => None,
        })
        .collect();
    for (eid, rider) in existing {
        let alive = host
            .entity(eid)
            .and_then(|e| e.passengers(host))
            .is_some_and(|p| !p.is_empty());
        if alive && rider != player_id {
            let _ = player.tell(host, Text::literal("This Pilot Seat is already occupied."));
            return false;
        }
        lock(&state.seat_bindings).remove(&eid);
        if let Some(e) = host.entity(eid) {
            let _ = e.discard(host);
        }
    }

    // Release any previous seat held by this player first.
    unseat_player(state, host, player_id);

    let pos = [
        f64::from(block_pos[0]) + 0.5,
        f64::from(block_pos[1]) + PILOT_SEAT_LOCAL_Y,
        f64::from(block_pos[2]) + 0.5,
    ];
    let yaw = vessel::facing_to_yaw_deg(facing);
    let Some(seat) = spawn_seat_entity(host, level, pos, yaw) else {
        return false;
    };
    if !player.entity().start_riding(host, seat, true) {
        let _ = seat.discard(host);
        return false;
    }
    lock(&state.seat_bindings).insert(
        seat.id(),
        SeatBinding::Docked {
            block_pos,
            rider_uuid: player_id,
        },
    );
    true
}

/// Seats the ship's pilot in either the nearest `skycraft:pilot_seat` or an automatic
/// invisible seat right behind the Ship Helm console.
pub fn seat_pilot_on_vessel(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    player_id: u128,
    ship_id: &str,
) -> bool {
    let Some(player) = host.player(player_id) else {
        return false;
    };
    let Some(level) = player.level(host) else {
        return false;
    };
    let Some((pose, local_pos, local_yaw)) = lock(&state.vessels).get(ship_id).map(|v| {
        let (lp, ly) = vessel::find_pilot_seat_local(&v.record.blocks);
        (v.record.pose, lp, ly)
    }) else {
        return false;
    };

    unseat_player(state, host, player_id);

    let world_pos = obb::local_to_world(local_pos, pose.pos, pose.yaw_deg);
    let world_yaw = local_yaw + pose.yaw_deg;
    let Some(seat) = spawn_seat_entity(host, level, world_pos, world_yaw) else {
        return false;
    };
    if !player.entity().start_riding(host, seat, true) {
        let _ = seat.discard(host);
        return false;
    }
    let _ = player.hold_up(host);
    let _ = player.entity().reset_fall_distance(host);
    lock(&state.seat_bindings).insert(
        seat.id(),
        SeatBinding::Vessel {
            ship_id: ship_id.to_owned(),
            local_pos,
            local_yaw,
            rider_uuid: player_id,
            is_pilot: true,
        },
    );
    true
}

/// Seats a crew passenger in a specific `skycraft:pilot_seat` block onboard a flying vessel.
pub fn seat_passenger_on_vessel(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    player_id: u128,
    ship_id: &str,
    block_local: [i32; 3],
    facing: &str,
) -> bool {
    let Some(player) = host.player(player_id) else {
        return false;
    };
    let Some(level) = player.level(host) else {
        return false;
    };
    let Some(pose) = lock(&state.vessels).get(ship_id).map(|v| v.record.pose) else {
        return false;
    };

    let local_pos = [
        f64::from(block_local[0]) + 0.5,
        f64::from(block_local[1]) + PILOT_SEAT_LOCAL_Y,
        f64::from(block_local[2]) + 0.5,
    ];
    let local_yaw = vessel::facing_to_yaw_deg(facing);

    // Check if another player already sits in this onboard chair.
    let occupied = lock(&state.seat_bindings).iter().find_map(|(&id, b)| match b {
        SeatBinding::Vessel {
            ship_id: sid,
            local_pos: lp,
            rider_uuid,
            ..
        } if sid == ship_id
            && (lp[0] - local_pos[0]).abs() < 0.25
            && (lp[1] - local_pos[1]).abs() < 0.25
            && (lp[2] - local_pos[2]).abs() < 0.25 =>
        {
            Some((id, *rider_uuid))
        }
        _ => None,
    });
    if let Some((eid, rider)) = occupied {
        let alive = host
            .entity(eid)
            .and_then(|e| e.passengers(host))
            .is_some_and(|p| !p.is_empty());
        if alive && rider != player_id {
            let _ = player.tell(host, Text::literal("This Pilot Seat is already occupied."));
            return false;
        }
        lock(&state.seat_bindings).remove(&eid);
        if let Some(e) = host.entity(eid) {
            let _ = e.discard(host);
        }
    }

    unseat_player(state, host, player_id);

    let world_pos = obb::local_to_world(local_pos, pose.pos, pose.yaw_deg);
    let world_yaw = local_yaw + pose.yaw_deg;
    let Some(seat) = spawn_seat_entity(host, level, world_pos, world_yaw) else {
        return false;
    };
    if !player.entity().start_riding(host, seat, true) {
        let _ = seat.discard(host);
        return false;
    }
    let _ = player.hold_up(host);
    let _ = player.entity().reset_fall_distance(host);
    lock(&state.seat_bindings).insert(
        seat.id(),
        SeatBinding::Vessel {
            ship_id: ship_id.to_owned(),
            local_pos,
            local_yaw,
            rider_uuid: player_id,
            is_pilot: false,
        },
    );
    true
}

/// Cleanly dismounts a player from any `skycraft:seat` they occupy and discards the seat entity.
pub fn unseat_player(state: &SkycraftState, host: &mut dyn ServerHost, player_id: u128) {
    let owned: Vec<u32> = {
        let mut map = lock(&state.seat_bindings);
        let ids: Vec<u32> = map
            .iter()
            .filter_map(|(&id, b)| {
                let rider = match b {
                    SeatBinding::Docked { rider_uuid, .. }
                    | SeatBinding::Vessel { rider_uuid, .. } => *rider_uuid,
                };
                (rider == player_id).then_some(id)
            })
            .collect();
        for id in &ids {
            map.remove(id);
        }
        ids
    };

    if let Some(player) = host.player(player_id)
        && let Some(veh) = player.entity().vehicle(host)
        && owned.contains(&veh.id())
    {
        let _ = player.entity().stop_riding(host);
    }
    for eid in owned {
        if let Some(e) = host.entity(eid) {
            let _ = e.discard(host);
        }
    }
}

/// Transitions any players sitting in docked chairs that were just captured into a launching
/// vessel onto smooth flying vessel seats (without dropping them into mid-air!).
pub fn migrate_docked_seats_on_launch(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    ship_id: &str,
    helm_pos: [i32; 3],
    captured_locals: &std::collections::BTreeMap<[i32; 3], [i32; 3]>,
) {
    let mut to_migrate: Vec<(u32, u128, [i32; 3])> = Vec::new();
    {
        let map = lock(&state.seat_bindings);
        for (&eid, b) in map.iter() {
            if let SeatBinding::Docked {
                block_pos,
                rider_uuid,
            } = b
                && let Some(&local) = captured_locals.get(block_pos)
            {
                to_migrate.push((eid, *rider_uuid, local));
            }
        }
    }
    let _ = helm_pos;
    for (eid, rider_uuid, local) in to_migrate {
        let facing = lock(&state.vessels)
            .get(ship_id)
            .and_then(|v| {
                v.record
                    .blocks
                    .iter()
                    .find(|b| b.local == local)
                    .and_then(|b| b.properties.get("facing").cloned())
            })
            .unwrap_or_else(|| "north".to_owned());
        lock(&state.seat_bindings).remove(&eid);
        if let Some(e) = host.entity(eid) {
            let _ = e.discard(host);
        }
        let _ = seat_passenger_on_vessel(state, host, rider_uuid, ship_id, local, &facing);
    }
}

/// Cleanly dismounts every player seated on a vessel before snap-docking and discards all seats.
pub fn unseat_all_on_vessel(state: &SkycraftState, host: &mut dyn ServerHost, ship_id: &str) {
    let entries: Vec<(u32, u128)> = {
        let mut map = lock(&state.seat_bindings);
        let ids: Vec<(u32, u128)> = map
            .iter()
            .filter_map(|(&id, b)| match b {
                SeatBinding::Vessel {
                    ship_id: sid,
                    rider_uuid,
                    ..
                } if sid == ship_id => Some((id, *rider_uuid)),
                _ => None,
            })
            .collect();
        for (id, _) in &ids {
            map.remove(id);
        }
        ids
    };

    for (eid, rider_uuid) in entries {
        let seat_pos = host.entity(eid).and_then(|e| e.position(host));
        if let Some(player) = host.player(rider_uuid) {
            let _ = player.entity().stop_riding(host);
            if let Some(pos) = seat_pos {
                let _ = player
                    .entity()
                    .teleport_to(host, [pos[0], pos[1] + 0.65, pos[2]], None);
            }
            let _ = player.entity().reset_fall_distance(host);
        }
        if let Some(e) = host.entity(eid) {
            let _ = e.discard(host);
        }
    }
}

/// Advances every `skycraft:seat` bound to `ship_id` on each server tick right after physics
/// steps, keeping all seated captains and crew phase-locked to the ship with zero stutter.
pub fn sync_vessel_seats(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    ship_id: &str,
    pose: &VesselPose,
) {
    let active_pilot = lock(&state.vessels)
        .get(ship_id)
        .and_then(|v| v.pilot_uuid);

    let entries: Vec<(u32, [f64; 3], f32, u128, bool)> = lock(&state.seat_bindings)
        .iter()
        .filter_map(|(&id, b)| match b {
            SeatBinding::Vessel {
                ship_id: sid,
                local_pos,
                local_yaw,
                rider_uuid,
                is_pilot,
            } if sid == ship_id => Some((id, *local_pos, *local_yaw, *rider_uuid, *is_pilot)),
            _ => None,
        })
        .collect();

    let mut to_prune = Vec::new();
    for (eid, local_pos, local_yaw, rider_uuid, is_pilot) in entries {
        if is_pilot && active_pilot != Some(rider_uuid) {
            to_prune.push(eid);
            continue;
        }
        let Some(seat) = host.entity(eid) else {
            to_prune.push(eid);
            continue;
        };
        let has_rider = seat
            .passengers(host)
            .is_some_and(|p| !p.is_empty());
        if !has_rider {
            to_prune.push(eid);
            continue;
        }
        let world_pos = obb::local_to_world(local_pos, pose.pos, pose.yaw_deg);
        let world_yaw = local_yaw + pose.yaw_deg;
        let _ = seat.teleport_to(host, world_pos, Some([world_yaw, 0.0]));
        if let Some(player) = host.player(rider_uuid) {
            let _ = player.hold_up(host);
            let _ = player.entity().reset_fall_distance(host);
        }
    }

    if !to_prune.is_empty() {
        let mut map = lock(&state.seat_bindings);
        for eid in to_prune {
            map.remove(&eid);
            if let Some(e) = host.entity(eid) {
                let _ = e.discard(host);
            }
        }
    }
}

/// Periodic safety sweep discarding any orphaned/empty `skycraft:seat` entities (including
/// any persisted seats reloaded after an unexpected shutdown).
pub fn cleanup_empty_seats(state: &SkycraftState, host: &mut dyn ServerHost, level: LevelRef, sweep_world: bool) {
    let all_ids: Vec<u32> = lock(&state.seat_bindings).keys().copied().collect();
    if !all_ids.is_empty() {
        let mut dead = Vec::new();
        for eid in all_ids {
            let alive = host
                .entity(eid)
                .and_then(|e| e.passengers(host))
                .is_some_and(|p| !p.is_empty());
            if !alive {
                dead.push(eid);
            }
        }
        if !dead.is_empty() {
            let mut map = lock(&state.seat_bindings);
            for eid in dead {
                map.remove(&eid);
                if let Some(e) = host.entity(eid) {
                    let _ = e.discard(host);
                }
            }
        }
    }

    if sweep_world && let Some(entities) = level.all_entities(host) {
        let tracked: std::collections::BTreeSet<u32> =
            lock(&state.seat_bindings).keys().copied().collect();
        for e in entities {
            if !tracked.contains(&e.id())
                && e.kind(host).is_some_and(|k| k.id(host) == ENTITY_SEAT)
                && e.passengers(host).is_none_or(|p| p.is_empty())
            {
                let _ = e.discard(host);
            }
        }
    }
}

/// Server `Hooks::entity_mount` handler:
/// - Prevents accidental sneak-dismount (Left Shift = Descend!) while actively piloting a ship.
/// - Immediately cleans up empty `skycraft:seat` entities when docked or passenger riders stand up.
pub fn on_entity_mount(
    state: &SkycraftState,
    _host: &mut dyn ServerHost,
    event: &mut EntityMountEvent<'_>,
) -> Flow {
    if event.mounting || event.vehicle_kind != ENTITY_SEAT {
        return Flow::Continue;
    }
    let veh_id = event.vehicle;
    let binding = lock(&state.seat_bindings).get(&veh_id).cloned();
    let Some(binding) = binding else {
        return Flow::Continue;
    };

    if let SeatBinding::Vessel {
        ship_id,
        rider_uuid,
        is_pilot: true,
        ..
    } = binding
    {
        let still_piloting = lock(&state.vessels)
            .get(&ship_id)
            .is_some_and(|v| v.pilot_uuid == Some(rider_uuid));
        if still_piloting {
            // Keep the captain locked in the seat while piloting so Descend (Shift) never ejects.
            event.cancelled = true;
            return Flow::Cancel;
        }
    }

    // Rider is legitimately standing up (docked chair, passenger seat, or released helm).
    // Let Horizon complete the dismount stand-up placement first; `cleanup_empty_seats` will
    // discard the empty `skycraft:seat` entity cleanly on the same tick's `level_tick_post`.
    Flow::Continue
}
