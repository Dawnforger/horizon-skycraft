//! Dimensional Rift Portal entity (`skycraft:rift_portal`), Portal Generator triggers,
//! fly-through detection, safe airspace scanning, and cross-dimension ship + crew transfer!

use crate::game::{self, PortalAction, PortalSnapshot, lock};
use crate::render;
use crate::seats;
use crate::sim::obb;
use crate::sim::physics::VesselPose;
use crate::sim::vessel::{
    self, ID_ANCHOR, ID_PORTAL_GEN, PORTAL_GEN_FE, PORTAL_OPEN_COST_FE,
};
use crate::world_store::{PendingDimensionArrival, PortalGenConfig, SeatBinding, SkycraftState};
use mod_api::{
    BlockEntityDrawContext, BlockUpdateFlags, EntityRenderState, EntityRenderer, EntitySpawn,
    LevelRef, PayloadBytes, ServerHost, SpawnBody, Text,
};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::Ordering;

pub const ENTITY_RIFT_PORTAL: &str = "skycraft:rift_portal";

const SPRITE_CORE: &str = "skycraft:block/rift_event_horizon";
const SPRITE_SWIRL: &str = "skycraft:block/rift_nebula_swirl";
const SPRITE_PLASMA: &str = "skycraft:block/rift_plasma_ring";
const SPRITE_HALO: &str = "skycraft:block/rift_outer_halo";

/// Ticks for a newly opened dimensional rift to tear open to full ship-passage radius.
const OPEN_DURATION_TICKS: u32 = 30;
/// Ticks for a closing rift to collapse cleanly back into a singularity.
const CLOSE_DURATION_TICKS: u32 = 20;
/// Cooldown ticks after emerging from a jump so ships never bounce back through their exit rift.
const POST_JUMP_COOLDOWN_TICKS: u64 = 100;

/// Color/atmosphere preset matching the destination dimension.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PortalTheme {
    /// Full prismatic gold -> magenta -> violet -> cyan nebula + violet-sapphire plasma rim.
    #[default]
    Cosmic,
    /// Blazing crimson-solar-violet rift for The Nether.
    Nether,
    /// Deep electric-violet / sapphire void singularity for The End.
    End,
}

impl PortalTheme {
    pub fn from_name(raw: &str) -> Self {
        match raw.to_ascii_lowercase().as_str() {
            "nether" | "minecraft:the_nether" | "the_nether" => Self::Nether,
            "end" | "minecraft:the_end" | "the_end" => Self::End,
            _ => Self::Cosmic,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Cosmic => "cosmic",
            Self::Nether => "nether",
            Self::End => "end",
        }
    }

    /// `(swirl_tint, plasma_tint, halo_tint)` RGB hex multipliers.
    fn tints(self) -> (u32, u32, u32) {
        match self {
            Self::Cosmic => (0xFFFFFF, 0xFFFFFF, 0xFFFFFF),
            Self::Nether => (0xFF9664, 0xFF7A5C, 0xFF6B4A),
            Self::End => (0xC69CFF, 0xD8B4FF, 0x9AD8FF),
        }
    }
}

/// Server-side tracked dimensional rift entity.
#[derive(Clone, Debug)]
pub struct ActiveRiftPortal {
    pub entity_id: u32,
    pub dimension: String,
    pub center: [f64; 3],
    pub yaw_deg: f32,
    pub radius: f32,
    pub theme: PortalTheme,
    pub target_dimension: String,
    pub custom_xz: Option<[i32; 2]>,
    pub source_ship_id: Option<String>,
    pub source_block_pos: Option<[i32; 3]>,
    /// True for decorative exit rifts spawned behind an arriving ship (never re-triggers transit).
    pub is_exit_only: bool,
    pub age_ticks: u32,
    pub max_lifetime_ticks: u32,
    pub closing: bool,
    pub close_ticks: u32,
}

impl ActiveRiftPortal {
    /// Current animated scale factor in `0.0..=1.0` (smooth cubic tear-open and collapse).
    pub fn scale_factor(&self) -> f32 {
        if self.closing {
            let t = (self.close_ticks as f32 / CLOSE_DURATION_TICKS as f32).clamp(0.0, 1.0);
            let inv = 1.0 - t;
            inv * inv
        } else {
            let t = (self.age_ticks as f32 / OPEN_DURATION_TICKS as f32).clamp(0.0, 1.0);
            let inv = 1.0 - t;
            1.0 - inv * inv * inv
        }
    }
}

/// Client-side render mirror synced from the server via `skycraft:rift_sync`.
#[derive(Clone, Copy, Debug)]
struct ClientRiftMeta {
    radius: f32,
    theme: PortalTheme,
    scale: f32,
    prev_scale: f32,
}

impl Default for ClientRiftMeta {
    fn default() -> Self {
        Self {
            radius: 6.0,
            theme: PortalTheme::Cosmic,
            scale: 1.0,
            prev_scale: 1.0,
        }
    }
}

static CLIENT_RIFTS: Mutex<BTreeMap<u32, ClientRiftMeta>> = Mutex::new(BTreeMap::new());

/// Encodes a compact `skycraft:rift_sync` payload for client renderers.
pub fn encode_rift_upsert(portal: &ActiveRiftPortal) -> Vec<u8> {
    format!(
        "ADD|{}|{:.2}|{}|{:.4}|{}\n",
        portal.entity_id,
        portal.radius,
        portal.theme.code(),
        portal.scale_factor(),
        u8::from(portal.closing),
    )
    .into_bytes()
}

pub fn encode_rift_remove(entity_id: u32) -> Vec<u8> {
    format!("DEL|{entity_id}\n").into_bytes()
}

/// Applies an incoming `skycraft:rift_sync` payload on the client.
pub fn apply_client_sync(bytes: &[u8]) {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return;
    };
    let mut map = lock(&CLIENT_RIFTS);
    for line in text.lines() {
        let mut p = line.split('|');
        match p.next() {
            Some("ADD") => {
                let Some(id) = p.next().and_then(|v| v.parse::<u32>().ok()) else {
                    continue;
                };
                let radius = p
                    .next()
                    .and_then(|v| v.parse::<f32>().ok())
                    .unwrap_or(6.0)
                    .clamp(2.0, 28.0);
                let theme = p.next().map(PortalTheme::from_name).unwrap_or_default();
                let scale = p
                    .next()
                    .and_then(|v| v.parse::<f32>().ok())
                    .unwrap_or(1.0)
                    .clamp(0.0, 1.0);
                let prev_scale = map.get(&id).map_or(scale, |old| old.scale);
                map.insert(
                    id,
                    ClientRiftMeta {
                        radius,
                        theme,
                        scale,
                        prev_scale,
                    },
                );
            }
            Some("DEL") => {
                if let Some(id) = p.next().and_then(|v| v.parse::<u32>().ok()) {
                    map.remove(&id);
                }
            }
            _ => {}
        }
    }
}

fn broadcast_rift_payload(host: &mut dyn ServerHost, bytes: Vec<u8>) {
    let ch = game::rift_sync_channel();
    let players = host.players().server_players();
    if !players.is_empty() {
        let _ = host.send_payload_to_players(&players, &ch, PayloadBytes(bytes));
    }
}

/// Discovers all known dimensions on the server (loaded levels, datapack dimensions, plus
/// Overworld, Nether, and End which Horizon opens lazily on first cross-dimension teleport).
pub fn available_dimensions(host: &dyn ServerHost) -> Vec<String> {
    let levels = host.levels().list_levels();
    let mut dims: Vec<String> = levels
        .iter()
        .filter_map(|lvl| lvl.dimension().id(host))
        .collect();
    for fallback in [
        "minecraft:overworld",
        "minecraft:the_nether",
        "minecraft:the_end",
    ] {
        if !dims.iter().any(|d| d == fallback) {
            dims.push(fallback.to_owned());
        }
    }
    if let Some(first_lvl) = levels.first()
        && let Some(entries) = first_lvl.datapack_entries(host, "minecraft:dimension")
    {
        for id in entries {
            if !dims.iter().any(|d| d == &id) {
                dims.push(id);
            }
        }
    }
    dims
}

/// Returns `true` if `dim` is a valid target dimension (either already loaded, vanilla
/// Overworld/Nether/End, or declared in the world's `minecraft:dimension` datapack registry).
/// Note: Horizon loads unvisited dimensions lazily on `EntityRef::teleport_to_level`, so
/// `host.level(dim)` returning `None` simply means nobody has entered it yet this session!
fn is_valid_target_dimension(host: &dyn ServerHost, dim: &str) -> bool {
    if host.level(dim).is_some() {
        return true;
    }
    if matches!(
        dim,
        "minecraft:overworld" | "minecraft:the_nether" | "minecraft:the_end"
    ) {
        return true;
    }
    available_dimensions(host).iter().any(|d| d == dim)
}

fn pick_default_target(current_dim: &str, available: &[String]) -> String {
    if current_dim != "minecraft:the_nether"
        && available.iter().any(|d| d == "minecraft:the_nether")
    {
        "minecraft:the_nether".to_owned()
    } else if current_dim != "minecraft:overworld" {
        "minecraft:overworld".to_owned()
    } else {
        available
            .iter()
            .find(|d| d.as_str() != current_dim)
            .cloned()
            .unwrap_or_else(|| "minecraft:the_end".to_owned())
    }
}

pub fn get_portal_config(
    state: &SkycraftState,
    ship_id: &str,
    block_pos: [i32; 3],
    current_dim: &str,
    available: &[String],
) -> PortalGenConfig {
    let existing = if !ship_id.is_empty() {
        lock(&state.vessel_portal_cfg).get(ship_id).cloned()
    } else {
        lock(&state.docked_portal_cfg).get(&block_pos).cloned()
    };
    let mut cfg = existing.unwrap_or_else(|| PortalGenConfig {
        target_dimension: pick_default_target(current_dim, available),
        custom_xz: None,
        radius_override: 0,
    });
    if cfg.target_dimension.is_empty() {
        cfg.target_dimension = pick_default_target(current_dim, available);
    }
    cfg
}

pub fn set_portal_config(
    state: &SkycraftState,
    ship_id: &str,
    block_pos: [i32; 3],
    cfg: PortalGenConfig,
) {
    if !ship_id.is_empty() {
        lock(&state.vessel_portal_cfg).insert(ship_id.to_owned(), cfg);
    } else {
        lock(&state.docked_portal_cfg).insert(block_pos, cfg);
    }
}

/// Builds a `PortalSnapshot` for either a docked or onboard `skycraft:portal_generator` and
/// sends it to `player_id` to open/refresh the Portal Generator control screen.
pub fn send_portal_snapshot(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    player_id: u128,
    ship_id: &str,
    block_pos: [i32; 3],
    status_line: &str,
) {
    let Some(player) = host.player(player_id) else {
        return;
    };
    let current_dim = if !ship_id.is_empty() {
        lock(&state.vessels)
            .get(ship_id)
            .map(|v| v.record.dimension.clone())
            .unwrap_or_else(|| "minecraft:overworld".to_owned())
    } else {
        player
            .level(host)
            .and_then(|l| l.dimension().id(host))
            .unwrap_or_else(|| "minecraft:overworld".to_owned())
    };

    let available_dims = available_dimensions(host);
    let cfg = get_portal_config(state, ship_id, block_pos, &current_dim, &available_dims);

    let (energy_fe, energy_cap_fe, auto_radius, active_rift) = if !ship_id.is_empty() {
        let (fe, cap, rad) = lock(&state.vessels)
            .get(ship_id)
            .map(|v| {
                let r = vessel::compute_portal_radius(
                    v.record.stats.min_local,
                    v.record.stats.max_local,
                )
                .round() as u8;
                (v.record.flight.energy_fe, v.record.flight.energy_capacity_fe, r)
            })
            .unwrap_or((0, PORTAL_GEN_FE, 7));
        let has_rift = lock(&state.rift_portals).values().any(|p| {
            !p.closing && !p.is_exit_only && p.source_ship_id.as_deref() == Some(ship_id)
        });
        (fe, cap, rad, has_rift)
    } else {
        let fe = state.get_docked_energy(block_pos);
        let has_rift = lock(&state.rift_portals).values().any(|p| {
            !p.closing && !p.is_exit_only && p.source_block_pos == Some(block_pos)
        });
        (fe, PORTAL_GEN_FE, 7, has_rift)
    };

    let snap = PortalSnapshot {
        ship_id: ship_id.to_owned(),
        block_pos,
        current_dim,
        target_dim: cfg.target_dimension,
        available_dims,
        custom_xz: cfg.custom_xz,
        radius_override: cfg.radius_override,
        auto_radius,
        energy_fe,
        energy_cap_fe,
        active_rift,
        status_line: status_line.to_owned(),
    };
    let _ = host.send_payload_to_players(&[player], &game::portal_ui_sync_channel(), snap.to_payload());
}

/// Handles a `PortalAction` from the client's Portal Generator control screen.
pub fn handle_portal_action(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    player_id: u128,
    action: PortalAction,
) {
    let available = available_dimensions(host);
    let (ship_id, block_pos, status) = match action {
        PortalAction::SetTargetDim {
            ship_id,
            block_pos,
            target_dim,
        } => {
            let cur = current_dim_for(state, host, player_id, &ship_id);
            let mut cfg = get_portal_config(state, &ship_id, block_pos, &cur, &available);
            cfg.target_dimension = target_dim;
            set_portal_config(state, &ship_id, block_pos, cfg);
            (ship_id, block_pos, String::new())
        }
        PortalAction::SetCustomXz {
            ship_id,
            block_pos,
            custom_xz,
        } => {
            let cur = current_dim_for(state, host, player_id, &ship_id);
            let mut cfg = get_portal_config(state, &ship_id, block_pos, &cur, &available);
            cfg.custom_xz = custom_xz;
            set_portal_config(state, &ship_id, block_pos, cfg);
            (ship_id, block_pos, String::new())
        }
        PortalAction::SetRadius {
            ship_id,
            block_pos,
            radius,
        } => {
            let cur = current_dim_for(state, host, player_id, &ship_id);
            let mut cfg = get_portal_config(state, &ship_id, block_pos, &cur, &available);
            cfg.radius_override = if radius == 0 { 0 } else { radius.clamp(4, 24) };
            set_portal_config(state, &ship_id, block_pos, cfg);
            (ship_id, block_pos, String::new())
        }
        PortalAction::ToggleRift { ship_id, block_pos } => {
            let msg = if !ship_id.is_empty() {
                if close_rifts_for_ship(state, &ship_id) > 0 {
                    "Dimensional Rift collapsed.".to_owned()
                } else {
                    match trigger_onboard_portal_generator(state, host, &ship_id, Some(player_id)) {
                        Ok(m) | Err(m) => m,
                    }
                }
            } else if close_rifts_for_block(state, block_pos) > 0 {
                "Dimensional Rift collapsed.".to_owned()
            } else if let Some(level) = host.player(player_id).and_then(|p| p.level(host)) {
                match trigger_docked_portal_generator(state, host, level, block_pos, Some(player_id)) {
                    Ok(m) | Err(m) => m,
                }
            } else {
                "Level unavailable.".to_owned()
            };
            (ship_id, block_pos, msg)
        }
    };
    send_portal_snapshot(state, host, player_id, &ship_id, block_pos, &status);
}

fn current_dim_for(
    state: &SkycraftState,
    host: &dyn ServerHost,
    player_id: u128,
    ship_id: &str,
) -> String {
    if !ship_id.is_empty() {
        lock(&state.vessels)
            .get(ship_id)
            .map(|v| v.record.dimension.clone())
            .unwrap_or_else(|| "minecraft:overworld".to_owned())
    } else {
        host.player(player_id)
            .and_then(|p| p.level(host))
            .and_then(|l| l.dimension().id(host))
            .unwrap_or_else(|| "minecraft:overworld".to_owned())
    }
}

fn close_rifts_for_ship(state: &SkycraftState, ship_id: &str) -> usize {
    let mut map = lock(&state.rift_portals);
    let mut n = 0;
    for p in map.values_mut() {
        if !p.closing && !p.is_exit_only && p.source_ship_id.as_deref() == Some(ship_id) {
            p.closing = true;
            p.close_ticks = 0;
            n += 1;
        }
    }
    n
}

fn close_rifts_for_block(state: &SkycraftState, block_pos: [i32; 3]) -> usize {
    let mut map = lock(&state.rift_portals);
    let mut n = 0;
    for p in map.values_mut() {
        if !p.closing && !p.is_exit_only && p.source_block_pos == Some(block_pos) {
            p.closing = true;
            p.close_ticks = 0;
            n += 1;
        }
    }
    n
}

/// Opens a ship-sized dimensional rift directly in front of a flying vessel's bow!
/// Triggered via Signal Link keybind, redstone pulse, or the Portal Generator UI.
pub fn trigger_onboard_portal_generator(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    ship_id: &str,
    actor_uuid: Option<u128>,
) -> Result<String, String> {
    let available = available_dimensions(host);
    let (dim, pose, bow_yaw, min_l, max_l, energy_fe, has_gen) = {
        let map = lock(&state.vessels);
        let Some(v) = map.get(ship_id) else {
            return Err("Ship not found.".to_owned());
        };
        let has_gen = v.record.blocks.iter().any(|b| b.block_id == ID_PORTAL_GEN);
        (
            v.record.dimension.clone(),
            v.record.pose,
            v.record.stats.bow_yaw_deg,
            v.record.stats.min_local,
            v.record.stats.max_local,
            v.record.flight.energy_fe,
            has_gen,
        )
    };
    if !has_gen {
        return Err("No Portal Generator installed on this ship.".to_owned());
    }
    let cfg = get_portal_config(state, ship_id, [0; 3], &dim, &available);
    if cfg.target_dimension == dim {
        return Err("Target dimension matches current dimension — pick another in Portal Generator.".to_owned());
    }
    if !is_valid_target_dimension(host, &cfg.target_dimension) {
        return Err(format!("Destination dimension `{}` is not available.", cfg.target_dimension));
    }
    if energy_fe < PORTAL_OPEN_COST_FE {
        return Err(format!(
            "Insufficient ship power ({energy_fe} / {PORTAL_OPEN_COST_FE} FE needed)."
        ));
    }
    let Some(level) = host.level(&dim) else {
        return Err("Current dimension level unavailable.".to_owned());
    };

    // Collapse any previous open rift owned by this ship before opening the new one.
    close_rifts_for_ship(state, ship_id);

    // Deduct jump energy from ship's onboard Aether Grid.
    {
        let mut map = lock(&state.vessels);
        if let Some(v) = map.get_mut(ship_id) {
            v.record.flight.energy_fe = v.record.flight.energy_fe.saturating_sub(PORTAL_OPEN_COST_FE);
            v.dirty = true;
        }
    }

    let (center, face_back_yaw, radius) = vessel::compute_bow_portal_spawn(
        pose.pos,
        pose.yaw_deg,
        bow_yaw,
        min_l,
        max_l,
        cfg.radius_override,
    );
    let theme = PortalTheme::from_name(&cfg.target_dimension);
    let Some(eid) = spawn_rift_portal_full(
        state,
        host,
        level,
        &dim,
        center,
        face_back_yaw,
        radius,
        theme,
        cfg.target_dimension.clone(),
        cfg.custom_xz,
        Some(ship_id.to_owned()),
        None,
        false,
        20 * 60, // Open for 60 seconds
    ) else {
        return Err("Could not open dimensional rift ahead of ship.".to_owned());
    };
    let _ = eid;

    let msg = format!(
        "Dimensional Rift opened to {} ({:.0}b wide) ahead — fly straight through!",
        cfg.target_dimension,
        radius * 2.0
    );
    if let Some(uid) = actor_uuid
        && let Some(p) = host.player(uid)
    {
        let _ = p.tell(host, Text::literal(msg.clone()));
    }
    Ok(msg)
}

/// Opens a stationary ship-sized dimensional rift ahead of a docked/world `skycraft:portal_generator`
/// (triggered by redstone signal, Signal Link, or its control UI — great for Starport Stargates!).
pub fn trigger_docked_portal_generator(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    level: LevelRef,
    block_pos: [i32; 3],
    actor_uuid: Option<u128>,
) -> Result<String, String> {
    let dim = level
        .dimension()
        .id(host)
        .unwrap_or_else(|| "minecraft:overworld".to_owned());
    let available = available_dimensions(host);
    let cfg = get_portal_config(state, "", block_pos, &dim, &available);
    if cfg.target_dimension == dim {
        return Err("Target dimension matches current dimension.".to_owned());
    }
    if !is_valid_target_dimension(host, &cfg.target_dimension) {
        return Err(format!("Destination dimension `{}` is unavailable.", cfg.target_dimension));
    }
    let fe = state.get_docked_energy(block_pos);
    if fe < PORTAL_OPEN_COST_FE {
        return Err(format!(
            "Portal Generator needs {PORTAL_OPEN_COST_FE} FE (has {fe} FE — charge with cables or Amethyst/Redstone)."
        ));
    }

    let facing = level
        .block_state(host, block_pos)
        .and_then(|st| host.block_state_string(st))
        .map(|raw| {
            let (_, props) = game::parse_state_string(&raw);
            props.get("facing").cloned().unwrap_or_else(|| "north".to_owned())
        })
        .unwrap_or_else(|| "north".to_owned());

    close_rifts_for_block(state, block_pos);
    state.set_docked_energy(block_pos, fe.saturating_sub(PORTAL_OPEN_COST_FE));
    state.save_docked_state();

    let radius = if cfg.radius_override >= 4 {
        f32::from(cfg.radius_override).clamp(4.0, 24.0)
    } else {
        8.0
    };
    let off = vessel::facing_to_offset_xz(&facing);
    let dist = f64::from(radius) + 6.0;
    let center = [
        f64::from(block_pos[0]) + 0.5 + f64::from(off[0]) * dist,
        f64::from(block_pos[1]) + f64::from(radius) + 1.5,
        f64::from(block_pos[2]) + 0.5 + f64::from(off[1]) * dist,
    ];
    let face_yaw = vessel::facing_to_yaw_deg(vessel::opposite_facing(&facing));
    let theme = PortalTheme::from_name(&cfg.target_dimension);
    let Some(_) = spawn_rift_portal_full(
        state,
        host,
        level,
        &dim,
        center,
        face_yaw,
        radius,
        theme,
        cfg.target_dimension.clone(),
        cfg.custom_xz,
        None,
        Some(block_pos),
        false,
        20 * 60,
    ) else {
        return Err("Could not open rift in front of Portal Generator.".to_owned());
    };

    let msg = format!(
        "Stargate Rift opened to {} ({:.0}b wide)!",
        cfg.target_dimension,
        radius * 2.0
    );
    if let Some(uid) = actor_uuid
        && let Some(p) = host.player(uid)
    {
        let _ = p.tell(host, Text::literal(msg.clone()));
    }
    Ok(msg)
}

/// Spawns a live `skycraft:rift_portal` entity (public convenience wrapper for `/skycraft portal`).
#[allow(clippy::too_many_arguments)]
pub fn spawn_rift_portal(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    level: LevelRef,
    dimension: &str,
    center: [f64; 3],
    yaw_deg: f32,
    radius: f32,
    theme: PortalTheme,
    target_dimension: String,
    lifetime_ticks: u32,
) -> Option<u32> {
    spawn_rift_portal_full(
        state,
        host,
        level,
        dimension,
        center,
        yaw_deg,
        radius,
        theme,
        target_dimension,
        None,
        None,
        None,
        false,
        lifetime_ticks,
    )
}

#[allow(clippy::too_many_arguments)]
fn spawn_rift_portal_full(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    level: LevelRef,
    dimension: &str,
    center: [f64; 3],
    yaw_deg: f32,
    radius: f32,
    theme: PortalTheme,
    target_dimension: String,
    custom_xz: Option<[i32; 2]>,
    source_ship_id: Option<String>,
    source_block_pos: Option<[i32; 3]>,
    is_exit_only: bool,
    lifetime_ticks: u32,
) -> Option<u32> {
    let radius = radius.clamp(2.5, 24.0);
    let diameter = f64::from(radius) * 2.0;
    let feet = [center[0], center[1] - f64::from(radius), center[2]];

    let mut spec = EntitySpawn::new(SpawnBody::General);
    spec.rotation = Some([yaw_deg, 0.0]);
    let entity = level.spawn_entity(host, ENTITY_RIFT_PORTAL, feet, &spec)?;
    let _ = entity.set_no_gravity(host, true);
    let _ = entity.set_invulnerable(host, true);
    let _ = entity.set_silent(host, true);
    let _ = entity.set_dimensions(host, diameter, diameter);

    let eid = entity.id();
    let portal = ActiveRiftPortal {
        entity_id: eid,
        dimension: dimension.to_owned(),
        center,
        yaw_deg,
        radius,
        theme,
        target_dimension,
        custom_xz,
        source_ship_id,
        source_block_pos,
        is_exit_only,
        age_ticks: 0,
        max_lifetime_ticks: lifetime_ticks,
        closing: false,
        close_ticks: 0,
    };
    let payload = encode_rift_upsert(&portal);
    lock(&state.rift_portals).insert(eid, portal);
    broadcast_rift_payload(host, payload);
    Some(eid)
}

/// Begins smoothly collapsing all active dimensional rifts (returns how many were closing).
pub fn close_all_rifts(state: &SkycraftState) -> usize {
    let mut map = lock(&state.rift_portals);
    let mut count = 0;
    for p in map.values_mut() {
        if !p.closing {
            p.closing = true;
            p.close_ticks = 0;
            count += 1;
        }
    }
    count
}

/// Checks whether a flying vessel has flown through any open dimensional rift in its dimension,
/// initiating an atomic safe cross-dimension transfer when it crosses the event horizon!
pub fn check_vessel_portal_transit(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    ship_id: &str,
) -> bool {
    let now = state.server_tick.load(Ordering::Relaxed);
    if lock(&state.vessel_portal_cooldown)
        .get(ship_id)
        .is_some_and(|&until| now < until)
    {
        return false;
    }
    // Skip if already mid-jump awaiting arrival chunks.
    if lock(&state.pending_arrivals)
        .iter()
        .any(|p| p.ship_id == ship_id)
    {
        return false;
    }

    let (dim, pos, min_l, max_l) = {
        let map = lock(&state.vessels);
        let Some(v) = map.get(ship_id) else {
            return false;
        };
        (
            v.record.dimension.clone(),
            v.record.pose.pos,
            v.record.stats.min_local,
            v.record.stats.max_local,
        )
    };
    let ship_center = [
        pos[0] + 0.5 * f64::from(min_l[0] + max_l[0] + 1),
        pos[1] + 0.5 * f64::from(min_l[1] + max_l[1] + 1),
        pos[2] + 0.5 * f64::from(min_l[2] + max_l[2] + 1),
    ];

    let matched = lock(&state.rift_portals).values().find_map(|p| {
        if p.closing || p.is_exit_only || p.dimension != dim || p.scale_factor() < 0.70 {
            return None;
        }
        if p.target_dimension == dim {
            return None;
        }
        let dx = ship_center[0] - p.center[0];
        let dy = ship_center[1] - p.center[1];
        let dz = ship_center[2] - p.center[2];
        let rad = f64::from(p.yaw_deg).to_radians();
        let nx = -rad.sin();
        let nz = rad.cos();
        let plane_dist = (dx * nx + dz * nz).abs();
        let in_plane_sq = (dx * dx + dy * dy + dz * dz) - plane_dist * plane_dist;
        let hit_r = f64::from(p.radius) + 2.5;
        (plane_dist <= 4.5 && in_plane_sq <= hit_r * hit_r).then(|| {
            (
                p.entity_id,
                p.target_dimension.clone(),
                p.custom_xz,
            )
        })
    });

    let Some((portal_eid, target_dim, custom_xz)) = matched else {
        return false;
    };

    begin_dimension_jump(state, host, ship_id, portal_eid, &target_dim, custom_xz)
}

/// Stage 1 of cross-dimension ship transit:
/// Clears the source anchor, collapses the entry rift, teleports pilot & seated crew into the
/// destination dimension, and queues Stage 2 safe-airspace verification as soon as destination
/// chunks load.
fn begin_dimension_jump(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    ship_id: &str,
    portal_eid: u32,
    target_dim: &str,
    custom_xz: Option<[i32; 2]>,
) -> bool {
    if !is_valid_target_dimension(host, target_dim) {
        return false;
    }

    let (src_dim, src_anchor, pose, pilot_uuid, min_l, max_l) = {
        let map = lock(&state.vessels);
        let Some(v) = map.get(ship_id) else {
            return false;
        };
        (
            v.record.dimension.clone(),
            v.record.anchor_cell,
            v.record.pose,
            v.pilot_uuid,
            v.record.stats.min_local,
            v.record.stats.max_local,
        )
    };

    let hint_xz = custom_xz.unwrap_or_else(|| vessel::scaled_target_xz(&src_dim, target_dim, pose.pos));
    let initial_y = default_arrival_y(host, target_dim);

    // 1. Collect seated crew (and their ship-local seat offsets) before unseating in source dim.
    let mut seated_crew: Vec<(u128, [f64; 3], f32, bool)> = Vec::new();
    let mut old_seat_ids: Vec<u32> = Vec::new();
    {
        let mut sbind = lock(&state.seat_bindings);
        for (&eid, b) in sbind.iter() {
            if let SeatBinding::Vessel {
                ship_id: sid,
                local_pos,
                local_yaw,
                rider_uuid,
                is_pilot,
            } = b
                && sid == ship_id
            {
                seated_crew.push((*rider_uuid, *local_pos, *local_yaw, *is_pilot));
                old_seat_ids.push(eid);
            }
        }
        for eid in &old_seat_ids {
            sbind.remove(eid);
        }
    }

    // 2. Collect any unseated standing players riding on deck within hull radius.
    let mut standing_players: Vec<u128> = Vec::new();
    let hull_r = ((max_l[0] - min_l[0]).abs().max((max_l[2] - min_l[2]).abs()) as f64) + 6.0;
    for p in host.players().server_players() {
        let uid = p.uuid();
        if seated_crew.iter().any(|(u, ..)| *u == uid) {
            continue;
        }
        if p.level(host).and_then(|l| l.dimension().id(host)).as_deref() != Some(src_dim.as_str()) {
            continue;
        }
        if let Some(pp) = p.entity().position(host) {
            let dx = pp[0] - pose.pos[0];
            let dy = pp[1] - pose.pos[1];
            let dz = pp[2] - pose.pos[2];
            if dx * dx + dy * dy + dz * dz <= hull_r * hull_r {
                standing_players.push(uid);
            }
        }
    }

    // 3. Remove source anchor block & drop old client mesh in source dimension.
    if let Some(src_level) = host.level(&src_dim)
        && let Some(air_key) = host.block_key("minecraft:air")
        && let Some(air_state) = host.block_state_default(air_key)
    {
        let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
        let _ = src_level.set_block(host, src_anchor, air_state, flags);
    }

    // Close the entry portal dramatically behind us.
    if let Some(rp) = lock(&state.rift_portals).get_mut(&portal_eid) {
        rp.closing = true;
        rp.close_ticks = 0;
    }

    // Unseat & discard source-dimension seats.
    for (uid, ..) in &seated_crew {
        if let Some(p) = host.player(*uid) {
            let _ = p.entity().stop_riding(host);
        }
    }
    for eid in old_seat_ids {
        if let Some(e) = host.entity(eid) {
            let _ = e.discard(host);
        }
    }

    // 4. Update vessel record to destination dimension & provisional arrival pose.
    let prov_anchor = [hint_xz[0], initial_y, hint_xz[1]];
    let now = state.server_tick.load(Ordering::Relaxed);
    lock(&state.vessel_portal_cooldown).insert(ship_id.to_owned(), now + POST_JUMP_COOLDOWN_TICKS);
    {
        let mut map = lock(&state.vessels);
        if let Some(v) = map.get_mut(ship_id) {
            v.record.dimension = target_dim.to_owned();
            v.record.anchor_cell = prov_anchor;
            v.record.pose = VesselPose::at_block(prov_anchor, pose.yaw_deg);
            v.record.flight.target_altitude = f64::from(initial_y);
            v.record.flight.vel = [0.0; 3];
            v.dirty = true;
        }
    }
    state.flush_one(ship_id);

    // 5. Teleport pilot, seated crew, and onboard standing players into destination dimension!
    let dest_base = [
        f64::from(hint_xz[0]) + 0.5,
        f64::from(initial_y) + 1.0,
        f64::from(hint_xz[1]) + 0.5,
    ];
    let mut all_riders: Vec<u128> = seated_crew.iter().map(|(u, ..)| *u).collect();
    if let Some(pu) = pilot_uuid
        && !all_riders.contains(&pu)
    {
        all_riders.push(pu);
    }
    for su in standing_players {
        if !all_riders.contains(&su) {
            all_riders.push(su);
        }
    }

    for uid in &all_riders {
        if let Some(p) = host.player(*uid) {
            let _ = p.hold_up(host);
            let _ = p.entity().reset_fall_distance(host);
            let _ = p.entity().teleport_to_level(host, target_dim, dest_base, None);
            let _ = p.tell(
                host,
                Text::literal(format!("Transit complete -> {target_dim} (scanning safe airspace)...")),
            );
        }
    }

    // 6. Queue Stage 2 safe-airspace scan & ship materialization once destination chunks load!
    lock(&state.pending_arrivals).push(PendingDimensionArrival {
        ship_id: ship_id.to_owned(),
        target_dimension: target_dim.to_owned(),
        hint_xz,
        preserve_yaw: pose.yaw_deg,
        pilot_uuid,
        seated_crew,
        ticks_waited: 0,
    });
    true
}

fn default_arrival_y(host: &dyn ServerHost, dim: &str) -> i32 {
    if dim == "minecraft:the_nether" {
        76
    } else if dim == "minecraft:the_end" {
        118
    } else if let Some(shape) = host.level(dim).and_then(|l| l.dimension_shape(host)) {
        if shape.has_ceiling {
            (shape.min_y + shape.height / 2).clamp(48, 100)
        } else {
            155
        }
    } else {
        155
    }
}

fn safe_altitude_band(host: &dyn ServerHost, dim: &str) -> (i32, i32, i32) {
    if dim == "minecraft:the_nether" {
        (44, 112, 76)
    } else if dim == "minecraft:the_end" {
        (82, 165, 118)
    } else if let Some(shape) = host.level(dim).and_then(|l| l.dimension_shape(host)) {
        if shape.has_ceiling {
            let lo = shape.min_y + 40;
            let hi = (shape.min_y + shape.height - 18).max(lo + 16);
            (lo, hi, (lo + hi) / 2)
        } else {
            let lo = (shape.min_y + 170).clamp(105, 130);
            let hi = (shape.min_y + shape.height - 40).clamp(180, 240);
            (lo, hi, 155.clamp(lo, hi))
        }
    } else {
        (115, 220, 155)
    }
}

fn is_natural_nether_terrain(id: &str) -> bool {
    matches!(
        id,
        "minecraft:netherrack"
            | "minecraft:basalt"
            | "minecraft:blackstone"
            | "minecraft:soul_sand"
            | "minecraft:soul_soil"
            | "minecraft:gravel"
            | "minecraft:magma_block"
            | "minecraft:nether_quartz_ore"
            | "minecraft:nether_gold_ore"
            | "minecraft:crimson_nylium"
            | "minecraft:warped_nylium"
            | "minecraft:glowstone"
            | "minecraft:shroomlight"
            | "minecraft:nether_wart_block"
            | "minecraft:warped_wart_block"
    )
}

/// Stage 2 of cross-dimension ship transit (runs in `level_tick_post`):
/// Once destination chunks around `hint_xz` are loaded, scans for a verified safe 3D airspace
/// large enough for the entire hull + 2-block margin, places the `ship_anchor`, re-seats the
/// pilot and crew in their chairs, and spawns a dramatic exit rift right behind the ship!
pub fn tick_pending_arrivals(state: &SkycraftState, host: &mut dyn ServerHost, level: LevelRef) {
    let Some(level_dim) = level.dimension().id(host) else {
        return;
    };

    let ready_indices: Vec<usize> = {
        let mut queue = lock(&state.pending_arrivals);
        if queue.is_empty() {
            return;
        }
        let mut ready = Vec::new();
        for (i, item) in queue.iter_mut().enumerate() {
            if item.target_dimension != level_dim {
                continue;
            }
            item.ticks_waited += 1;
            // Hold up arriving players while chunks finish streaming in.
            for (uid, ..) in &item.seated_crew {
                if let Some(p) = host.player(*uid) {
                    let _ = p.hold_up(host);
                    let _ = p.entity().reset_fall_distance(host);
                }
            }
            if let Some(pu) = item.pilot_uuid
                && let Some(p) = host.player(pu)
            {
                let _ = p.hold_up(host);
                let _ = p.entity().reset_fall_distance(host);
            }
            let probe_y = default_arrival_y(host, &level_dim);
            let loaded = level
                .block_state(host, [item.hint_xz[0], probe_y, item.hint_xz[1]])
                .is_some();
            if loaded || item.ticks_waited >= 60 {
                ready.push(i);
            }
        }
        ready
    };

    if ready_indices.is_empty() {
        return;
    }

    let mut arrivals = Vec::new();
    {
        let mut queue = lock(&state.pending_arrivals);
        for &i in ready_indices.iter().rev() {
            if i < queue.len() {
                arrivals.push(queue.remove(i));
            }
        }
    }

    for arr in arrivals {
        finalize_dimension_arrival(state, host, level, arr);
    }
}

fn finalize_dimension_arrival(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    dest_level: LevelRef,
    arr: PendingDimensionArrival,
) {
    let Some((min_l, max_l, bow_yaw)) = lock(&state.vessels).get(&arr.ship_id).map(|v| {
        (
            v.record.stats.min_local,
            v.record.stats.max_local,
            v.record.stats.bow_yaw_deg,
        )
    }) else {
        return;
    };

    let (y_min, y_max, prefer_y) = safe_altitude_band(host, &arr.target_dimension);
    let is_air_cell = |host: &dyn ServerHost, cell: [i32; 3]| -> bool {
        let Some(st) = dest_level.block_state(host, cell) else {
            // Unloaded high sky outside Nether ceiling is safe open air; in Nether require loaded air.
            return arr.target_dimension != "minecraft:the_nether";
        };
        host.block_state_string(st).is_some_and(|s| {
            s == "minecraft:air" || s == "minecraft:cave_air" || s == "minecraft:void_air"
        })
    };

    // 1. Scan for a 100% natural clear 3D airspace covering the full hull + 2-block safety margin.
    let safe_anchor = vessel::find_safe_airspace(
        arr.hint_xz,
        min_l,
        max_l,
        y_min,
        y_max,
        prefer_y,
        2,
        |cell| is_air_cell(host, cell),
    )
    .or_else(|| {
        // Relax margin to 1 block if tight cavern.
        vessel::find_safe_airspace(arr.hint_xz, min_l, max_l, y_min, y_max, prefer_y, 1, |cell| {
            is_air_cell(host, cell)
        })
    })
    .unwrap_or_else(|| {
        // Emergency safe arrival pocket (e.g. solid Nether continent): place at prefer_y and
        // clear ONLY natural Nether terrain inside the exact hull arrival box (never player builds).
        let fallback = [arr.hint_xz[0], prefer_y, arr.hint_xz[1]];
        if arr.target_dimension == "minecraft:the_nether"
            && let Some(air_key) = host.block_key("minecraft:air")
            && let Some(air_state) = host.block_state_default(air_key)
        {
            let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
            for dy in (min_l[1] - 1)..=(max_l[1] + 2) {
                for dx in (min_l[0] - 1)..=(max_l[0] + 1) {
                    for dz in (min_l[2] - 1)..=(max_l[2] + 1) {
                        let c = [fallback[0] + dx, fallback[1] + dy, fallback[2] + dz];
                        let is_nat = dest_level
                            .block_state(host, c)
                            .and_then(|st| host.block_state_string(st))
                            .is_some_and(|raw| {
                                let (bid, _) = game::parse_state_string(&raw);
                                is_natural_nether_terrain(&bid)
                            });
                        if is_nat {
                            let _ = dest_level.set_block(host, c, air_state, flags);
                        }
                    }
                }
            }
        }
        fallback
    });

    // 2. Place `skycraft:ship_anchor` cleanly in the destination dimension.
    if let Some(anchor_key) = host.block_key(ID_ANCHOR)
        && let Some(anchor_state) = host.block_state_default(anchor_key)
    {
        let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
        let _ = dest_level.set_block(host, safe_anchor, anchor_state, flags);
    }

    // 3. Commit verified arrival pose & gentle forward emerge glide!
    let heading_rad = f64::from(arr.preserve_yaw + bow_yaw).to_radians();
    let emerge_vel = [-heading_rad.sin() * 0.14, 0.0, heading_rad.cos() * 0.14];
    let sync_bytes = {
        let mut map = lock(&state.vessels);
        let Some(v) = map.get_mut(&arr.ship_id) else {
            return;
        };
        v.record.dimension = arr.target_dimension.clone();
        v.record.anchor_cell = safe_anchor;
        v.record.pose = VesselPose::at_block(safe_anchor, arr.preserve_yaw);
        v.record.flight.vel = emerge_vel;
        v.record.flight.target_altitude = f64::from(safe_anchor[1]);
        v.dirty = true;
        render::encode_sync(
            &v.record.id,
            safe_anchor,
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
    state.flush_one(&arr.ship_id);
    let players = host.players().server_players();
    if !players.is_empty() {
        let _ = host.send_payload_to_players(
            &players,
            &game::ship_sync_channel(),
            PayloadBytes(sync_bytes),
        );
    }

    // 4. Re-seat the pilot and all crew smoothly back into their chairs in the new dimension!
    let final_pose = VesselPose::at_block(safe_anchor, arr.preserve_yaw);
    if let Some(pu) = arr.pilot_uuid {
        let _ = seats::seat_pilot_on_vessel(state, host, pu, &arr.ship_id);
        if let Some(p) = host.player(pu) {
            let _ = p.tell(
                host,
                Text::literal(format!(
                    "Arrived in {} at ({}, {}, {})!",
                    arr.target_dimension, safe_anchor[0], safe_anchor[1], safe_anchor[2]
                )),
            );
        }
    }
    for (uid, local_pos, _local_yaw, is_pilot) in arr.seated_crew {
        if is_pilot || Some(uid) == arr.pilot_uuid {
            continue;
        }
        let block_local = [
            local_pos[0].floor() as i32,
            local_pos[1].floor() as i32,
            local_pos[2].floor() as i32,
        ];
        let _ = seats::seat_passenger_on_vessel(
            state,
            host,
            uid,
            &arr.ship_id,
            block_local,
            "north",
        );
    }

    // 5. Spawn a dramatic Exit Rift Portal right behind the ship's stern that collapses in 4s!
    let radius = vessel::compute_portal_radius(min_l, max_l);
    let sx = (max_l[0] - min_l[0] + 1).max(1) as f64;
    let sz = (max_l[2] - min_l[2] + 1).max(1) as f64;
    let mid_y = 0.5 * f64::from(min_l[1] + max_l[1] + 1);
    let behind_dist = 0.5 * sx.max(sz) + 4.0;
    let exit_center = [
        final_pose.pos[0] + 0.5 + heading_rad.sin() * behind_dist,
        final_pose.pos[1] + mid_y,
        final_pose.pos[2] + 0.5 - heading_rad.cos() * behind_dist,
    ];
    let _ = spawn_rift_portal_full(
        state,
        host,
        dest_level,
        &arr.target_dimension,
        exit_center,
        (arr.preserve_yaw + bow_yaw).rem_euclid(360.0),
        radius,
        PortalTheme::from_name(&arr.target_dimension),
        arr.target_dimension.clone(),
        None,
        None,
        None,
        true,   // exit-only (never re-triggers!)
        20 * 4, // collapses dramatically after 4 seconds
    );
    let _ = obb::local_to_world([0.5, 0.5, 0.5], final_pose.pos, final_pose.yaw_deg);
}

/// Server-side `level_tick_post` update advancing opening/closing animations, syncing active
/// portals to clients, and cleaning up expired/collapsed rifts.
pub fn tick_rift_portals(state: &SkycraftState, host: &mut dyn ServerHost) {
    let mut updates: Vec<Vec<u8>> = Vec::new();
    let mut to_discard: Vec<u32> = Vec::new();

    {
        let mut map = lock(&state.rift_portals);
        if map.is_empty() {
            return;
        }
        let ids: Vec<u32> = map.keys().copied().collect();
        for eid in ids {
            let Some(p) = map.get_mut(&eid) else {
                continue;
            };
            if host.entity(eid).is_none() {
                to_discard.push(eid);
                continue;
            }
            p.age_ticks = p.age_ticks.saturating_add(1);
            if !p.closing && p.max_lifetime_ticks > 0 && p.age_ticks >= p.max_lifetime_ticks {
                p.closing = true;
                p.close_ticks = 0;
            }
            if p.closing {
                p.close_ticks = p.close_ticks.saturating_add(1);
                if p.close_ticks >= CLOSE_DURATION_TICKS {
                    to_discard.push(eid);
                    continue;
                }
                updates.push(encode_rift_upsert(p));
            } else if p.age_ticks <= OPEN_DURATION_TICKS || p.age_ticks.is_multiple_of(20) {
                updates.push(encode_rift_upsert(p));
            }
        }
        for eid in &to_discard {
            map.remove(eid);
        }
    }

    for bytes in updates {
        broadcast_rift_payload(host, bytes);
    }
    for eid in to_discard {
        if let Some(e) = host.entity(eid) {
            let _ = e.discard(host);
        }
        broadcast_rift_payload(host, encode_rift_remove(eid));
    }
}

/// Draws a centered, double-sided fullbright square quad in the portal's XY plane at depth `z`.
fn draw_double_sided_disc(
    draw: &mut dyn BlockEntityDrawContext,
    sprite: &str,
    half: f32,
    z: f32,
    spin_deg: f32,
    tint: u32,
) {
    let uv = [0.0, 0.0, 16.0, 16.0];
    draw.push();
    draw.rotate_about([0.0, 0.0, 1.0], spin_deg, [0.0, 0.0, 0.0]);
    draw.quad(
        sprite,
        [
            [-half, half, z],
            [-half, -half, z],
            [half, -half, z],
            [half, half, z],
        ],
        uv,
        tint,
    );
    draw.quad(
        sprite,
        [
            [half, half, z],
            [half, -half, z],
            [-half, -half, z],
            [-half, half, z],
        ],
        uv,
        tint,
    );
    draw.pop();
}

/// Horizon `EntityRenderer` for `skycraft:rift_portal` rendering a 6-layer counter-rotating
/// 3D volumetric cosmic wormhole.
pub struct RiftPortalRenderer;

impl EntityRenderer for RiftPortalRenderer {
    fn submit(
        &self,
        state: &EntityRenderState,
        draw: &mut dyn BlockEntityDrawContext,
    ) -> Result<(), String> {
        let meta = lock(&CLIENT_RIFTS)
            .get(&state.id)
            .copied()
            .unwrap_or_default();

        let partial = state.partial.clamp(0.0, 1.0);
        let open_scale = (meta.prev_scale + (meta.scale - meta.prev_scale) * partial).clamp(0.0, 1.0);
        if open_scale <= 0.01 {
            return Ok(());
        }

        let t = state.age;
        let breath = 1.0 + 0.025 * (t * 0.14).sin();
        let r = meta.radius * open_scale * breath;
        let (swirl_tint, plasma_tint, halo_tint) = meta.theme.tints();
        let burst = (1.0 - open_scale) * 210.0;

        let saved_light = draw.light();
        draw.push();
        draw.translate([0.0, meta.radius, 0.0]);
        draw.rotate_about([0.0, 1.0, 0.0], -state.yaw, [0.0, 0.0, 0.0]);

        draw.set_light(0x00F0_00F0);
        draw.set_shade(false);
        draw.unlit(true);

        // Layer 1: Outer billowing cosmic mist, arcane navigation ticks, and drifting starlight
        draw_double_sided_disc(draw, SPRITE_HALO, r * 1.48, 0.0, t * 0.65 + burst * 0.4, halo_tint);

        // Layer 2: 3D Wormhole Depth Funnel (front & back recessed swirling nebula rings)
        let funnel_z = (r * 0.22).clamp(0.35, 3.2);
        draw_double_sided_disc(draw, SPRITE_SWIRL, r * 0.86, -funnel_z, t * 1.65 - burst, swirl_tint);
        draw_double_sided_disc(draw, SPRITE_SWIRL, r * 0.86, funnel_z, t * 1.65 - burst, swirl_tint);

        // Layer 3: Primary prismatic cosmic nebula spiral vortex
        let swirl_z = (r * 0.06).clamp(0.10, 0.90);
        draw_double_sided_disc(draw, SPRITE_SWIRL, r * 1.18, -swirl_z, -t * 1.35 + burst, swirl_tint);
        draw_double_sided_disc(draw, SPRITE_SWIRL, r * 1.18, swirl_z, -t * 1.35 + burst, swirl_tint);

        // Layer 4: Deep starry black-hole event horizon core
        draw_double_sided_disc(draw, SPRITE_CORE, r * 0.66, 0.0, t * 0.22, 0xFFFFFF);

        // Layer 5: Blazing incandescent electric-violet / sapphire / white-hot plasma ring
        let plasma_z = (r * 0.11).clamp(0.16, 1.40);
        draw_double_sided_disc(draw, SPRITE_PLASMA, r * 0.98, -plasma_z, t * 2.55 - burst * 1.2, plasma_tint);
        draw_double_sided_disc(draw, SPRITE_PLASMA, r * 0.98, plasma_z, -t * 2.15 + burst * 1.2, plasma_tint);

        draw.unlit(false);
        draw.set_shade(true);
        draw.set_light(saved_light);
        draw.pop();
        Ok(())
    }
}
