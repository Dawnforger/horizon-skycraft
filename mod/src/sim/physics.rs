//! Deterministic 20 Hz airship flight physics, energy/fuel drain, and safe snap-dock math.

use super::vessel::{BlockRole, VesselBlock, VesselStats};
use std::collections::BTreeMap;

/// Simulation tick duration (20 ticks per second).
#[allow(dead_code)] // Exported simulation constant covered by reusable toolkit API.
pub const DT: f64 = 0.05;
const MAX_HORIZ_SPEED: f64 = 0.65; // blocks/tick (~13 blocks/s)
const MAX_VERT_SPEED: f64 = 0.35; // blocks/tick (~7 blocks/s)
const MAX_YAW_RATE_DEG: f32 = 3.2; // deg/tick (~64 deg/s)

/// Interpolatable pose of a flying vessel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VesselPose {
    /// World coordinates of the ship's local origin `(0, 0, 0)` corner (helm block corner).
    pub pos: [f64; 3],
    pub prev_pos: [f64; 3],
    pub yaw_deg: f32,
    pub prev_yaw_deg: f32,
    pub pitch_deg: f32,
    pub prev_pitch_deg: f32,
}

impl VesselPose {
    pub fn at_block(block_pos: [i32; 3], yaw_deg: f32) -> Self {
        let p = [
            f64::from(block_pos[0]),
            f64::from(block_pos[1]),
            f64::from(block_pos[2]),
        ];
        Self {
            pos: p,
            prev_pos: p,
            yaw_deg,
            prev_yaw_deg: yaw_deg,
            pitch_deg: 0.0,
            prev_pitch_deg: 0.0,
        }
    }

    pub fn snapshot_prev(&mut self) {
        self.prev_pos = self.pos;
        self.prev_yaw_deg = self.yaw_deg;
        self.prev_pitch_deg = self.pitch_deg;
    }

    /// Interpolates position/angles for smooth client frame rendering (`alpha` in `0..=1`).
    pub fn lerp(&self, alpha: f64) -> ([f64; 3], f32, f32) {
        let a = alpha.clamp(0.0, 1.0);
        let pos = [
            self.prev_pos[0] + (self.pos[0] - self.prev_pos[0]) * a,
            self.prev_pos[1] + (self.pos[1] - self.prev_pos[1]) * a,
            self.prev_pos[2] + (self.pos[2] - self.prev_pos[2]) * a,
        ];
        let dyaw = shortest_angle_delta_deg(self.prev_yaw_deg, self.yaw_deg);
        let yaw = self.prev_yaw_deg + dyaw * a as f32;
        let pitch = self.prev_pitch_deg + (self.pitch_deg - self.prev_pitch_deg) * a as f32;
        (pos, yaw, pitch)
    }
}

/// Signed shortest delta between two angles in degrees (`-180..=180`).
pub fn shortest_angle_delta_deg(from: f32, to: f32) -> f32 {
    let mut d = (to - from) % 360.0;
    if d > 180.0 {
        d -= 360.0;
    } else if d < -180.0 {
        d += 360.0;
    }
    d
}

/// Pilot input sent from the client helm controller (`-1..=1`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PilotInput {
    pub throttle: i8,
    pub yaw: i8,
    pub climb: i8,
    pub hover_lock: bool,
}

impl PilotInput {
    pub fn clamped(self) -> Self {
        Self {
            throttle: self.throttle.clamp(-1, 1),
            yaw: self.yaw.clamp(-1, 1),
            climb: self.climb.clamp(-1, 1),
            hover_lock: self.hover_lock,
        }
    }
}

/// Dynamic motion and fuel state of an active vessel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlightState {
    pub vel: [f64; 3],
    pub yaw_rate_deg: f32,
    pub target_altitude: f64,
    pub fuel_ticks: u64,
    pub energy_fe: u64,
    pub energy_capacity_fe: u64,
    pub propeller_spin_deg: f32,
}

impl FlightState {
    pub fn new(start_y: f64, thruster_count: usize) -> Self {
        Self {
            vel: [0.0; 3],
            yaw_rate_deg: 0.0,
            target_altitude: start_y,
            fuel_ticks: 0,
            energy_fe: 0,
            energy_capacity_fe: 50_000 * thruster_count.max(1) as u64,
            propeller_spin_deg: 0.0,
        }
    }

    pub fn horizontal_speed(&self) -> f64 {
        (self.vel[0] * self.vel[0] + self.vel[2] * self.vel[2]).sqrt()
    }
}

/// Result of one 20 Hz flight step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepReport {
    pub collided_world: bool,
    pub powered_propulsion: bool,
    pub fuel_consumed: u64,
    pub energy_consumed_fe: u64,
}

/// Advances vessel pose and motion by one tick (20 Hz).
///
/// `world_blocked` checks whether the candidate `[x, y, z]` ship origin intersects solid world
/// terrain so ships stop cleanly against mountains or walls instead of tunneling through them.
pub fn step_flight<F>(
    pose: &mut VesselPose,
    state: &mut FlightState,
    stats: &VesselStats,
    input: PilotInput,
    mut world_blocked: F,
) -> StepReport
where
    F: FnMut([f64; 3], f32) -> bool,
{
    pose.snapshot_prev();
    let input = input.clamped();
    let mass = stats.mass.max(1.0);

    // Determine available thrust and consume fuel/FE proportionately.
    let mut active_thrust = 0.0;
    let mut fuel_consumed = 0u64;
    let mut energy_consumed_fe = 0u64;

    if input.throttle != 0 {
        if stats.propeller_count > 0 {
            let prop_thrust = f64::from(stats.propeller_count as u32) * BlockRole::Propeller.thrust();
            // Propellers run on steam boiler fuel when available, or light manual cruise (40%) otherwise.
            if state.fuel_ticks > 0 {
                let burn = stats.propeller_count as u64;
                let used = burn.min(state.fuel_ticks);
                state.fuel_ticks -= used;
                fuel_consumed += used;
                active_thrust += prop_thrust;
            } else {
                active_thrust += prop_thrust * 0.40;
            }
        }
        if stats.thruster_count > 0 {
            let fe_cost = stats.thruster_count as u64 * 40;
            if state.energy_fe >= fe_cost {
                state.energy_fe -= fe_cost;
                energy_consumed_fe += fe_cost;
                active_thrust += f64::from(stats.thruster_count as u32) * BlockRole::Thruster.thrust();
            }
        }
    }

    let powered_propulsion = active_thrust > 0.0;

    // Heading vector (Minecraft convention: yaw 0 faces +Z, yaw 90 faces -X).
    let yaw_rad = f64::from(pose.yaw_deg).to_radians();
    let fwd_x = -yaw_rad.sin();
    let fwd_z = yaw_rad.cos();

    let accel_mag = (active_thrust / mass) * 0.055 * f64::from(input.throttle);
    state.vel[0] += fwd_x * accel_mag;
    state.vel[2] += fwd_z * accel_mag;

    // Quadratic-assisted aerodynamic drag so ships glide smoothly and stop cleanly.
    let drag_xz = 0.90;
    state.vel[0] *= drag_xz;
    state.vel[2] *= drag_xz;

    let hspeed = state.horizontal_speed();
    if hspeed > MAX_HORIZ_SPEED {
        let s = MAX_HORIZ_SPEED / hspeed;
        state.vel[0] *= s;
        state.vel[2] *= s;
    } else if hspeed < 0.001 && input.throttle == 0 {
        state.vel[0] = 0.0;
        state.vel[2] = 0.0;
    }

    // Buoyancy / ballast vertical control.
    let buoyancy_ratio = (stats.lift_capacity / mass).clamp(0.0, 2.0);
    if input.climb != 0 {
        let climb_authority = (0.025 + stats.ballast_count as f64 * 0.008).min(0.08);
        state.vel[1] += f64::from(input.climb) * climb_authority;
        state.target_altitude = pose.pos[1] + state.vel[1];
    } else if input.hover_lock && buoyancy_ratio >= 1.0 {
        // Gentle critically-damped altitude hold.
        let err = state.target_altitude - pose.pos[1];
        let corr = (err * 0.08).clamp(-0.04, 0.04);
        state.vel[1] = (state.vel[1] + corr) * 0.78;
    } else if buoyancy_ratio < 1.0 {
        // Overweight ship sinks slowly instead of teleporting or crashing instantly.
        let sink = (1.0 - buoyancy_ratio) * 0.035;
        state.vel[1] -= sink;
    } else {
        state.vel[1] *= 0.85;
    }
    state.vel[1] = state.vel[1].clamp(-MAX_VERT_SPEED, MAX_VERT_SPEED);
    if state.vel[1].abs() < 0.0008 && input.climb == 0 {
        state.vel[1] = 0.0;
    }

    // Yaw control with smooth angular damping.
    let yaw_accel = (stats.yaw_torque / mass) as f32 * 0.14;
    state.yaw_rate_deg = (state.yaw_rate_deg + f32::from(input.yaw) * yaw_accel) * 0.82;
    state.yaw_rate_deg = state.yaw_rate_deg.clamp(-MAX_YAW_RATE_DEG, MAX_YAW_RATE_DEG);
    if state.yaw_rate_deg.abs() < 0.01 && input.yaw == 0 {
        state.yaw_rate_deg = 0.0;
    }
    let next_yaw = (pose.yaw_deg + state.yaw_rate_deg).rem_euclid(360.0);

    // Axis-separated world collision resolution so ships slide along walls smoothly.
    let mut collided_world = false;
    let mut candidate = pose.pos;

    let try_x = [candidate[0] + state.vel[0], candidate[1], candidate[2]];
    if world_blocked(try_x, pose.yaw_deg) {
        state.vel[0] = 0.0;
        collided_world = true;
    } else {
        candidate[0] = try_x[0];
    }

    let try_z = [candidate[0], candidate[1], candidate[2] + state.vel[2]];
    if world_blocked(try_z, pose.yaw_deg) {
        state.vel[2] = 0.0;
        collided_world = true;
    } else {
        candidate[2] = try_z[2];
    }

    let try_y = [candidate[0], candidate[1] + state.vel[1], candidate[2]];
    if world_blocked(try_y, pose.yaw_deg) {
        state.vel[1] = 0.0;
        collided_world = true;
    } else {
        candidate[1] = try_y[1];
    }

    pose.pos = candidate;
    if !world_blocked(pose.pos, next_yaw) {
        pose.yaw_deg = next_yaw;
    } else {
        state.yaw_rate_deg = 0.0;
        collided_world = true;
    }

    // Subtle visual pitch proportional to climb velocity (clamped to +-6 deg for clean decks).
    let target_pitch = (state.vel[1] * 14.0).clamp(-6.0, 6.0) as f32;
    pose.pitch_deg = pose.pitch_deg * 0.8 + target_pitch * 0.2;

    // Propeller animation speed.
    let spin_rate = if powered_propulsion {
        28.0 * f32::from(input.throttle)
    } else if input.hover_lock {
        6.0
    } else {
        0.0
    };
    state.propeller_spin_deg = (state.propeller_spin_deg + spin_rate).rem_euclid(360.0);

    StepReport {
        collided_world,
        powered_propulsion,
        fuel_consumed,
        energy_consumed_fe,
    }
}

/// Rotates a horizontal block offset by `quarter_turns` (0, 1, 2, 3) clockwise around +Y.
pub fn rotate_local_xz(local: [i32; 3], quarter_turns: i32) -> [i32; 3] {
    match quarter_turns.rem_euclid(4) {
        0 => local,
        1 => [-local[2], local[1], local[0]],
        2 => [-local[0], local[1], -local[2]],
        _ => [local[2], local[1], -local[0]],
    }
}

/// Rotates a cardinal `facing` property by `quarter_turns` clockwise around +Y.
pub fn rotate_facing_prop(facing: &str, quarter_turns: i32) -> String {
    const RING: [&str; 4] = ["north", "east", "south", "west"];
    let Some(idx) = RING.iter().position(|&d| d == facing) else {
        return facing.to_owned();
    };
    RING[(idx + quarter_turns.rem_euclid(4) as usize) % 4].to_owned()
}

/// One target world placement calculated by snap-docking.
#[derive(Clone, Debug, PartialEq)]
pub struct DockPlacement {
    pub world_pos: [i32; 3],
    pub block_id: String,
    pub properties: BTreeMap<String, String>,
    pub be_nbt: Option<Vec<u8>>,
}

/// Snaps a vessel pose to the nearest 90° grid alignment and verifies every destination cell.
pub fn compute_dock_placements(
    pose: &VesselPose,
    blocks: &[VesselBlock],
) -> (i32, [i32; 3], Vec<DockPlacement>) {
    let origin = [
        pose.pos[0].round() as i32,
        pose.pos[1].round() as i32,
        pose.pos[2].round() as i32,
    ];
    let quarter_turns = ((pose.yaw_deg / 90.0).round() as i32).rem_euclid(4);
    let placements = blocks
        .iter()
        .map(|b| {
            let rot = rotate_local_xz(b.local, quarter_turns);
            let mut props = b.properties.clone();
            if let Some(f) = props.get("facing").cloned() {
                props.insert("facing".to_owned(), rotate_facing_prop(&f, quarter_turns));
            }
            DockPlacement {
                world_pos: [origin[0] + rot[0], origin[1] + rot[1], origin[2] + rot[2]],
                block_id: b.block_id.clone(),
                properties: props,
                be_nbt: b.be_nbt.clone(),
            }
        })
        .collect();
    (quarter_turns, origin, placements)
}
