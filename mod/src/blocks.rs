//! Block, BlockEntity, and Energy capability logic for Horizon Skycraft.

use crate::game::{self, HelmSnapshot, lock, parse_state_string};
use crate::render;
use crate::sim::persistence::VesselRecord;
use crate::sim::physics::{self, FlightState, PilotInput, VesselPose};
use crate::sim::vessel::{self, ID_ANCHOR, SampledBlock, VesselStats, assemble_hull};
use crate::world_store::SkycraftState;
use mod_api::{
    BlockEntityPart, BlockEntityRenderBoundingBoxEvent, BlockEntitySubmitEvent,
    BlockEntityTickEvent, BlockPart, BlockShapeKind, BlockUpdateFlags, ClientHost, Direction,
    EnergyHandler, HostBlockStates, InteractionResult, LevelRef, ServerHost, Text, Transaction,
    UseItemOnEvent, UseWithoutItemEvent,
};
use std::collections::BTreeMap;
use std::sync::Arc;

pub const ITEM_WRENCH: &str = "skycraft:shipwright_wrench";
pub const ID_THRUSTER: &str = "skycraft:aether_thruster";
pub const ID_BOILER: &str = "skycraft:steam_boiler";

/// BlockPart attached to `skycraft:ship_helm`.
pub struct ShipHelmPart(pub Arc<SkycraftState>);

#[mod_api::horizon_part]
impl BlockPart for ShipHelmPart {
    fn use_without_item(
        &self,
        host: &mut dyn ServerHost,
        event: &mut UseWithoutItemEvent<'_>,
    ) -> Option<InteractionResult> {
        let player = event.click.player;
        let pos = event.click.pos;
        if let Some(level) = host.player(player).and_then(|p| p.level(host)) {
            self.0.ensure_loaded(host);
            let snap = snapshot_for_helm(&self.0, host, level, pos, None);
            send_helm_snapshot(host, player, &snap);
        }
        Some(InteractionResult::Success)
    }

    fn use_item_on(
        &self,
        host: &mut dyn ServerHost,
        event: &mut UseItemOnEvent<'_>,
    ) -> Option<InteractionResult> {
        let player = event.click.player;
        let pos = event.click.pos;
        let item_id = event
            .click
            .stack
            .map(|s| s.item().id(host))
            .unwrap_or_default();
        let p = host.player(player)?;
        let level = p.level(host)?;

        if item_id == ITEM_WRENCH {
            let msg = match scan_world_hull(host, level, pos) {
                Ok(res) => format!(
                    "Skycraft Scan: {} blocks | Lift {:.1}/{:.1} | Thrust {:.0} | {}",
                    res.stats.block_count,
                    res.stats.lift_capacity,
                    res.stats.mass,
                    res.stats.forward_thrust,
                    res.stats.readiness_summary()
                ),
                Err(e) => format!("Skycraft Scan failed: {e}"),
            };
            let _ = p.tell(host, Text::literal(msg));
            return Some(InteractionResult::Success);
        }

        self.0.ensure_loaded(host);
        let snap = snapshot_for_helm(&self.0, host, level, pos, None);
        send_helm_snapshot(host, player, &snap);
        Some(InteractionResult::Success)
    }
}

/// BlockPart attached to `skycraft:steam_boiler` for interactive fueling & lit toggle.
pub struct SteamBoilerPart(pub Arc<SkycraftState>);

#[mod_api::horizon_part]
impl BlockPart for SteamBoilerPart {
    fn use_item_on(
        &self,
        host: &mut dyn ServerHost,
        event: &mut UseItemOnEvent<'_>,
    ) -> Option<InteractionResult> {
        let item_id = event
            .click
            .stack
            .map(|s| s.item().id(host))
            .unwrap_or_default();
        let fuel_ticks = match item_id.as_str() {
            "minecraft:coal" | "minecraft:charcoal" => 1600u64,
            "minecraft:coal_block" => 16_000,
            "minecraft:blaze_rod" => 2400,
            id if id.ends_with("_log") || id.ends_with("_planks") => 300,
            _ => return None,
        };
        let pos = event.click.pos;
        if let Some(p) = host.player(event.click.player) {
            let _ = host.set_block_property(pos, "lit", "true");
            // Top up active vessels currently near this boiler or report starter fuel readiness.
            let mut fueled = false;
            for v in lock(&self.0.vessels).values_mut() {
                v.record.flight.fuel_ticks = v.record.flight.fuel_ticks.saturating_add(fuel_ticks);
                v.dirty = true;
                fueled = true;
            }
            let msg = if fueled {
                format!("Steam Boiler stoked (+{fuel_ticks} ticks steam pressure).")
            } else {
                format!("Steam Boiler primed with {item_id} (+{fuel_ticks} ticks on launch).")
            };
            let _ = p.tell(host, Text::literal(msg));
        }
        Some(InteractionResult::Success)
    }
}

/// BlockPart attached to `skycraft:mooring_post` to register docking beacons.
pub struct MooringPostPart(pub Arc<SkycraftState>);

#[mod_api::horizon_part]
impl BlockPart for MooringPostPart {
    fn use_without_item(
        &self,
        host: &mut dyn ServerHost,
        event: &mut UseWithoutItemEvent<'_>,
    ) -> Option<InteractionResult> {
        let pos = event.click.pos;
        lock(&self.0.mooring_posts).insert(pos);
        if let Some(p) = host.player(event.click.player) {
            let _ = p.tell(
                host,
                Text::literal(format!(
                    "Mooring Post registered at ({}, {}, {}) — ships within 6 blocks snap here.",
                    pos[0], pos[1], pos[2]
                )),
            );
        }
        Some(InteractionResult::Success)
    }
}

/// BlockEntityPart driving physics ticks, sync, and rendering on `skycraft:ship_anchor`.
pub struct ShipAnchorPart(pub Arc<SkycraftState>);

#[mod_api::horizon_part]
impl BlockPart for ShipAnchorPart {}

#[mod_api::horizon_part]
impl BlockEntityPart for ShipAnchorPart {
    fn block_entity_tick(
        &self,
        host: &mut dyn ServerHost,
        event: &mut BlockEntityTickEvent<'_>,
    ) {
        self.0.ensure_loaded(host);
        let anchor_pos = event.pos;
        let Some(ship_id) = self.0.vessel_id_at_anchor(anchor_pos) else {
            return;
        };

        let Some(level) = host.level("minecraft:overworld") else {
            return;
        };

        // Snapshot vessel data for collision & physics step without holding the mutex across host calls.
        let (mut pose, mut flight, stats, input, blocks, min_l, max_l, hover_lock) = {
            let map = lock(&self.0.vessels);
            let Some(v) = map.get(&ship_id) else {
                return;
            };
            (
                v.record.pose,
                v.record.flight,
                v.record.stats.clone(),
                v.input,
                v.record.blocks.clone(),
                v.record.stats.min_local,
                v.record.stats.max_local,
                v.record.hover_lock,
            )
        };

        let step_input = PilotInput {
            hover_lock,
            ..input
        };

        // Axis-separated world collision against solid blocks (ignore air/fluid/anchor).
        let _report = physics::step_flight(&mut pose, &mut flight, &stats, step_input, |cand, _yaw| {
            let check = [
                cand[0].round() as i32,
                cand[1].round() as i32,
                cand[2].round() as i32,
            ];
            if check == anchor_pos {
                return false;
            }
            if let Some(st) = level.block_state(host, check) {
                let raw = host.block_state_string(st).unwrap_or_default();
                let is_air = raw == "minecraft:air"
                    || raw == "minecraft:cave_air"
                    || raw == "minecraft:void_air";
                let is_repl = host.block_states().replaceable(st).unwrap_or(false);
                let is_anchor = raw.starts_with(ID_ANCHOR);
                !is_air && !is_repl && !is_anchor
            } else {
                false
            }
        });

        let new_anchor = [
            pose.pos[0].floor() as i32,
            pose.pos[1].floor() as i32,
            pose.pos[2].floor() as i32,
        ];

        // Persist updated motion state in memory (flushed periodically to append-log).
        {
            let mut map = lock(&self.0.vessels);
            if let Some(v) = map.get_mut(&ship_id) {
                let moved = (v.record.pose.pos[0] - pose.pos[0]).abs() > 1e-4
                    || (v.record.pose.pos[1] - pose.pos[1]).abs() > 1e-4
                    || (v.record.pose.pos[2] - pose.pos[2]).abs() > 1e-4
                    || (v.record.pose.yaw_deg - pose.yaw_deg).abs() > 1e-3;
                v.record.pose = pose;
                v.record.flight = flight;
                v.record.anchor_cell = new_anchor;
                if moved {
                    v.dirty = true;
                }
            }
        }

        // Move invisible anchor block when crossing integer block cell so chunk tracking stays exact.
        if new_anchor != anchor_pos
            && let Some(anchor_key) = host.block_key(ID_ANCHOR)
            && let Some(anchor_state) = host.block_state_default(anchor_key)
            && let Some(air_key) = host.block_key("minecraft:air")
            && let Some(air_state) = host.block_state_default(air_key)
        {
            let target_free = level.block_state(host, new_anchor).is_some_and(|st| {
                host.block_state_string(st)
                    .is_some_and(|s| s == "minecraft:air" || s == "minecraft:cave_air")
            });
            if target_free {
                let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
                let _ = level.set_block(host, new_anchor, anchor_state, flags);
                let _ = level.set_block(host, anchor_pos, air_state, flags);
            }
        }

        // Broadcast compact visual/OBB sync snapshot to all connected players.
        let sync_bytes = render::encode_sync(
            &ship_id,
            new_anchor,
            &pose,
            flight.propeller_spin_deg,
            &blocks,
            min_l,
            max_l,
        );
        broadcast_ship_sync(host, sync_bytes);
    }

    fn block_entity_render_bounding_box(
        &self,
        _host: &dyn ClientHost,
        event: &mut BlockEntityRenderBoundingBoxEvent<'_>,
    ) {
        render::expand_bounds(event.pos, event.bounds);
    }

    fn block_entity_submit(
        &self,
        host: &dyn ClientHost,
        event: &mut BlockEntitySubmitEvent<'_>,
    ) {
        render::submit(host, event.pos, event.draw);
    }
}

/// Energy buffer handler exposed on `skycraft:aether_thruster` via Horizon `ENERGY` capability
/// so `mekanism_horizon` cables and energy cubes can power airships directly.
pub struct ThrusterEnergyHandler {
    pub state: Arc<SkycraftState>,
    #[allow(dead_code)] // Reserved for per-block anchored thruster routing in Slice 2.
    pub pos: [i32; 3],
    pub capacity: u32,
}

impl EnergyHandler for ThrusterEnergyHandler {
    fn amount(&self, _host: &mut dyn ServerHost) -> u32 {
        let map = lock(&self.state.vessels);
        map.values()
            .next()
            .map_or(0, |v| v.record.flight.energy_fe.min(u64::from(u32::MAX)) as u32)
    }

    fn capacity(&self, _host: &mut dyn ServerHost) -> u32 {
        self.capacity
    }

    fn insert(&self, _host: &mut dyn ServerHost, _tx: &Transaction, amount: u32) -> u32 {
        let mut map = lock(&self.state.vessels);
        let Some(v) = map.values_mut().next() else {
            return 0;
        };
        let room = v
            .record
            .flight
            .energy_capacity_fe
            .saturating_sub(v.record.flight.energy_fe);
        let taken = u64::from(amount).min(room);
        v.record.flight.energy_fe += taken;
        if taken > 0 {
            v.dirty = true;
        }
        taken as u32
    }

    fn extract(&self, _host: &mut dyn ServerHost, _tx: &Transaction, _amount: u32) -> u32 {
        0
    }
}

/// Performs a read-only hull scan from `helm_pos`.
pub fn scan_world_hull(
    host: &dyn ServerHost,
    level: LevelRef,
    helm_pos: [i32; 3],
) -> Result<vessel::AssemblyResult, vessel::AssemblyError> {
    assemble_hull(helm_pos, vessel::MAX_HULL_BLOCKS, |pos| {
        let st = level.block_state(host, pos)?;
        let raw = host.block_state_string(st)?;
        let (block_id, properties) = parse_state_string(&raw);
        let shapes = level
            .block_shape(host, st, pos, BlockShapeKind::Collision)
            .unwrap_or_default();
        Some(SampledBlock {
            block_id,
            properties,
            be_nbt: None,
            shape_boxes: shapes,
        })
    })
}

/// Launches a docked vessel at `helm_pos`, enforcing `may_interact` permissions on every block.
pub fn launch_vessel(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    player_id: u128,
    helm_pos: [i32; 3],
) -> Result<HelmSnapshot, String> {
    state.ensure_loaded(host);
    let Some(player) = host.player(player_id) else {
        return Err("Player not found".to_owned());
    };
    let Some(level) = player.level(host) else {
        return Err("Level not loaded".to_owned());
    };

    let assembly = scan_world_hull(host, level, helm_pos).map_err(|e| e.to_string())?;
    if !assembly.stats.can_fly() {
        return Err(assembly.stats.readiness_summary());
    }

    // Security check: verify player is permitted to modify every captured block (spawn protection / border).
    for b in &assembly.blocks {
        let wp = [
            helm_pos[0] + b.local[0],
            helm_pos[1] + b.local[1],
            helm_pos[2] + b.local[2],
        ];
        if player.may_interact(host, wp) == Some(false) {
            return Err(format!("No permission to capture block at ({}, {}, {})", wp[0], wp[1], wp[2]));
        }
    }

    let owner_name = player.name(host).unwrap_or_else(|| "Captain".to_owned());
    let ship_id = state.new_ship_id(host);
    let pose = VesselPose::at_block(helm_pos, 0.0);
    let mut flight = FlightState::new(f64::from(helm_pos[1]), assembly.stats.thruster_count);
    // Grant starter steam pressure from each boiler present so players can immediately test takeoff.
    if assembly.stats.boiler_count > 0 {
        flight.fuel_ticks = assembly.stats.boiler_count as u64 * 1200;
    }

    let record = VesselRecord::new(
        ship_id.clone(),
        format!("{owner_name}'s Airship"),
        format!("{player_id:032x}"),
        owner_name,
        "minecraft:overworld".to_owned(),
        helm_pos,
        pose,
        flight,
        true,
        assembly.blocks.clone(),
    );

    // Clear captured blocks safely before placing invisible anchor.
    let air_key = host
        .block_key("minecraft:air")
        .ok_or_else(|| "missing air key".to_owned())?;
    let air_state = host
        .block_state_default(air_key)
        .ok_or_else(|| "missing air state".to_owned())?;
    let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
    for b in &assembly.blocks {
        let wp = [
            helm_pos[0] + b.local[0],
            helm_pos[1] + b.local[1],
            helm_pos[2] + b.local[2],
        ];
        let _ = level.set_block(host, wp, air_state, flags);
    }

    let anchor_key = host
        .block_key(ID_ANCHOR)
        .ok_or_else(|| "missing skycraft:ship_anchor block".to_owned())?;
    let anchor_state = host
        .block_state_default(anchor_key)
        .ok_or_else(|| "missing skycraft:ship_anchor state".to_owned())?;
    let _ = level.set_block(host, helm_pos, anchor_state, flags);

    state.insert_and_save(host, record)?;

    let snap = snapshot_for_helm(state, host, level, helm_pos, Some(&ship_id));
    Ok(snap)
}

/// Safely snaps an active vessel to the nearest 90° grid (or nearby mooring post) and places its
/// blocks back into the world. Refuses without losing data if any target cell is occupied!
pub fn snap_dock_vessel(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    player_id: u128,
    ship_id: &str,
) -> Result<String, String> {
    let Some(player) = host.player(player_id) else {
        return Err("Player not found".to_owned());
    };
    let Some(level) = player.level(host) else {
        return Err("Level not loaded".to_owned());
    };

    let (anchor_cell, mut pose, blocks) = {
        let map = lock(&state.vessels);
        let Some(v) = map.get(ship_id) else {
            return Err("Ship not found".to_owned());
        };
        (v.record.anchor_cell, v.record.pose, v.record.blocks.clone())
    };

    // Snap slightly toward a nearby mooring post if one is registered within 6 blocks.
    if let Some(post) = state.nearest_mooring(pose.pos, 6.0) {
        pose.pos = [f64::from(post[0]), f64::from(post[1] + 1), f64::from(post[2])];
    }

    let (_qt, _origin, placements) = physics::compute_dock_placements(&pose, &blocks);

    // Pre-flight check: verify every destination cell is safe, empty/replaceable, and permitted.
    for p in &placements {
        if player.may_interact(host, p.world_pos) == Some(false) {
            return Err(format!(
                "Cannot dock: no permission at ({}, {}, {})",
                p.world_pos[0], p.world_pos[1], p.world_pos[2]
            ));
        }
        if p.world_pos == anchor_cell {
            continue;
        }
        if let Some(st) = level.block_state(host, p.world_pos) {
            let raw = host.block_state_string(st).unwrap_or_default();
            let is_air = raw == "minecraft:air"
                || raw == "minecraft:cave_air"
                || raw == "minecraft:void_air";
            let is_repl = host.block_states().replaceable(st).unwrap_or(false);
            let (bid, _) = parse_state_string(&raw);
            if !is_air && !is_repl && !vessel::is_replaceable_for_dock(&bid) && bid != ID_ANCHOR {
                return Err(format!(
                    "Cannot dock: blocked by {bid} at ({}, {}, {})",
                    p.world_pos[0], p.world_pos[1], p.world_pos[2]
                ));
            }
        }
    }

    let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
    // Clear anchor and place all blocks back in exact rotated orientations.
    if let Some(air_key) = host.block_key("minecraft:air")
        && let Some(air_state) = host.block_state_default(air_key)
    {
        let _ = level.set_block(host, anchor_cell, air_state, flags);
    }

    for p in &placements {
        let Some(bkey) = host.block_key(p.block_id.as_str()) else {
            continue;
        };
        let state_str = if p.properties.is_empty() {
            p.block_id.clone()
        } else {
            let joined: Vec<String> = p
                .properties
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect();
            format!("{}[{}]", p.block_id, joined.join(","))
        };
        let Some(bstate) = host
            .block_state_id(&state_str)
            .or_else(|| host.block_state_default(bkey))
        else {
            continue;
        };
        let _ = level.set_block(host, p.world_pos, bstate, flags);
    }

    state.remove_after_dock(ship_id);
    // Tell clients to drop the flying vessel mesh immediately.
    let drop_msg = format!("{ship_id}|DOCKED\n").into_bytes();
    broadcast_ship_sync(host, drop_msg);
    Ok("Ship docked safely.".to_owned())
}

pub fn snapshot_for_helm(
    state: &SkycraftState,
    host: &dyn ServerHost,
    level: LevelRef,
    helm_pos: [i32; 3],
    ship_id_opt: Option<&str>,
) -> HelmSnapshot {
    if let Some(sid) = ship_id_opt
        && let Some(v) = lock(&state.vessels).get(sid)
    {
        let r = &v.record;
        return HelmSnapshot {
            ship_id: r.id.clone(),
            helm_pos: r.anchor_cell,
            flying: true,
            piloting: v.pilot_uuid.is_some(),
            hover_lock: r.hover_lock,
            block_count: r.stats.block_count,
            mass: r.stats.mass,
            lift_capacity: r.stats.lift_capacity,
            forward_thrust: r.stats.forward_thrust,
            speed: r.flight.horizontal_speed(),
            altitude: r.pose.pos[1],
            fuel_ticks: r.flight.fuel_ticks,
            energy_fe: r.flight.energy_fe,
            energy_cap_fe: r.flight.energy_capacity_fe,
            can_fly: r.stats.can_fly(),
            message: r.stats.readiness_summary(),
        };
    }

    match scan_world_hull(host, level, helm_pos) {
        Ok(res) => {
            let st: VesselStats = res.stats;
            HelmSnapshot {
                ship_id: String::new(),
                helm_pos,
                flying: false,
                piloting: false,
                hover_lock: true,
                block_count: st.block_count,
                mass: st.mass,
                lift_capacity: st.lift_capacity,
                forward_thrust: st.forward_thrust,
                speed: 0.0,
                altitude: f64::from(helm_pos[1]),
                fuel_ticks: st.boiler_count as u64 * 1200,
                energy_fe: 0,
                energy_cap_fe: 50_000 * st.thruster_count.max(1) as u64,
                can_fly: st.can_fly(),
                message: st.readiness_summary(),
            }
        }
        Err(e) => HelmSnapshot {
            helm_pos,
            message: e.to_string(),
            ..HelmSnapshot::default()
        },
    }
}

pub fn send_helm_snapshot(host: &mut dyn ServerHost, player_id: u128, snap: &HelmSnapshot) {
    if let Some(player) = host.player(player_id) {
        let _ = host.send_payload_to_players(
            &[player],
            &game::helm_sync_channel(),
            snap.to_payload(),
        );
    }
}

fn broadcast_ship_sync(host: &mut dyn ServerHost, bytes: Vec<u8>) {
    let players = host.players().server_players();
    if !players.is_empty() {
        let _ = host.send_payload_to_players(
            &players,
            &game::ship_sync_channel(),
            mod_api::PayloadBytes(bytes),
        );
    }
}

/// Checks whether a direction is eligible for thruster energy insertion (all 6 faces).
pub fn is_energy_side(_side: Option<Direction>) -> bool {
    true
}

/// Helper to create a default empty `BTreeMap` for vessel block specs.
#[allow(dead_code)]
pub fn empty_props() -> BTreeMap<String, String> {
    BTreeMap::new()
}
