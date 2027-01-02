//! Client-side ship renderer using `BlockEntityDrawContext::block` + `rotate_about` + `translate`.

use crate::game::{lock, parse_state_string};
use crate::sim::physics::{FlightState, VesselPose, shortest_angle_delta_deg};
use crate::sim::vessel::{
    ID_GYRO, ID_ION_THRUSTER, ID_PLASMA_THRUSTER, ID_PROPELLER, ID_THRUSTER, VesselBlock,
    VesselStats,
};
use mod_api::{BlockEntityDrawContext, ClientHost};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Compact client mirror of a flying vessel synced from the server.
#[derive(Clone, Debug)]
pub struct ClientVessel {
    pub id: String,
    pub anchor_cell: [i32; 3],
    /// Previous anchor cell kept across chunk-boundary relocations so block-update vs payload
    /// ordering can never drop a single render frame.
    pub prev_anchor_cell: Option<[i32; 3]>,
    pub pose: VesselPose,
    /// Client-tick-locked interpolation endpoints (using the exact same 3-step lerp recurrence as
    /// Horizon's remote `skycraft:seat` general entity so the ship hull, seated captain, and camera
    /// stay 100% locked together at any flight speed with zero lag or visual stutter).
    pub render_prev_pos: [f64; 3],
    pub render_pos: [f64; 3],
    pub render_prev_yaw: f32,
    pub render_yaw: f32,
    pub render_prev_pitch: f32,
    pub render_pitch: f32,
    pub render_steps: i32,
    pub propeller_spin_deg: f32,
    pub blocks: Vec<VesselBlock>,
    pub min_local: [i32; 3],
    pub max_local: [i32; 3],
    pub speed: f64,
    pub energy_fe: u64,
    pub energy_cap_fe: u64,
    pub fuel_ticks: u64,
    pub hover_lock: bool,
    pub cabin_sealed: bool,
    pub vertical_twr: f64,
    pub thrust_output: f64,
    /// Horizontal thruster plume intensity (`0.0..=1.0`), active only when throttling/moving.
    pub horiz_plume: f64,
    /// Vertical thruster plume intensity (`-1.0..=1.0`: `> 0` climbing, `< 0` descending, `0` still).
    pub vert_plume: f64,
    pub ramp_rate_pct_per_sec: u8,
}

static CLIENT_VESSELS: Mutex<BTreeMap<String, ClientVessel>> = Mutex::new(BTreeMap::new());
/// Per-vessel `(game_time, partial_bits)` stamp preventing double-draw during anchor handoff.
static LAST_DRAWN_FRAME: Mutex<BTreeMap<String, (i64, u32)>> = Mutex::new(BTreeMap::new());
/// Ensures client render interpolation advances exactly once per client tick, phase-locked
/// with `local_player_moved` (with a `client_tick_post` fallback when the player isn't ticking).
static ADVANCED_THIS_TICK: AtomicBool = AtomicBool::new(false);

pub fn upsert(mut vessel: ClientVessel) {
    let mut map = lock(&CLIENT_VESSELS);
    if let Some(old) = map.get(&vessel.id) {
        if old.anchor_cell != vessel.anchor_cell {
            vessel.prev_anchor_cell = Some(old.anchor_cell);
        } else {
            vessel.prev_anchor_cell = old.prev_anchor_cell;
        }
        // Preserve client-tick-locked render interpolation endpoints so mid-tick packets
        // never snap the ship forward or backward between frames, and arm the same 3-step lerp
        // window Horizon uses for remote general seat entities when the pose changed.
        let pose_changed = (old.pose.pos[0] - vessel.pose.pos[0]).abs() > 1e-5
            || (old.pose.pos[1] - vessel.pose.pos[1]).abs() > 1e-5
            || (old.pose.pos[2] - vessel.pose.pos[2]).abs() > 1e-5
            || (old.pose.yaw_deg - vessel.pose.yaw_deg).abs() > 1e-4
            || (old.pose.pitch_deg - vessel.pose.pitch_deg).abs() > 1e-4;
        vessel.render_prev_pos = old.render_prev_pos;
        vessel.render_pos = old.render_pos;
        vessel.render_prev_yaw = old.render_prev_yaw;
        vessel.render_yaw = old.render_yaw;
        vessel.render_prev_pitch = old.render_prev_pitch;
        vessel.render_pitch = old.render_pitch;
        vessel.render_steps = if pose_changed { 3 } else { old.render_steps };
    }
    map.insert(vessel.id.clone(), vessel);
}

fn advance_client_tick_inner() {
    for v in lock(&CLIENT_VESSELS).values_mut() {
        v.render_prev_pos = v.render_pos;
        v.render_prev_yaw = v.render_yaw;
        v.render_prev_pitch = v.render_pitch;
        if v.render_steps > 0 {
            let n = f64::from(v.render_steps);
            for i in 0..3 {
                v.render_pos[i] += (v.pose.pos[i] - v.render_pos[i]) / n;
            }
            let dyaw = shortest_angle_delta_deg(v.render_yaw, v.pose.yaw_deg);
            v.render_yaw += dyaw / v.render_steps as f32;
            v.render_pitch += (v.pose.pitch_deg - v.render_pitch) / v.render_steps as f32;
            v.render_steps -= 1;
        }
    }
}

/// Advances each flying vessel's client render interpolation window at the exact moment
/// `local_player_moved` runs, so the ship mesh, local player model, and camera interpolate
/// across the exact same `(prev -> cur)` tick endpoints with zero 1-tick lag or jitter.
pub fn advance_client_tick() {
    advance_client_tick_inner();
    ADVANCED_THIS_TICK.store(true, Ordering::Release);
}

/// Fallback called from `client_tick_post` for ticks where `local_player_moved` did not fire
/// (e.g. spectator/dead/loading), and resets the per-tick latch for the next tick.
pub fn advance_client_tick_if_needed() {
    if !ADVANCED_THIS_TICK.swap(false, Ordering::AcqRel) {
        advance_client_tick_inner();
    }
}

pub fn remove(ship_id: &str) {
    lock(&CLIENT_VESSELS).remove(ship_id);
    lock(&LAST_DRAWN_FRAME).remove(ship_id);
}

pub fn all() -> Vec<ClientVessel> {
    lock(&CLIENT_VESSELS).values().cloned().collect()
}

pub fn find(ship_id: &str) -> Option<ClientVessel> {
    lock(&CLIENT_VESSELS).get(ship_id).cloned()
}

/// Finds the vessel associated with a block entity anchor cell, tolerating 1-tick handoff races
/// between `ship_sync` payloads and `ClientboundBlockUpdate` when the anchor relocates.
pub fn at_anchor(pos: [i32; 3]) -> Option<ClientVessel> {
    let map = lock(&CLIENT_VESSELS);
    // 1. Exact current anchor match.
    if let Some(v) = map.values().find(|v| v.anchor_cell == pos) {
        return Some(v.clone());
    }
    // 2. Previous anchor match (ship_sync arrived ahead of block removal).
    if let Some(v) = map.values().find(|v| v.prev_anchor_cell == Some(pos)) {
        return Some(v.clone());
    }
    // 3. Nearby match (new anchor block arrived 1 frame ahead of ship_sync).
    map.values()
        .filter_map(|v| {
            let dx = f64::from(pos[0]) - v.pose.pos[0];
            let dy = f64::from(pos[1]) - v.pose.pos[1];
            let dz = f64::from(pos[2]) - v.pose.pos[2];
            let d2 = dx * dx + dy * dy + dz * dz;
            (d2 <= 32.0 * 32.0).then_some((d2, v))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, v)| v.clone())
}

/// Widens the anchor block entity's render bounding box to cover the entire hull,
/// including vertical offset when flying above the clamped `Y = 315` anchor ceiling.
pub fn expand_bounds(pos: [i32; 3], bounds: &mut [f32; 6]) {
    let Some(v) = at_anchor(pos) else {
        return;
    };
    let dx = (v.pose.pos[0] - f64::from(pos[0])) as f32;
    let dy = (v.pose.pos[1] - f64::from(pos[1])) as f32;
    let dz = (v.pose.pos[2] - f64::from(pos[2])) as f32;
    let pad = 24.0f32;
    bounds[0] = bounds[0].min(v.min_local[0] as f32 + dx - pad);
    bounds[1] = bounds[1].min(v.min_local[1] as f32 + dy - pad);
    bounds[2] = bounds[2].min(v.min_local[2] as f32 + dz - pad);
    bounds[3] = bounds[3].max(v.max_local[0] as f32 + 1.0 + dx + pad);
    bounds[4] = bounds[4].max(v.max_local[1] as f32 + 1.0 + dy + pad);
    bounds[5] = bounds[5].max(v.max_local[2] as f32 + 1.0 + dz + pad);
}

/// Submits every captured block of the vessel anchored at `pos` under interpolated pose.
pub fn submit(host: &dyn ClientHost, pos: [i32; 3], draw: &mut dyn BlockEntityDrawContext) {
    let Some(v) = at_anchor(pos) else {
        return;
    };
    let frame_key = (draw.game_time(), draw.partial().to_bits());
    {
        let mut drawn = lock(&LAST_DRAWN_FRAME);
        if drawn.get(&v.id) == Some(&frame_key) {
            return;
        }
        drawn.insert(v.id.clone(), frame_key);
    }
    let alpha = f64::from(draw.partial()).clamp(0.0, 1.0);
    let interp_pos = [
        v.render_prev_pos[0] + (v.render_pos[0] - v.render_prev_pos[0]) * alpha,
        v.render_prev_pos[1] + (v.render_pos[1] - v.render_prev_pos[1]) * alpha,
        v.render_prev_pos[2] + (v.render_pos[2] - v.render_prev_pos[2]) * alpha,
    ];
    let dyaw = shortest_angle_delta_deg(v.render_prev_yaw, v.render_yaw);
    let yaw = v.render_prev_yaw + dyaw * alpha as f32;
    let pitch = v.render_prev_pitch + (v.render_pitch - v.render_prev_pitch) * alpha as f32;

    let dx = (interp_pos[0] - f64::from(pos[0])) as f32;
    let dy = (interp_pos[1] - f64::from(pos[1])) as f32;
    let dz = (interp_pos[2] - f64::from(pos[2])) as f32;

    draw.push();
    draw.translate([dx, dy, dz]);
    // Rotate clockwise around +Y (negated for right-handed `rotate_about`) so visuals match
    // OBB collision (`obb::rot_y`), flight heading (`-sin(yaw), cos(yaw)`), and snap-docking.
    draw.rotate_about([0.0, 1.0, 0.0], -yaw, [0.5, 0.5, 0.5]);
    draw.rotate_about([1.0, 0.0, 0.0], pitch, [0.5, 0.5, 0.5]);

    for b in &v.blocks {
        let Some(key) = host.block_key(b.block_id.as_str()) else {
            continue;
        };
        let prop_pairs: Vec<(&str, &str)> = b
            .properties
            .iter()
            .map(|(k, val)| (k.as_str(), val.as_str()))
            .collect();

        draw.push();
        draw.translate([b.local[0] as f32, b.local[1] as f32, b.local[2] as f32]);
        if b.block_id == ID_PROPELLER {
            let axis = match b.properties.get("facing").map(String::as_str) {
                Some("east" | "west") => [1.0, 0.0, 0.0],
                Some("up" | "down") => [0.0, 1.0, 0.0],
                _ => [0.0, 0.0, 1.0],
            };
            draw.rotate_about(axis, v.propeller_spin_deg, [0.5, 0.5, 0.5]);
        } else if b.block_id == ID_GYRO {
            draw.rotate_about([0.0, 1.0, 0.0], v.propeller_spin_deg * 0.5, [0.5, 0.5, 0.5]);
        }
        draw.block(key, &prop_pairs);
        if v.energy_fe > 0
            && let Some((sprite, base_len, width)) = thruster_plume_spec(&b.block_id)
        {
            let facing = b.properties.get("facing").map(String::as_str).unwrap_or("north");
            let active = match facing {
                "down" => (v.vert_plume as f32).max(0.0),
                "up" => (-v.vert_plume as f32).max(0.0),
                _ => v.horiz_plume as f32,
            };
            if active > 0.03 {
                let anim = draw.animation_time() as f32;
                let phase = (b.local[0] as f32 * 1.3 + b.local[2] as f32 * 2.1) * 0.7;
                let flicker = 0.88 + 0.14 * (anim * 1.65 + phase).sin();
                let len = base_len * (0.25 + 0.75 * active) * flicker;
                draw_thruster_plume(draw, sprite, facing, len, width);
            }
        }
        draw.pop();
    }
    draw.pop();
}

fn thruster_plume_spec(block_id: &str) -> Option<(&'static str, f32, f32)> {
    match block_id {
        ID_THRUSTER => Some(("skycraft:block/aether_thruster_plume", 2.2, 0.34)),
        ID_ION_THRUSTER => Some(("skycraft:block/ion_thruster_plume", 2.8, 0.36)),
        ID_PLASMA_THRUSTER => Some(("skycraft:block/plasma_thruster_plume", 3.6, 0.44)),
        _ => None,
    }
}

/// Renders a fullbright, double-sided crossed exhaust plume shooting out of a thruster nozzle.
fn draw_thruster_plume(
    draw: &mut dyn BlockEntityDrawContext,
    sprite: &str,
    facing: &str,
    len: f32,
    half_w: f32,
) {
    draw.push();
    match facing {
        "down" => draw.rotate_about([1.0, 0.0, 0.0], 180.0, [0.5, 0.5, 0.5]),
        "north" => draw.rotate_about([1.0, 0.0, 0.0], -90.0, [0.5, 0.5, 0.5]),
        "south" => draw.rotate_about([1.0, 0.0, 0.0], 90.0, [0.5, 0.5, 0.5]),
        "east" => draw.rotate_about([0.0, 0.0, 1.0], -90.0, [0.5, 0.5, 0.5]),
        "west" => draw.rotate_about([0.0, 0.0, 1.0], 90.0, [0.5, 0.5, 0.5]),
        _ => {}
    }
    let y0 = 0.84;
    let y1 = y0 + len;
    let lo = 0.5 - half_w;
    let hi = 0.5 + half_w;
    let uv = [0.0, 0.0, 16.0, 16.0];

    let saved_light = draw.light();
    draw.set_light(0x00F0_00F0);
    draw.set_shade(false);
    draw.unlit(true);

    // Crossed plane 1 (XY plane at z=0.5, both sides)
    draw.quad(sprite, [[lo, y1, 0.5], [lo, y0, 0.5], [hi, y0, 0.5], [hi, y1, 0.5]], uv, 0xFFFFFF);
    draw.quad(sprite, [[hi, y1, 0.5], [hi, y0, 0.5], [lo, y0, 0.5], [lo, y1, 0.5]], uv, 0xFFFFFF);
    // Crossed plane 2 (ZY plane at x=0.5, both sides)
    draw.quad(sprite, [[0.5, y1, lo], [0.5, y0, lo], [0.5, y0, hi], [0.5, y1, hi]], uv, 0xFFFFFF);
    draw.quad(sprite, [[0.5, y1, hi], [0.5, y0, hi], [0.5, y0, lo], [0.5, y1, lo]], uv, 0xFFFFFF);

    draw.unlit(false);
    draw.set_shade(true);
    draw.set_light(saved_light);
    draw.pop();
}

/// Computes `(horiz_plume, vert_plume)` visual intensities from live flight state so thruster
/// exhaust plumes only animate while the ship is actively thrusting or moving (off when parked).
pub fn active_plume_levels(flight: &FlightState, climb_input: i8) -> (f64, f64) {
    let horiz = if flight.thrust_output > 0.03 || flight.horizontal_speed() > 0.04 {
        flight.thrust_output.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let vert = if climb_input > 0 || flight.vel[1] > 0.03 {
        flight.vertical_output.max((flight.vel[1] / 0.25).clamp(0.0, 1.0))
    } else if climb_input < 0 || flight.vel[1] < -0.04 {
        -((-flight.vel[1]) / 0.25).clamp(0.25, 1.0)
    } else {
        0.0
    };
    (horiz, vert)
}

/// Encodes a compact ship visual/collision/HUD sync snapshot for clients.
#[allow(clippy::too_many_arguments)]
pub fn encode_sync(
    id: &str,
    anchor: [i32; 3],
    pose: &VesselPose,
    flight: &FlightState,
    hover_lock: bool,
    stats: &VesselStats,
    blocks: &[VesselBlock],
    min_local: [i32; 3],
    max_local: [i32; 3],
    climb_input: i8,
) -> Vec<u8> {
    let (horiz_plume, vert_plume) = active_plume_levels(flight, climb_input);
    let mut s = String::with_capacity(176 + blocks.len() * 28);
    // Header line: id|anchor|pos|prev_pos|angles|min|max|telemetry
    s.push_str(&format!(
        "{id}|{},{},{}|{:.4},{:.4},{:.4}|{:.4},{:.4},{:.4}|{:.3},{:.3},{:.3},{:.3},{:.2}|{},{},{}|{},{},{}|{:.3},{},{},{},{},{},{:.3},{:.3},{},{:.3},{:.3}\n",
        anchor[0], anchor[1], anchor[2],
        pose.pos[0], pose.pos[1], pose.pos[2],
        pose.prev_pos[0], pose.prev_pos[1], pose.prev_pos[2],
        pose.yaw_deg, pose.prev_yaw_deg, pose.pitch_deg, pose.prev_pitch_deg, flight.propeller_spin_deg,
        min_local[0], min_local[1], min_local[2],
        max_local[0], max_local[1], max_local[2],
        flight.horizontal_speed(),
        flight.energy_fe,
        flight.energy_capacity_fe,
        flight.fuel_ticks,
        u8::from(hover_lock),
        u8::from(stats.cabin_sealed),
        stats.vertical_twr,
        flight.thrust_output.max(flight.vertical_output).clamp(0.0, 1.0),
        flight.ramp_rate_pct_per_sec.clamp(1, 100),
        horiz_plume,
        vert_plume,
    ));
    for b in blocks {
        let props = if b.properties.is_empty() {
            String::new()
        } else {
            let joined: Vec<String> = b.properties.iter().map(|(k, v)| format!("{k}={v}")).collect();
            format!("[{}]", joined.join(","))
        };
        s.push_str(&format!(
            "{},{},{}|{}{}|\n",
            b.local[0], b.local[1], b.local[2], b.block_id, props
        ));
    }
    s.into_bytes()
}

/// Decodes a compact ship visual/collision/HUD sync snapshot received on the client.
pub fn decode_sync(bytes: &[u8]) -> Option<ClientVessel> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut lines = text.lines();
    let header = lines.next()?;
    let mut h = header.split('|');
    let id = h.next()?.to_owned();
    let anchor_cell = parse_i3(h.next()?)?;
    let pos = parse_f3(h.next()?)?;
    let prev_pos = parse_f3(h.next()?)?;
    let mut ang = h.next()?.split(',');
    let pose = VesselPose {
        pos,
        prev_pos,
        yaw_deg: ang.next()?.parse().ok()?,
        prev_yaw_deg: ang.next()?.parse().ok()?,
        pitch_deg: ang.next()?.parse().ok()?,
        prev_pitch_deg: ang.next()?.parse().ok()?,
    };
    let propeller_spin_deg: f32 = ang.next()?.parse().ok()?;
    let min_local = parse_i3(h.next()?)?;
    let max_local = parse_i3(h.next()?)?;

    let (mut speed, mut energy_fe, mut energy_cap_fe, mut fuel_ticks) = (0.0, 0u64, 0u64, 0u64);
    let (mut hover_lock, mut cabin_sealed, mut vertical_twr) = (true, false, 0.0);
    let (mut thrust_output, mut ramp_rate_pct_per_sec) = (0.0, 100u8);
    let (mut horiz_plume, mut vert_plume) = (0.0, 0.0);
    if let Some(tel) = h.next() {
        let mut t = tel.split(',');
        speed = t.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
        energy_fe = t.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        energy_cap_fe = t.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        fuel_ticks = t.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        hover_lock = t.next().is_none_or(|v| v == "1");
        cabin_sealed = t.next().is_some_and(|v| v == "1");
        vertical_twr = t.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
        thrust_output = t.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
        ramp_rate_pct_per_sec = t
            .next()
            .and_then(|v| v.parse::<u8>().ok())
            .map(|v| v.clamp(1, 100))
            .unwrap_or(100);
        horiz_plume = t.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
        vert_plume = t.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    }

    let mut blocks = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let mut p = line.split('|');
        let local = parse_i3(p.next()?)?;
        let state_str = p.next()?;
        let (block_id, properties) = parse_state_string(state_str);
        blocks.push(VesselBlock {
            local,
            block_id,
            properties,
            be_nbt: None,
            shape_boxes: vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        });
    }
    Some(ClientVessel {
        id,
        anchor_cell,
        prev_anchor_cell: None,
        render_prev_pos: pose.pos,
        render_pos: pose.pos,
        render_prev_yaw: pose.yaw_deg,
        render_yaw: pose.yaw_deg,
        render_prev_pitch: pose.pitch_deg,
        render_pitch: pose.pitch_deg,
        render_steps: 0,
        pose,
        propeller_spin_deg,
        blocks,
        min_local,
        max_local,
        speed,
        energy_fe,
        energy_cap_fe,
        fuel_ticks,
        hover_lock,
        cabin_sealed,
        vertical_twr,
        thrust_output,
        horiz_plume,
        vert_plume,
        ramp_rate_pct_per_sec,
    })
}

fn parse_i3(s: &str) -> Option<[i32; 3]> {
    let mut p = s.split(',');
    Some([p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?])
}

fn parse_f3(s: &str) -> Option<[f64; 3]> {
    let mut p = s.split(',');
    Some([p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?])
}
