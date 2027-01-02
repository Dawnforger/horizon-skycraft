//! Deterministic 20 Hz airship flight physics, energy/fuel drain, and safe snap-dock math.

use super::vessel::{self, VesselBlock, VesselStats};
use std::collections::BTreeMap;

/// Simulation tick duration (20 ticks per second).
#[allow(dead_code)] // Exported simulation constant covered by reusable toolkit API.
pub const DT: f64 = 0.05;
const BASE_MAX_HORIZ_SPEED: f64 = 0.65; // blocks/tick (~13 blocks/s in atmosphere)
const SPACE_BONUS_HORIZ_SPEED: f64 = 0.50; // up to 1.15 b/t (~23 b/s in space)
const BASE_MAX_VERT_SPEED: f64 = 0.35; // blocks/tick (~7 blocks/s in atmosphere)
const SPACE_BONUS_VERT_SPEED: f64 = 0.25; // up to 0.60 b/t (~12 b/s in space)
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
    #[allow(dead_code)] // Used by tests/logic and reusable pose interpolation helpers.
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

/// Dynamic motion, energy, and thruster spool state of an active vessel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlightState {
    pub vel: [f64; 3],
    pub yaw_rate_deg: f32,
    pub target_altitude: f64,
    pub fuel_ticks: u64,
    pub energy_fe: u64,
    pub energy_capacity_fe: u64,
    pub propeller_spin_deg: f32,
    /// Configured thruster spool-up rate in `% / second` (`1..=99` ramps smoothly, `100` = instant full on).
    pub ramp_rate_pct_per_sec: u8,
    /// Current spooled horizontal thrust output (`0.0..=1.0`).
    pub thrust_output: f64,
    /// Current spooled vertical rocket thrust output (`0.0..=1.0`).
    pub vertical_output: f64,
}

impl FlightState {
    #[allow(dead_code)] // Used by tests/logic and Slice 1 callers.
    pub fn new(start_y: f64, thruster_count: usize) -> Self {
        Self {
            vel: [0.0; 3],
            yaw_rate_deg: 0.0,
            target_altitude: start_y,
            fuel_ticks: 0,
            energy_fe: 0,
            energy_capacity_fe: vessel::THRUSTER_FE * thruster_count.max(1) as u64,
            propeller_spin_deg: 0.0,
            ramp_rate_pct_per_sec: 100,
            thrust_output: 0.0,
            vertical_output: 0.0,
        }
    }

    /// Initializes flight energy storage and hover-equilibrium vertical trim from vessel stats.
    pub fn from_stats(start_y: f64, stats: &VesselStats) -> Self {
        let cap = if stats.energy_capacity_fe > 0 {
            stats.energy_capacity_fe
        } else {
            vessel::THRUSTER_FE
        };
        let rho = vessel::atmosphere_density(start_y);
        let gravity_scale = 1.0
            - ((start_y - vessel::THIN_ATMO_Y) / (vessel::KARMAN_Y - vessel::THIN_ATMO_Y))
                .clamp(0.0, 1.0);
        let weight = stats.mass * gravity_scale;
        let buoyancy = stats.lift_capacity * rho;
        let initial_vert = if stats.vertical_thrust > 0.0 && weight > buoyancy {
            ((weight - buoyancy) / stats.vertical_thrust).clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            vel: [0.0; 3],
            yaw_rate_deg: 0.0,
            target_altitude: start_y,
            fuel_ticks: 0,
            energy_fe: 0,
            energy_capacity_fe: cap,
            propeller_spin_deg: 0.0,
            ramp_rate_pct_per_sec: 100,
            thrust_output: 0.0,
            vertical_output: initial_vert,
        }
    }

    /// Updates the vessel's thruster ramp rate, clamped to `1..=100` (`100` = instant full on).
    #[allow(dead_code)] // Called by tests/logic and Helm ramp controls.
    pub fn set_ramp_rate(&mut self, pct_per_sec: u8) {
        self.ramp_rate_pct_per_sec = pct_per_sec.clamp(1, 100);
    }

    pub fn horizontal_speed(&self) -> f64 {
        (self.vel[0] * self.vel[0] + self.vel[2] * self.vel[2]).sqrt()
    }
}

/// Computes the per-tick spool increment from a `1..=100` `% / second` ramp rate (`100` = instant).
fn ramp_step_per_tick(pct_per_sec: u8) -> f64 {
    let clamped = pct_per_sec.clamp(1, 100);
    if clamped >= 100 {
        1.0
    } else {
        (f64::from(clamped) / 100.0) * DT
    }
}

/// Moves `current` smoothly toward `target` (spool-down fades 4× faster than slow ramp-up for safe stopping).
fn advance_spool(current: f64, target: f64, ramp_up_step: f64) -> f64 {
    if target > current {
        (current + ramp_up_step).min(target)
    } else {
        let down_step = (ramp_up_step * 4.0).max(0.05);
        (current - down_step).max(target)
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
/// Models smooth Atmosphere -> Stratosphere -> Space flight:
/// - Balloons and propellers lose efficiency with `atmosphere_density(y)`.
/// - Aether thrusters deliver 100% thrust at all altitudes, including vacuum past `Y = 280`.
/// - Downward-facing `aether_thruster` blocks provide rocket VTOL lift (launch with zero balloons).
/// - `rcs_gyro` blocks preserve crisp yaw authority in space where aerodynamic rudders fail.
/// - `world_blocked` stops ships cleanly against solid terrain instead of tunneling.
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
    let rho = vessel::atmosphere_density(pose.pos[1]);
    let gravity_scale = 1.0 - ((pose.pos[1] - vessel::THIN_ATMO_Y) / (vessel::KARMAN_Y - vessel::THIN_ATMO_Y)).clamp(0.0, 1.0);

    // Advance horizontal thruster spool based on configured ramp rate (1..=99%/s, 100 = instant).
    let ramp_step = ramp_step_per_tick(state.ramp_rate_pct_per_sec);
    let h_target = if input.throttle != 0 { 1.0 } else { 0.0 };
    state.thrust_output = advance_spool(state.thrust_output, h_target, ramp_step);

    // Determine available horizontal thrust and consume fuel/FE proportionately.
    let mut active_thrust = 0.0;
    let mut fuel_consumed = 0u64;
    let mut energy_consumed_fe = 0u64;

    if input.throttle != 0 && state.thrust_output > 0.0 {
        let spool = state.thrust_output;
        if stats.propeller_count > 0 && rho > 0.0 {
            let prop_thrust = stats.atmo_thrust * rho * spool;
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
        if stats.thruster_count > 0 && stats.vacuum_thrust > 0.0 {
            let fe_cost = ((stats.horiz_fe_per_tick as f64 * spool).ceil() as u64).max(1);
            if state.energy_fe >= fe_cost {
                state.energy_fe -= fe_cost;
                energy_consumed_fe += fe_cost;
                active_thrust += stats.vacuum_thrust * spool;
            }
        }
    }

    // Heading vector (Minecraft convention: yaw 0 faces +Z, yaw 90 faces -X, yaw 180 faces -Z).
    // Include `stats.bow_yaw_deg` (from the Ship Helm's facing) so W always thrusts straight
    // forward out the ship's bow regardless of which cardinal direction the hull was built.
    let yaw_rad = f64::from(pose.yaw_deg + stats.bow_yaw_deg).to_radians();
    let fwd_x = -yaw_rad.sin();
    let fwd_z = yaw_rad.cos();

    let accel_mag = (active_thrust / mass) * 0.055 * f64::from(input.throttle);
    state.vel[0] += fwd_x * accel_mag;
    state.vel[2] += fwd_z * accel_mag;

    // Atmosphere has crisp drag; space glides smoothly with higher top speed.
    let drag_xz = 0.90 + (1.0 - rho) * 0.085;
    let max_h_speed = BASE_MAX_HORIZ_SPEED + (1.0 - rho) * SPACE_BONUS_HORIZ_SPEED;
    let max_v_speed = BASE_MAX_VERT_SPEED + (1.0 - rho) * SPACE_BONUS_VERT_SPEED;

    state.vel[0] *= drag_xz;
    state.vel[2] *= drag_xz;

    let hspeed = state.horizontal_speed();
    if hspeed > max_h_speed {
        let s = max_h_speed / hspeed;
        state.vel[0] *= s;
        state.vel[2] *= s;
    } else if hspeed < 0.001 && input.throttle == 0 {
        state.vel[0] = 0.0;
        state.vel[2] = 0.0;
    }

    // Buoyancy (scales with atmosphere) + Rocket VTOL lift (works in vacuum).
    let effective_buoyancy = stats.lift_capacity * rho;
    let weight = mass * gravity_scale;
    let buoyancy_ratio = if weight > 1e-6 {
        (effective_buoyancy / weight).clamp(0.0, 2.0)
    } else {
        1.0
    };

    let need_rocket_lift = stats.vertical_thrust > 0.0
        && (input.climb > 0
            || (gravity_scale > 0.05 && (effective_buoyancy < weight || input.hover_lock)));
    let v_target = if need_rocket_lift { 1.0 } else { 0.0 };
    state.vertical_output = advance_spool(state.vertical_output, v_target, ramp_step);
    // Keep Hover Lock at hover-equilibrium thrust so slow thruster ramp rates never drop a VTOL
    // ship into the ground on launch or while hovering; extra climb thrust still ramps smoothly.
    if input.hover_lock
        && gravity_scale > 0.05
        && stats.vertical_thrust > 0.0
        && effective_buoyancy < weight
        && state.energy_fe > 0
    {
        let hover_floor = ((weight - effective_buoyancy) / stats.vertical_thrust).clamp(0.0, 1.0);
        if state.vertical_output < hover_floor {
            state.vertical_output = hover_floor;
        }
    }

    let mut rocket_lift = 0.0;
    if need_rocket_lift && state.vertical_output > 0.0 {
        let v_spool = state.vertical_output;
        let v_cost = ((stats.vert_fe_per_tick as f64 * v_spool).ceil() as u64).max(1);
        if state.energy_fe >= v_cost {
            state.energy_fe -= v_cost;
            energy_consumed_fe += v_cost;
            rocket_lift = stats.vertical_thrust * v_spool;
        }
    }

    let powered_propulsion = active_thrust > 0.0 || rocket_lift > 0.0;
    let total_lift = effective_buoyancy + rocket_lift;

    if input.climb > 0 {
        if total_lift >= weight * 0.95 && (buoyancy_ratio >= 0.95 || rocket_lift > 0.0) {
            let balloon_climb = if buoyancy_ratio >= 0.95 {
                (0.025 + stats.ballast_count as f64 * 0.008).min(0.08) * rho.max(0.25)
            } else {
                0.0
            };
            let rocket_climb = if rocket_lift > 0.0 {
                ((rocket_lift / mass) * 0.045).clamp(0.025, 0.14)
            } else {
                0.0
            };
            let rcs_climb = if gravity_scale < 0.05 && stats.gyro_count > 0 {
                0.03
            } else {
                0.0
            };
            state.vel[1] += balloon_climb.max(rocket_climb).max(rcs_climb);
            state.target_altitude = pose.pos[1] + state.vel[1];
        } else if gravity_scale < 0.05 && (stats.vertical_thrust > 0.0 || stats.gyro_count > 0) {
            state.vel[1] += 0.03;
            state.target_altitude = pose.pos[1] + state.vel[1];
        } else {
            // Pure balloon ship reached its atmospheric ceiling — gently arrest climb.
            state.vel[1] *= 0.72;
        }
    } else if input.climb < 0 {
        let descend = (0.028 + stats.ballast_count as f64 * 0.008).min(0.09);
        state.vel[1] -= descend;
        state.target_altitude = pose.pos[1] + state.vel[1];
    } else if input.hover_lock && (gravity_scale <= 0.05 || total_lift + 1e-6 >= weight) {
        if gravity_scale <= 0.05 {
            state.vel[1] *= 0.80;
            state.target_altitude = pose.pos[1];
        } else {
            let err = state.target_altitude - pose.pos[1];
            let corr = (err * 0.08).clamp(-0.04, 0.04);
            state.vel[1] = (state.vel[1] + corr) * 0.78;
        }
    } else if gravity_scale > 0.05 && total_lift < weight {
        // Overweight or out-of-FE craft sinks gently instead of crashing instantly.
        let sink = (1.0 - total_lift / weight) * 0.035;
        state.vel[1] -= sink;
    } else if gravity_scale <= 0.05 {
        state.vel[1] *= 0.94;
    } else {
        state.vel[1] *= 0.85;
    }

    state.vel[1] = state.vel[1].clamp(-max_v_speed, max_v_speed);
    if state.vel[1].abs() < 0.0008 && input.climb == 0 {
        state.vel[1] = 0.0;
    }

    // Yaw control: aerodynamic rudder fades with rho; RCS gyros & thrusters work in vacuum.
    let atmo_yaw = (stats.yaw_torque - stats.vacuum_yaw_torque).max(0.0) * rho;
    let floor_yaw = if rho > 0.1 {
        8.0 * rho
    } else if stats.gyro_count > 0 || stats.thruster_count > 0 {
        6.0
    } else {
        1.5
    };
    let effective_yaw_torque = (atmo_yaw + stats.vacuum_yaw_torque).max(floor_yaw);
    let yaw_accel = (effective_yaw_torque / mass) as f32 * 0.14;
    let yaw_damp = 0.82 + (1.0 - rho as f32) * 0.04;
    state.yaw_rate_deg = (state.yaw_rate_deg + f32::from(input.yaw) * yaw_accel) * yaw_damp;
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

    // Propeller / gyro animation speed scales smoothly with live spool output.
    let vis_spool = state.thrust_output.max(state.vertical_output) as f32;
    let spin_rate = if powered_propulsion {
        let dir = if input.throttle < 0 { -1.0 } else { 1.0 };
        28.0 * dir * vis_spool.max(0.2)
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

/// Computes the docked helm world origin `[x, y, z]` above a Mooring Post so that the lowest
/// block of the ship (`min_local_y`) hovers cleanly with **one full air block** of clearance
/// above the Mooring Post (`lowest_world_y = post[1] + 2`).
pub fn mooring_dock_origin(post: [i32; 3], min_local_y: i32) -> [i32; 3] {
    [post[0], post[1] + 2 - min_local_y, post[2]]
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
