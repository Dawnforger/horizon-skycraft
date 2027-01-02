//! Block, BlockEntity, and Energy capability logic for Horizon Skycraft.

use crate::game::{self, HelmSnapshot, lock, parse_state_string};
use crate::render;
use crate::sim::persistence::VesselRecord;
use crate::sim::physics::{self, FlightState, PilotInput, VesselPose};
use crate::sim::vessel::{
    self, CAPACITOR_FE, ID_ANCHOR, ID_CAPACITOR, ID_HELM, ID_ION_THRUSTER, ID_PILOT_SEAT,
    ID_PLASMA_THRUSTER, ID_PORTAL_GEN, ID_PROPELLER, PORTAL_GEN_FE, SampledBlock, THRUSTER_FE,
    VesselStats, assemble_hull,
};
use crate::world_store::SkycraftState;
use mod_api::{
    BlockEntityPart, BlockEntityRenderBoundingBoxEvent, BlockEntitySubmitEvent,
    BlockEntityTickEvent, BlockEntityTicksEvent, BlockEntityViewDistanceEvent, BlockPart,
    BlockShapeKind, BlockState, BlockUpdateFlags, ClientHost, Direction, EnergyHandler, Host,
    HostBlockStates, InteractionResult, ItemPart, LevelHost, LevelRef, ServerHost,
    StateForPlacementEvent, Tag, Text, TooltipEvent, Transaction, UseItemOnEvent,
    UseWithoutItemEvent,
};
use std::collections::BTreeMap;
use std::sync::Arc;

pub const ITEM_WRENCH: &str = "skycraft:shipwright_wrench";
pub const ID_THRUSTER: &str = "skycraft:aether_thruster";
pub const ID_BOILER: &str = "skycraft:steam_boiler";

fn hand_charge_gain(item_id: &str) -> Option<u64> {
    match item_id {
        "minecraft:redstone" => Some(10_000),
        "minecraft:redstone_block" => Some(90_000),
        "minecraft:amethyst_shard" => Some(25_000),
        "minecraft:amethyst_block" => Some(100_000),
        "minecraft:glowstone_dust" => Some(15_000),
        _ => None,
    }
}

fn hand_fuel_gain(item_id: &str) -> Option<u64> {
    match item_id {
        "minecraft:coal" | "minecraft:charcoal" => Some(1600),
        "minecraft:coal_block" => Some(16_000),
        "minecraft:blaze_rod" => Some(2400),
        id if id.ends_with("_log") || id.ends_with("_planks") => Some(300),
        _ => None,
    }
}

/// Converts a Horizon `Direction` to its lowercase `facing` blockstate property value.
pub fn direction_to_facing(dir: Direction) -> &'static str {
    match dir {
        Direction::North => "north",
        Direction::East => "east",
        Direction::South => "south",
        Direction::West => "west",
        Direction::Up => "up",
        Direction::Down => "down",
    }
}

fn friendly_block_name(block_id: &str) -> &'static str {
    match block_id {
        ID_HELM => "Ship Helm",
        ID_PILOT_SEAT => "Pilot Seat",
        ID_PORTAL_GEN => "Portal Generator",
        ID_BOILER => "Steam Boiler",
        ID_PROPELLER => "Ship Propeller",
        ID_THRUSTER => "Aether Thruster",
        ID_ION_THRUSTER => "Ion Thruster",
        ID_PLASMA_THRUSTER => "Plasma Thruster",
        _ => "Block",
    }
}

fn six_way_placement_state(
    level: &dyn LevelHost,
    event: &StateForPlacementEvent,
) -> Option<Option<BlockState>> {
    let facing = if event.context.sneaking {
        vessel::six_way_facing_from_look(event.context.yaw, event.context.pitch)
    } else {
        direction_to_facing(event.context.face)
    };
    Some(Some(level.state_with_property(event.state, "facing", facing)?))
}

fn horizontal_placement_state(
    level: &dyn LevelHost,
    event: &StateForPlacementEvent,
) -> Option<Option<BlockState>> {
    let facing = vessel::horizontal_facing_from_yaw(event.context.yaw);
    Some(Some(level.state_with_property(event.state, "facing", facing)?))
}

/// Handles a main-hand right-click with `skycraft:shipwright_wrench` on any directional Skycraft block.
///
/// - Right-click `skycraft:ship_helm` (not sneaking): dry-run hull scan.
/// - Shift+Right-click `skycraft:ship_helm`: rotate 4-way facing.
/// - Right-click any other directional Skycraft block: cycle facing forward (`Shift` reverses).
pub fn try_wrench_click(
    host: &mut dyn ServerHost,
    player_id: u128,
    pos: [i32; 3],
) -> bool {
    let Some(player) = host.player(player_id) else {
        return false;
    };
    let Some(level) = player.level(host) else {
        return false;
    };
    let Some(st) = level.block_state(host, pos) else {
        return false;
    };
    let Some(raw) = host.block_state_string(st) else {
        return false;
    };
    let (block_id, mut props) = parse_state_string(&raw);
    let Some(kind) = vessel::directional_block_kind(&block_id) else {
        return false;
    };
    let sneaking = player.entity().is_shift_key_down(host) == Some(true);

    // Non-sneaking click on the Ship Helm keeps the classic dry-run hull diagnostic scan.
    if block_id == ID_HELM && !sneaking {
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
        let _ = player.tell(host, Text::literal(msg));
        return true;
    }

    if player.may_interact(host, pos) == Some(false) {
        let _ = player.tell(host, Text::literal("No permission to rotate block here."));
        return true;
    }

    let current_facing = props.get("facing").map(String::as_str).unwrap_or("north");
    // For the Helm, sneaking is the rotate modifier itself, so always rotate forward.
    let reverse = sneaking && block_id != ID_HELM;
    let next_facing = vessel::next_wrench_facing(current_facing, kind, reverse);
    props.insert("facing".to_owned(), next_facing.to_owned());

    let joined: Vec<String> = props.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let state_str = format!("{block_id}[{}]", joined.join(","));
    let Some(next_state) = host.block_state_id(&state_str) else {
        return false;
    };
    let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
    let _ = level.set_block(host, pos, next_state, flags);

    let name = friendly_block_name(&block_id);
    let note = if vessel::thruster_spec(&block_id).is_some() {
        if next_facing == "down" {
            " (VTOL lift)"
        } else {
            " (horizontal thrust)"
        }
    } else {
        ""
    };
    let _ = player.tell(host, Text::literal(format!("{name} -> {next_facing}{note}")));
    true
}

/// ItemPart attached to `skycraft:shipwright_wrench` for clear usage tooltips.
pub struct ShipwrightWrenchItemPart;

#[mod_api::horizon_part]
impl ItemPart for ShipwrightWrenchItemPart {
    fn tooltip(&self, _host: &dyn ClientHost, event: &mut TooltipEvent<'_>) {
        event.lines.push((
            Text::literal("Right-Click: Rotate directional ship blocks"),
            0xFF5CE1E6,
        ));
        event.lines.push((
            Text::literal("Shift+Right-Click: Reverse rotate (or rotate Helm)"),
            0xFFB8C4D4,
        ));
        event.lines.push((
            Text::literal("Right-Click Ship Helm: Dry-run hull scan"),
            0xFFE3BD62,
        ));
    }
}

/// BlockPart attached to `skycraft:ship_propeller` for 6-way directional placement.
pub struct ShipPropellerPart;

#[mod_api::horizon_part]
impl BlockPart for ShipPropellerPart {
    fn state_for_placement(
        &self,
        level: &dyn LevelHost,
        event: &mut StateForPlacementEvent,
    ) -> Option<Option<BlockState>> {
        six_way_placement_state(level, event)
    }
}

/// BlockPart attached to `skycraft:pilot_seat`: faces in the captain's look direction on placement
/// (so placing it behind a Ship Helm aims it right at the holo-screen) and seats players on right-click.
pub struct PilotSeatPart(pub Arc<SkycraftState>);

#[mod_api::horizon_part]
impl BlockPart for PilotSeatPart {
    fn state_for_placement(
        &self,
        level: &dyn LevelHost,
        event: &mut StateForPlacementEvent,
    ) -> Option<Option<BlockState>> {
        let facing = vessel::facing_away_from_yaw(event.context.yaw);
        Some(Some(level.state_with_property(event.state, "facing", facing)?))
    }

    fn use_without_item(
        &self,
        host: &mut dyn ServerHost,
        event: &mut UseWithoutItemEvent<'_>,
    ) -> Option<InteractionResult> {
        let player_id = event.click.player;
        let pos = event.click.pos;
        let player = host.player(player_id)?;
        let level = player.level(host)?;
        let facing = level
            .block_state(host, pos)
            .and_then(|st| host.block_state_string(st))
            .map(|raw| {
                let (_, props) = parse_state_string(&raw);
                props.get("facing").cloned().unwrap_or_else(|| "north".to_owned())
            })
            .unwrap_or_else(|| "north".to_owned());
        let _ = crate::seats::seat_player_on_docked_chair(&self.0, host, player_id, pos, &facing);
        Some(InteractionResult::Success)
    }
}

/// BlockPart + BlockEntityPart attached to `skycraft:portal_generator`:
/// - Horizontal 4-way placement facing the placing player (`Shipwright Wrench` rotates 4-way)
/// - Right-click opens the Dimensional Portal Generator control screen (hand-chargeable with Redstone/Amethyst/Glowstone)
/// - Rising-edge redstone signal triggers a stationary ship-sized dimensional rift right in front of the block!
pub struct PortalGeneratorPart(pub Arc<SkycraftState>);

#[mod_api::horizon_part]
impl BlockPart for PortalGeneratorPart {
    fn state_for_placement(
        &self,
        level: &dyn LevelHost,
        event: &mut StateForPlacementEvent,
    ) -> Option<Option<BlockState>> {
        horizontal_placement_state(level, event)
    }

    fn use_without_item(
        &self,
        host: &mut dyn ServerHost,
        event: &mut UseWithoutItemEvent<'_>,
    ) -> Option<InteractionResult> {
        self.0.ensure_loaded(host);
        crate::portal::send_portal_snapshot(
            &self.0,
            host,
            event.click.player,
            "",
            event.click.pos,
            "",
        );
        Some(InteractionResult::Success)
    }

    fn use_item_on(
        &self,
        host: &mut dyn ServerHost,
        event: &mut UseItemOnEvent<'_>,
    ) -> Option<InteractionResult> {
        let player_id = event.click.player;
        let pos = event.click.pos;
        let item_id = event
            .click
            .stack
            .map(|s| s.item().id(host))
            .unwrap_or_default();
        if let Some(gain) = hand_charge_gain(&item_id) {
            self.0.ensure_loaded(host);
            let added = self.0.add_docked_energy(pos, gain, PORTAL_GEN_FE);
            let cur = self.0.get_docked_energy(pos);
            self.0.save_docked_state();
            if let Some(p) = host.player(player_id) {
                let _ = p.tell(
                    host,
                    Text::literal(format!(
                        "Portal Generator charged: +{added} FE ({cur} / {PORTAL_GEN_FE} FE)"
                    )),
                );
            }
            return Some(InteractionResult::Success);
        }
        self.0.ensure_loaded(host);
        crate::portal::send_portal_snapshot(&self.0, host, player_id, "", pos, "");
        Some(InteractionResult::Success)
    }
}

#[mod_api::horizon_part]
impl BlockEntityPart for PortalGeneratorPart {
    fn block_entity_ticks(&self, _host: &dyn Host, event: &mut BlockEntityTicksEvent<'_>) {
        event.ticks = true;
    }

    fn block_entity_tick(
        &self,
        host: &mut dyn ServerHost,
        event: &mut BlockEntityTickEvent<'_>,
    ) {
        let pos = event.pos;
        let Some(level) = host.levels().list_levels().into_iter().find(|lvl| {
            lvl.block_state(host, pos)
                .and_then(|st| host.block_state_string(st))
                .is_some_and(|s| s.starts_with(ID_PORTAL_GEN))
        }) else {
            return;
        };
        let powered = level
            .best_neighbor_signal(host, pos)
            .is_some_and(|sig| sig > 0);
        let was_powered = {
            let mut prev = lock(&self.0.portal_redstone_prev);
            let old = prev.get(&pos).copied().unwrap_or(false);
            prev.insert(pos, powered);
            old
        };
        if powered && !was_powered {
            self.0.ensure_loaded(host);
            let _ = crate::portal::trigger_docked_portal_generator(
                &self.0,
                host,
                level,
                pos,
                None,
            );
        }
    }
}

/// BlockPart attached to `skycraft:ship_helm`.
pub struct ShipHelmPart(pub Arc<SkycraftState>);

#[mod_api::horizon_part]
impl BlockPart for ShipHelmPart {
    fn state_for_placement(
        &self,
        level: &dyn LevelHost,
        event: &mut StateForPlacementEvent,
    ) -> Option<Option<BlockState>> {
        horizontal_placement_state(level, event)
    }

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

/// BlockPart attached to `skycraft:aether_thruster`, `ion_thruster`, `plasma_thruster`, and
/// `skycraft:aether_capacitor` for placement orientation, charge inspection, and survival
/// hand-charging (in addition to `ENERGY` cable input).
pub struct AetherPowerPart {
    pub state: Arc<SkycraftState>,
    pub capacity: u64,
    pub label: &'static str,
    pub directional_6way: bool,
}

#[mod_api::horizon_part]
impl BlockPart for AetherPowerPart {
    fn state_for_placement(
        &self,
        level: &dyn LevelHost,
        event: &mut StateForPlacementEvent,
    ) -> Option<Option<BlockState>> {
        if !self.directional_6way {
            return None;
        }
        six_way_placement_state(level, event)
    }

    fn use_without_item(
        &self,
        host: &mut dyn ServerHost,
        event: &mut UseWithoutItemEvent<'_>,
    ) -> Option<InteractionResult> {
        self.state.ensure_loaded(host);
        let stored = self.state.get_docked_energy(event.click.pos);
        if let Some(p) = host.player(event.click.player) {
            let _ = p.tell(
                host,
                Text::literal(format!(
                    "{}: {stored} / {} FE (charge with Energy cables, Redstone, or Amethyst)",
                    self.label, self.capacity
                )),
            );
        }
        Some(InteractionResult::Success)
    }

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
        let gain = hand_charge_gain(&item_id)?;
        self.state.ensure_loaded(host);
        let pos = event.click.pos;
        let added = self.state.add_docked_energy(pos, gain, self.capacity);
        let stored = self.state.get_docked_energy(pos);
        self.state.save_docked_state();
        if let Some(p) = host.player(event.click.player) {
            let msg = if added > 0 {
                format!("{}: +{added} FE ({stored} / {} FE)", self.label, self.capacity)
            } else {
                format!("{} is already full ({stored} / {} FE)", self.label, self.capacity)
            };
            let _ = p.tell(host, Text::literal(msg));
        }
        Some(InteractionResult::Success)
    }
}

/// BlockPart attached to `skycraft:steam_boiler` for directional placement, fueling & lit toggle.
pub struct SteamBoilerPart(pub Arc<SkycraftState>);

#[mod_api::horizon_part]
impl BlockPart for SteamBoilerPart {
    fn state_for_placement(
        &self,
        level: &dyn LevelHost,
        event: &mut StateForPlacementEvent,
    ) -> Option<Option<BlockState>> {
        horizontal_placement_state(level, event)
    }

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
        let fuel_ticks = hand_fuel_gain(&item_id)?;
        self.0.ensure_loaded(host);
        let pos = event.click.pos;
        let _ = host.set_block_property(pos, "lit", "true");
        let stored = self.0.add_docked_fuel(pos, fuel_ticks);
        self.0.save_docked_state();

        // Also top up any active vessel hovering within 12 blocks of this boiler.
        let mut topped_active = false;
        for v in lock(&self.0.vessels).values_mut() {
            let dx = v.record.pose.pos[0] - f64::from(pos[0]);
            let dy = v.record.pose.pos[1] - f64::from(pos[1]);
            let dz = v.record.pose.pos[2] - f64::from(pos[2]);
            if dx * dx + dy * dy + dz * dz <= 144.0 {
                v.record.flight.fuel_ticks = v.record.flight.fuel_ticks.saturating_add(fuel_ticks);
                v.dirty = true;
                topped_active = true;
            }
        }
        if let Some(p) = host.player(event.click.player) {
            let msg = if topped_active {
                format!("Steam Boiler stoked (+{fuel_ticks} ticks transferred to nearby ship).")
            } else {
                format!("Steam Boiler stoked (+{fuel_ticks} ticks, stored: {stored}t).")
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
                    "Mooring Post active at ({}, {}, {}) — ships docking within 6 blocks hover 1 block above.",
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
    fn block_entity_ticks(&self, _host: &dyn Host, event: &mut BlockEntityTicksEvent<'_>) {
        event.ticks = true;
    }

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

        // Snapshot vessel data for collision & physics step without holding the mutex across host calls.
        let (dim, mut pose, mut flight, stats, input, blocks, min_l, max_l, hover_lock) = {
            let map = lock(&self.0.vessels);
            let Some(v) = map.get(&ship_id) else {
                return;
            };
            (
                v.record.dimension.clone(),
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

        let Some(level) = host
            .level(&dim)
            .or_else(|| host.level("minecraft:overworld"))
        else {
            return;
        };

        let step_input = PilotInput {
            hover_lock,
            ..input
        };

        // Precompute currently occupied solid cells so a ship that somehow started clipped into
        // terrain can always lift free without getting wedged, while still blocking new collisions.
        let cur_pose = pose;
        let is_solid_world_cell = |host: &dyn ServerHost, check: [i32; 3]| -> bool {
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
        };

        let sample_hull_cells = |origin: [f64; 3], yaw_deg: f32| -> [[i32; 3]; 9] {
            let rad = f64::from(yaw_deg).to_radians();
            let (s, c) = rad.sin_cos();
            let corner = |lx: i32, ly: i32, lz: i32| -> [i32; 3] {
                let rx = f64::from(lx) * c - f64::from(lz) * s;
                let rz = f64::from(lx) * s + f64::from(lz) * c;
                [
                    (origin[0] + rx + 0.5).floor() as i32,
                    (origin[1] + f64::from(ly)).floor() as i32,
                    (origin[2] + rz + 0.5).floor() as i32,
                ]
            };
            [
                [
                    (origin[0] + 0.5).floor() as i32,
                    origin[1].floor() as i32,
                    (origin[2] + 0.5).floor() as i32,
                ],
                corner(min_l[0], min_l[1], min_l[2]),
                corner(max_l[0], min_l[1], min_l[2]),
                corner(min_l[0], min_l[1], max_l[2]),
                corner(max_l[0], min_l[1], max_l[2]),
                corner(min_l[0], max_l[1], min_l[2]),
                corner(max_l[0], max_l[1], min_l[2]),
                corner(min_l[0], max_l[1], max_l[2]),
                corner(max_l[0], max_l[1], max_l[2]),
            ]
        };
        let already_overlapping = sample_hull_cells(cur_pose.pos, cur_pose.yaw_deg);

        // Axis-separated world collision against solid blocks (ignore air/fluid/anchor).
        let _report = physics::step_flight(&mut pose, &mut flight, &stats, step_input, |cand, yaw| {
            for cell in sample_hull_cells(cand, yaw) {
                if already_overlapping.contains(&cell) {
                    continue;
                }
                if is_solid_world_cell(host, cell) {
                    return true;
                }
            }
            false
        });

        // Clamp anchor Y inside world build height while pose.pos[1] flies freely into space.
        let desired_anchor = [
            pose.pos[0].floor() as i32,
            (pose.pos[1].floor() as i32).clamp(-60, 315),
            pose.pos[2].floor() as i32,
        ];

        // Only relocate the invisible anchor block once the vessel moves >= 16 blocks from its
        // current anchor cell (chunk-scale relocation instead of every single block). Moving on
        // every 1-block crossing causes severe client flicker; keeping the anchor still within a
        // 16-block radius while `render::submit` renders at exact `pose - anchor` is rock-solid.
        let far_from_anchor = (desired_anchor[0] - anchor_pos[0]).abs() >= 16
            || (desired_anchor[1] - anchor_pos[1]).abs() >= 16
            || (desired_anchor[2] - anchor_pos[2]).abs() >= 16;

        let mut actual_anchor = anchor_pos;
        if far_from_anchor
            && let Some(anchor_key) = host.block_key(ID_ANCHOR)
            && let Some(anchor_state) = host.block_state_default(anchor_key)
            && let Some(air_key) = host.block_key("minecraft:air")
            && let Some(air_state) = host.block_state_default(air_key)
        {
            let target_free = level.block_state(host, desired_anchor).is_some_and(|st| {
                host.block_state_string(st).is_some_and(|s| {
                    s == "minecraft:air" || s == "minecraft:cave_air" || s == "minecraft:void_air"
                })
            });
            if target_free {
                let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
                if level.set_block(host, desired_anchor, anchor_state, flags) == Ok(true) {
                    let _ = level.set_block(host, anchor_pos, air_state, flags);
                    actual_anchor = desired_anchor;
                }
            }
        }

        // Persist updated motion state in memory (flushed periodically to append-log).
        {
            let mut map = lock(&self.0.vessels);
            if let Some(v) = map.get_mut(&ship_id) {
                let moved = (v.record.pose.pos[0] - pose.pos[0]).abs() > 1e-4
                    || (v.record.pose.pos[1] - pose.pos[1]).abs() > 1e-4
                    || (v.record.pose.pos[2] - pose.pos[2]).abs() > 1e-4
                    || (v.record.pose.yaw_deg - pose.yaw_deg).abs() > 1e-3
                    || v.record.anchor_cell != actual_anchor;
                v.record.pose = pose;
                v.record.flight = flight;
                v.record.anchor_cell = actual_anchor;
                if moved {
                    v.dirty = true;
                }
            }
        }

        // Keep all seated captains and crew phase-locked to the ship on this exact server tick.
        crate::seats::sync_vessel_seats(&self.0, host, &ship_id, &pose);

        // Check whether the vessel has flown through an open dimensional rift portal!
        if crate::portal::check_vessel_portal_transit(&self.0, host, &ship_id) {
            return;
        }

        // Broadcast compact visual/OBB/HUD sync snapshot to all connected players.
        let sync_bytes = render::encode_sync(
            &ship_id,
            actual_anchor,
            &pose,
            &flight,
            hover_lock,
            &stats,
            &blocks,
            min_l,
            max_l,
            step_input.climb,
        );
        broadcast_ship_sync(host, sync_bytes);
    }

    fn block_entity_view_distance(
        &self,
        _host: &dyn ClientHost,
        event: &mut BlockEntityViewDistanceEvent<'_>,
    ) {
        event.distance = event.distance.max(256.0);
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

/// Energy buffer handler exposed on `skycraft:aether_thruster` (50k FE) and
/// `skycraft:aether_capacitor` (250k FE) via Horizon `ENERGY` capability so
/// `mekanism_horizon` cables and energy cubes can charge ships directly.
pub struct ThrusterEnergyHandler {
    pub state: Arc<SkycraftState>,
    pub pos: [i32; 3],
    pub capacity: u32,
}

impl EnergyHandler for ThrusterEnergyHandler {
    fn amount(&self, host: &mut dyn ServerHost) -> u32 {
        self.state.ensure_loaded(host);
        self.state
            .get_docked_energy(self.pos)
            .min(u64::from(self.capacity)) as u32
    }

    fn capacity(&self, _host: &mut dyn ServerHost) -> u32 {
        self.capacity
    }

    fn insert(&self, host: &mut dyn ServerHost, _tx: &Transaction, amount: u32) -> u32 {
        self.state.ensure_loaded(host);
        self.state
            .add_docked_energy(self.pos, u64::from(amount), u64::from(self.capacity)) as u32
    }

    fn extract(&self, _host: &mut dyn ServerHost, _tx: &Transaction, _amount: u32) -> u32 {
        0
    }
}

/// Performs a read-only hull scan from `helm_pos`, capturing BlockEntity SNBT for chests/containers.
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
        let be_nbt = if block_id != ID_ANCHOR {
            host.block_entity(level, pos)
                .and_then(|be| be.data(host))
                .filter(|c| !c.is_empty())
                .map(|c| mod_api::to_snbt(&Tag::Compound(c)).into_bytes())
        } else {
            None
        };
        Some(SampledBlock {
            block_id,
            properties,
            be_nbt,
            shape_boxes: shapes,
        })
    })
}

/// Launches a docked vessel at `helm_pos`, transferring per-block FE/fuel and enforcing `may_interact`.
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
    let mut flight = FlightState::from_stats(f64::from(helm_pos[1]), &assembly.stats);
    flight.ramp_rate_pct_per_sec = state.take_docked_ramp(helm_pos);

    // Transfer stored energy, steam fuel, and Helm Signal Links from docked blocks into FlightState.
    let mut total_fe = 0u64;
    let mut total_fuel = 0u64;
    let mut captured_portal_cfg = None;
    let mut captured_positions = std::collections::BTreeMap::new();
    for b in &assembly.blocks {
        let wp = [
            helm_pos[0] + b.local[0],
            helm_pos[1] + b.local[1],
            helm_pos[2] + b.local[2],
        ];
        captured_positions.insert(wp, b.local);
        if vessel::block_energy_capacity(&b.block_id).is_some() {
            total_fe = total_fe.saturating_add(state.take_docked_energy(wp));
        } else if b.block_id == ID_BOILER {
            total_fuel = total_fuel.saturating_add(state.take_docked_fuel(wp));
        }
        if b.block_id == ID_PORTAL_GEN && captured_portal_cfg.is_none() {
            captured_portal_cfg = lock(&state.docked_portal_cfg).remove(&wp);
        }
    }
    let mut links = state.take_docked_links(helm_pos);
    for l in &mut links {
        l.local_pos = captured_positions.get(&l.target_world).copied();
    }
    if total_fe == 0 && (assembly.stats.capacitor_count > 0 || assembly.stats.vertical_thruster_count > 0) {
        // Starter commissioning charge so freshly built starships can immediately test liftoff.
        total_fe = 25_000 * assembly.stats.capacitor_count.max(1) as u64;
    }
    flight.energy_fe = total_fe.min(flight.energy_capacity_fe);
    flight.fuel_ticks = if total_fuel > 0 {
        total_fuel
    } else {
        assembly.stats.boiler_count as u64 * 1200
    };
    state.save_docked_state();

    let vessel_label = if assembly.stats.is_space_capable() {
        format!("{owner_name}'s Starship")
    } else {
        format!("{owner_name}'s Airship")
    };

    let launch_dim = level
        .dimension()
        .id(host)
        .unwrap_or_else(|| "minecraft:overworld".to_owned());
    let mut record = VesselRecord::new(
        ship_id.clone(),
        vessel_label,
        format!("{player_id:032x}"),
        owner_name,
        launch_dim,
        helm_pos,
        pose,
        flight,
        true,
        assembly.blocks.clone(),
    );
    record.signal_links = links;
    if let Some(pcfg) = captured_portal_cfg {
        lock(&state.vessel_portal_cfg).insert(ship_id.clone(), pcfg);
    }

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

    let sync_bytes = render::encode_sync(
        &ship_id,
        record.anchor_cell,
        &record.pose,
        &record.flight,
        record.hover_lock,
        &record.stats,
        &record.blocks,
        record.stats.min_local,
        record.stats.max_local,
        0,
    );
    state.insert_and_save(host, record)?;
    // Seamlessly carry any crew sitting in docked Pilot Seats onto the newly launched ship.
    crate::seats::migrate_docked_seats_on_launch(state, host, &ship_id, helm_pos, &captured_positions);
    // Broadcast immediately on launch so the client renders the vessel on frame 0 without flicker.
    broadcast_ship_sync(host, sync_bytes);

    let snap = snapshot_for_helm(state, host, level, helm_pos, Some(&ship_id));
    Ok(snap)
}

/// Self-heals any active vessel whose `anchor_cell` desynced from its `skycraft:ship_anchor`
/// block (for example after an older build let `anchor_cell` advance into solid terrain/ice or
/// a chunk edit overwrote the anchor), and re-broadcasts its render sync to clients.
pub fn reconcile_ship_anchors(state: &SkycraftState, host: &mut dyn ServerHost) {
    state.ensure_loaded(host);
    let snapshot: Vec<(String, String, [i32; 3], [f64; 3])> = {
        let map = lock(&state.vessels);
        if map.is_empty() {
            return;
        }
        map.values()
            .map(|v| {
                (
                    v.record.id.clone(),
                    v.record.dimension.clone(),
                    v.record.anchor_cell,
                    v.record.pose.pos,
                )
            })
            .collect()
    };

    for (ship_id, dim, anchor_cell, pos) in snapshot {
        let Some(level) = host
            .level(&dim)
            .or_else(|| host.level("minecraft:overworld"))
        else {
            continue;
        };
        let is_anchor_at = |host: &dyn ServerHost, p: [i32; 3]| -> bool {
            level.block_state(host, p).is_some_and(|st| {
                host.block_state_string(st)
                    .is_some_and(|s| s.starts_with(ID_ANCHOR))
            })
        };
        let is_air_at = |host: &dyn ServerHost, p: [i32; 3]| -> bool {
            level.block_state(host, p).is_some_and(|st| {
                host.block_state_string(st).is_some_and(|s| {
                    s == "minecraft:air" || s == "minecraft:cave_air" || s == "minecraft:void_air"
                })
            })
        };

        if is_anchor_at(host, anchor_cell) {
            continue;
        }
        // Only reconcile if the chunk around the anchor is actually loaded.
        if level.block_state(host, anchor_cell).is_none() {
            continue;
        }

        // 1. Look for an existing stranded `skycraft:ship_anchor` within a small neighborhood.
        let mut recovered: Option<[i32; 3]> = None;
        'search: for dy in -2..=4 {
            for dx in -2..=2 {
                for dz in -2..=2 {
                    let cand = [
                        anchor_cell[0] + dx,
                        (anchor_cell[1] + dy).clamp(-60, 315),
                        anchor_cell[2] + dz,
                    ];
                    if is_anchor_at(host, cand) {
                        recovered = Some(cand);
                        break 'search;
                    }
                }
            }
        }

        // 2. Otherwise place a fresh anchor at the nearest air cell at or above the vessel pose.
        if recovered.is_none()
            && let Some(anchor_key) = host.block_key(ID_ANCHOR)
            && let Some(anchor_state) = host.block_state_default(anchor_key)
        {
            let base = [
                pos[0].floor() as i32,
                (pos[1].floor() as i32).clamp(-60, 315),
                pos[2].floor() as i32,
            ];
            for dy in 0..=8 {
                let cand = [base[0], (base[1] + dy).clamp(-60, 315), base[2]];
                if is_air_at(host, cand) {
                    let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
                    if level.set_block(host, cand, anchor_state, flags) == Ok(true) {
                        recovered = Some(cand);
                        break;
                    }
                }
            }
        }

        let Some(fixed_anchor) = recovered else {
            continue;
        };

        let sync_bytes = {
            let mut map = lock(&state.vessels);
            let Some(v) = map.get_mut(&ship_id) else {
                continue;
            };
            v.record.anchor_cell = fixed_anchor;
            // If the vessel sank below its recovered anchor cell, lift it cleanly back up.
            if v.record.pose.pos[1] < f64::from(fixed_anchor[1]) {
                v.record.pose.pos[1] = f64::from(fixed_anchor[1]);
                v.record.pose.prev_pos[1] = v.record.pose.pos[1];
                v.record.flight.vel[1] = v.record.flight.vel[1].max(0.0);
                v.record.flight.target_altitude = v.record.pose.pos[1];
            }
            v.dirty = true;
            render::encode_sync(
                &v.record.id,
                fixed_anchor,
                &v.record.pose,
                &v.record.flight,
                v.record.hover_lock,
                &v.record.stats,
                &v.record.blocks,
                v.record.stats.min_local,
                v.record.stats.max_local,
                0,
            )
        };
        state.flush_one(&ship_id);
        broadcast_ship_sync(host, sync_bytes);
    }
}

/// Safely snaps an active vessel to the nearest 90° grid (or nearby mooring post), restores
/// container NBT, and writes remaining FE/fuel back into docked blocks.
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

    let (anchor_cell, mut pose, blocks, mut remaining_fe, mut remaining_fuel, mut signal_links, ramp_rate) = {
        let map = lock(&state.vessels);
        let Some(v) = map.get(ship_id) else {
            return Err("Ship not found".to_owned());
        };
        (
            v.record.anchor_cell,
            v.record.pose,
            v.record.blocks.clone(),
            v.record.flight.energy_fe,
            v.record.flight.fuel_ticks,
            v.record.signal_links.clone(),
            v.record.flight.ramp_rate_pct_per_sec,
        )
    };

    // Automatically detect the nearest `skycraft:mooring_post` block within 6 blocks (no manual
    // right-click registration required, persists across restarts). Snap the ship so its lowest
    // Y-level block hovers cleanly with 1 full air block above the Mooring Post.
    let min_local_y = blocks.iter().map(|b| b.local[1]).min().unwrap_or(0);
    let search_center = [
        pose.pos[0].round() as i32,
        (pose.pos[1] + f64::from(min_local_y)).round() as i32,
        pose.pos[2].round() as i32,
    ];
    let nearest_post = find_nearest_mooring_block(host, level, pose.pos, search_center, 6)
        .or_else(|| state.nearest_mooring(pose.pos, 6.0));
    if let Some(post) = nearest_post {
        let origin = physics::mooring_dock_origin(post, min_local_y);
        pose.pos = [
            f64::from(origin[0]),
            f64::from(origin[1]),
            f64::from(origin[2]),
        ];
    }

    let (qt, dock_origin, placements) = physics::compute_dock_placements(&pose, &blocks);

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

    let mut capacitor_positions = Vec::new();
    let mut portal_gen_positions = Vec::new();
    let mut thruster_positions: Vec<([i32; 3], u64)> = Vec::new();
    let mut boiler_positions = Vec::new();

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

        // Restore captured container / block-entity SNBT (chests, barrels, shulkers, furnaces...).
        if let Some(nbt_bytes) = &p.be_nbt
            && let Ok(snbt) = std::str::from_utf8(nbt_bytes)
            && let Ok(Tag::Compound(compound)) = mod_api::parse_snbt(snbt)
            && let Some(be) = host.block_entity(level, p.world_pos)
        {
            let _ = be.replace_data(host, compound);
        }

        if p.block_id == ID_CAPACITOR {
            capacitor_positions.push(p.world_pos);
        } else if p.block_id == ID_PORTAL_GEN {
            portal_gen_positions.push(p.world_pos);
        } else if let Some(spec) = vessel::thruster_spec(&p.block_id) {
            thruster_positions.push((p.world_pos, spec.capacity_fe));
        } else if p.block_id == ID_BOILER {
            boiler_positions.push(p.world_pos);
        }
    }

    // Write remaining FE back into docked capacitors, portal generators, then tiered thrusters.
    for pos in capacitor_positions {
        let share = remaining_fe.min(CAPACITOR_FE);
        state.set_docked_energy(pos, share);
        remaining_fe -= share;
    }
    let saved_portal_cfg = lock(&state.vessel_portal_cfg).remove(ship_id);
    for pos in portal_gen_positions {
        let share = remaining_fe.min(PORTAL_GEN_FE);
        state.set_docked_energy(pos, share);
        remaining_fe -= share;
        if let Some(cfg) = saved_portal_cfg.clone() {
            lock(&state.docked_portal_cfg).insert(pos, cfg);
        }
    }
    for (pos, cap) in thruster_positions {
        let share = remaining_fe.min(cap);
        state.set_docked_energy(pos, share);
        remaining_fe -= share;
    }
    // Distribute remaining fuel evenly across boilers.
    let boiler_count = boiler_positions.len() as u64;
    if boiler_count > 0 && remaining_fuel > 0 {
        let per_boiler = remaining_fuel / boiler_count;
        let rem = remaining_fuel % boiler_count;
        for (idx, pos) in boiler_positions.into_iter().enumerate() {
            let share = per_boiler + u64::from((idx as u64) < rem);
            state.set_docked_fuel(pos, share);
            remaining_fuel = remaining_fuel.saturating_sub(share);
        }
    }
    // Restore Helm Signal Links with rotated world coords for any onboard target blocks.
    if !signal_links.is_empty() {
        for l in &mut signal_links {
            if let Some(lp) = l.local_pos {
                let rot = physics::rotate_local_xz(lp, qt);
                l.target_world = [
                    dock_origin[0] + rot[0],
                    dock_origin[1] + rot[1],
                    dock_origin[2] + rot[2],
                ];
            }
            l.active = false;
        }
        state.set_docked_links(dock_origin, signal_links);
    }
    state.set_docked_ramp(dock_origin, ramp_rate);
    state.save_docked_state();

    // Cleanly stand up any seated captains/crew onto the docked deck before removing the vessel.
    crate::seats::unseat_all_on_vessel(state, host, ship_id);
    state.remove_after_dock(ship_id);
    // Tell clients to drop the flying vessel mesh immediately.
    let drop_msg = format!("{ship_id}|DOCKED\n").into_bytes();
    broadcast_ship_sync(host, drop_msg);
    Ok("Ship docked safely.".to_owned())
}

/// Handles a player right-clicking a block on a flying vessel (via client raycast).
pub fn interact_onboard_block(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    player_id: u128,
    ship_id: &str,
    local_pos: [i32; 3],
) {
    let Some(player) = host.player(player_id) else {
        return;
    };
    let Some(level) = player.level(host) else {
        return;
    };
    let (block_id, block_facing, is_helm_chair, has_pilot) = {
        let map = lock(&state.vessels);
        let Some(v) = map.get(ship_id) else {
            return;
        };
        let Some(blk) = v.record.blocks.iter().find(|b| b.local == local_pos) else {
            return;
        };
        let facing = blk
            .properties
            .get("facing")
            .cloned()
            .unwrap_or_else(|| "north".to_owned());
        let d2 = local_pos[0] * local_pos[0] + local_pos[1] * local_pos[1] + local_pos[2] * local_pos[2];
        (
            blk.block_id.clone(),
            facing,
            blk.block_id == ID_PILOT_SEAT && d2 <= 25,
            v.pilot_uuid.is_some(),
        )
    };

    if block_id == ID_HELM {
        let snap = snapshot_for_helm(state, host, level, [0; 3], Some(ship_id));
        send_helm_snapshot(host, player_id, &snap);
        return;
    }

    if block_id == ID_PORTAL_GEN {
        crate::portal::send_portal_snapshot(state, host, player_id, ship_id, local_pos, "");
        return;
    }

    if block_id == ID_PILOT_SEAT {
        // Right-clicking the bridge Captain's Chair while unpiloted seats you AND takes the Helm!
        // Right-clicking any secondary crew chair (or while someone else pilots) seats you as crew.
        if is_helm_chair && !has_pilot {
            {
                let mut map = lock(&state.vessels);
                if let Some(v) = map.get_mut(ship_id) {
                    v.pilot_uuid = Some(player_id);
                }
            }
            let _ = crate::seats::seat_pilot_on_vessel(state, host, player_id, ship_id);
            let snap = snapshot_for_helm(state, host, level, [0; 3], Some(ship_id));
            send_helm_snapshot(host, player_id, &snap);
        } else {
            let _ = crate::seats::seat_passenger_on_vessel(
                state,
                host,
                player_id,
                ship_id,
                local_pos,
                &block_facing,
            );
        }
        return;
    }

    let held_item = player
        .selected_slot(host)
        .and_then(|slot| {
            player
                .inventory_slots(host)?
                .into_iter()
                .find(|(idx, _)| *idx as usize == slot)
                .map(|(_, s)| s.item().id(host))
        })
        .unwrap_or_default();

    if block_id == ID_BOILER {
        if let Some(gain) = hand_fuel_gain(&held_item) {
            let total = {
                let mut map = lock(&state.vessels);
                if let Some(v) = map.get_mut(ship_id) {
                    v.record.flight.fuel_ticks = v.record.flight.fuel_ticks.saturating_add(gain);
                    v.dirty = true;
                    v.record.flight.fuel_ticks
                } else {
                    0
                }
            };
            let _ = player.tell(
                host,
                Text::literal(format!("Onboard Boiler stoked: +{gain}t (total {total}t).")),
            );
        } else {
            let total = lock(&state.vessels)
                .get(ship_id)
                .map_or(0, |v| v.record.flight.fuel_ticks);
            let _ = player.tell(
                host,
                Text::literal(format!("Onboard Steam Fuel: {total} ticks (right-click with coal/blaze rod).")),
            );
        }
        return;
    }

    if block_id == ID_CAPACITOR
        || block_id == ID_THRUSTER
        || block_id == ID_ION_THRUSTER
        || block_id == ID_PLASMA_THRUSTER
    {
        if let Some(gain) = hand_charge_gain(&held_item) {
            let (added, cur, cap) = {
                let mut map = lock(&state.vessels);
                if let Some(v) = map.get_mut(ship_id) {
                    let room = v
                        .record
                        .flight
                        .energy_capacity_fe
                        .saturating_sub(v.record.flight.energy_fe);
                    let take = gain.min(room);
                    v.record.flight.energy_fe += take;
                    if take > 0 {
                        v.dirty = true;
                    }
                    (take, v.record.flight.energy_fe, v.record.flight.energy_capacity_fe)
                } else {
                    (0, 0, 0)
                }
            };
            let _ = player.tell(
                host,
                Text::literal(format!("Onboard Aether Grid: +{added} FE ({cur} / {cap} FE).")),
            );
        } else {
            let (cur, cap) = lock(&state.vessels)
                .get(ship_id)
                .map_or((0, 0), |v| {
                    (v.record.flight.energy_fe, v.record.flight.energy_capacity_fe)
                });
            let _ = player.tell(
                host,
                Text::literal(format!("Onboard Aether FE: {cur} / {cap} FE (right-click with redstone/amethyst).")),
            );
        }
    }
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
        let alt = r.pose.pos[1];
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
            altitude: alt,
            fuel_ticks: r.flight.fuel_ticks,
            energy_fe: r.flight.energy_fe,
            energy_cap_fe: r.flight.energy_capacity_fe,
            can_fly: r.stats.can_fly(),
            message: r.stats.readiness_summary(),
            vertical_twr: r.stats.vertical_twr,
            atmo_density: vessel::atmosphere_density(alt),
            cabin_sealed: r.stats.cabin_sealed,
            gyro_count: r.stats.gyro_count,
            capacitor_count: r.stats.capacitor_count,
            max_thruster_tier: r.stats.max_thruster_tier,
            signal_links: r.signal_links.clone(),
            ramp_rate_pct_per_sec: r.flight.ramp_rate_pct_per_sec,
            thrust_output: r.flight.thrust_output.max(r.flight.vertical_output),
        };
    }

    match scan_world_hull(host, level, helm_pos) {
        Ok(res) => {
            let st: VesselStats = res.stats;
            let mut docked_fe = 0u64;
            let mut docked_fuel = 0u64;
            for b in &res.blocks {
                let wp = [
                    helm_pos[0] + b.local[0],
                    helm_pos[1] + b.local[1],
                    helm_pos[2] + b.local[2],
                ];
                if vessel::block_energy_capacity(&b.block_id).is_some() {
                    docked_fe = docked_fe.saturating_add(state.get_docked_energy(wp));
                } else if b.block_id == ID_BOILER {
                    docked_fuel = docked_fuel.saturating_add(state.get_docked_fuel(wp));
                }
            }
            let alt = f64::from(helm_pos[1]);
            let cap_fe = if st.energy_capacity_fe > 0 {
                st.energy_capacity_fe
            } else {
                THRUSTER_FE
            };
            let fuel_display = if docked_fuel > 0 {
                docked_fuel
            } else {
                st.boiler_count as u64 * 1200
            };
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
                altitude: alt,
                fuel_ticks: fuel_display,
                energy_fe: docked_fe.min(cap_fe),
                energy_cap_fe: cap_fe,
                can_fly: st.can_fly(),
                message: st.readiness_summary(),
                vertical_twr: st.vertical_twr,
                atmo_density: vessel::atmosphere_density(alt),
                cabin_sealed: st.cabin_sealed,
                gyro_count: st.gyro_count,
                capacitor_count: st.capacitor_count,
                max_thruster_tier: st.max_thruster_tier,
                signal_links: state.get_docked_links(helm_pos),
                ramp_rate_pct_per_sec: state.get_docked_ramp(helm_pos),
                thrust_output: 0.0,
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

/// Scans loaded blocks within `radius` blocks of `search_center` (and `helm_pos`) for the closest
/// `skycraft:mooring_post` block.
fn find_nearest_mooring_block(
    host: &dyn ServerHost,
    level: LevelRef,
    helm_pos: [f64; 3],
    search_center: [i32; 3],
    radius: i32,
) -> Option<[i32; 3]> {
    let max_sq = f64::from(radius * radius);
    let mut best: Option<(f64, [i32; 3])> = None;
    let hx = helm_pos[0].round() as i32;
    let hy = helm_pos[1].round() as i32;
    let hz = helm_pos[2].round() as i32;
    let min_x = search_center[0].min(hx) - radius;
    let max_x = search_center[0].max(hx) + radius;
    let min_y = search_center[1].min(hy) - radius;
    let max_y = search_center[1].max(hy) + radius;
    let min_z = search_center[2].min(hz) - radius;
    let max_z = search_center[2].max(hz) + radius;

    for y in min_y..=max_y {
        for z in min_z..=max_z {
            for x in min_x..=max_x {
                let p = [x, y, z];
                let Some(st) = level.block_state(host, p) else {
                    continue;
                };
                let Some(raw) = host.block_state_string(st) else {
                    continue;
                };
                if !raw.starts_with(vessel::ID_MOORING) {
                    continue;
                }
                let dx_h = f64::from(x) + 0.5 - helm_pos[0];
                let dy_h = f64::from(y) + 0.5 - helm_pos[1];
                let dz_h = f64::from(z) + 0.5 - helm_pos[2];
                let d2_h = dx_h * dx_h + dy_h * dy_h + dz_h * dz_h;

                let dx_b = f64::from(x - search_center[0]);
                let dy_b = f64::from(y - search_center[1]);
                let dz_b = f64::from(z - search_center[2]);
                let d2_b = dx_b * dx_b + dy_b * dy_b + dz_b * dz_b;

                let d2 = d2_h.min(d2_b);
                if d2 <= max_sq && best.is_none_or(|(bd, _)| d2 < bd) {
                    best = Some((d2, p));
                }
            }
        }
    }
    best.map(|(_, p)| p)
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
