//! Oriented bounding box (OBB) transforms, entity carry/collision, and ship-local raycasting.
//!
//! Enables walking on flying/turning decks and clicking onboard Helms or storage mid-flight
//! directly on Horizon 26.4.1 without requiring a custom engine sub-level physics system.

// Raycast and directional transform helpers are verified by tests/logic and wired in Slice 2.
#![allow(dead_code)]

use super::physics::VesselPose;
use super::vessel::VesselBlock;

/// Axis-aligned bounding box `[min_x, min_y, min_z, max_x, max_y, max_z]`.
pub type Aabb = [f64; 6];

/// Rotates a vector around +Y by `yaw_deg` (clockwise when viewed from +Y, matching Minecraft).
fn rot_y(v: [f64; 3], yaw_rad: f64) -> [f64; 3] {
    let (s, c) = yaw_rad.sin_cos();
    [v[0] * c - v[2] * s, v[1], v[0] * s + v[2] * c]
}

/// Transforms a world point into ship-local block coordinates (relative to ship corner `(0,0,0)`).
pub fn world_to_local(world: [f64; 3], origin: [f64; 3], yaw_deg: f32) -> [f64; 3] {
    let rel = [
        world[0] - (origin[0] + 0.5),
        world[1] - origin[1],
        world[2] - (origin[2] + 0.5),
    ];
    let r = rot_y(rel, -f64::from(yaw_deg).to_radians());
    [r[0] + 0.5, r[1], r[2] + 0.5]
}

/// Transforms a ship-local point back into world space.
pub fn local_to_world(local: [f64; 3], origin: [f64; 3], yaw_deg: f32) -> [f64; 3] {
    let rel = [local[0] - 0.5, local[1], local[2] - 0.5];
    let r = rot_y(rel, f64::from(yaw_deg).to_radians());
    [r[0] + origin[0] + 0.5, r[1] + origin[1], r[2] + origin[2] + 0.5]
}

/// Transforms a direction vector from world space to ship-local space.
pub fn world_dir_to_local(dir: [f64; 3], yaw_deg: f32) -> [f64; 3] {
    rot_y(dir, -f64::from(yaw_deg).to_radians())
}

/// Transforms a direction vector from ship-local space to world space.
pub fn local_dir_to_world(dir: [f64; 3], yaw_deg: f32) -> [f64; 3] {
    rot_y(dir, f64::from(yaw_deg).to_radians())
}

/// Outcome of colliding an entity against a moving vessel for one tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EntityCollisionResult {
    /// Adjusted entity feet center position in world space.
    pub position: [f64; 3],
    /// Adjusted entity velocity in world space.
    pub velocity: [f64; 3],
    /// True when the entity is supported by a ship deck block.
    pub on_ship_ground: bool,
    /// True when any displacement/velocity change occurred.
    pub touched: bool,
}

/// Resolves an entity's motion against a moving/rotating vessel deck.
///
/// The entity center `[x, y, z]` is at its feet `(x, min_y, z)`. `half_width` is half its
/// horizontal bounding box width (player = `0.3`), `height` is its height (player = `1.8`).
pub fn collide_entity_with_vessel(
    entity_pos: [f64; 3],
    entity_vel: [f64; 3],
    half_width: f64,
    height: f64,
    max_up_step: f64,
    pose: &VesselPose,
    blocks: &[VesselBlock],
) -> EntityCollisionResult {
    // 1. Carry delta: where the point the entity stood on last tick has moved to this tick.
    let prev_local = world_to_local(entity_pos, pose.prev_pos, pose.prev_yaw_deg);
    let carried_world = local_to_world(prev_local, pose.pos, pose.yaw_deg);
    let carry_delta = [
        carried_world[0] - entity_pos[0],
        carried_world[1] - entity_pos[1],
        carried_world[2] - entity_pos[2],
    ];

    // Check if the entity was already standing on the deck (generous 0.35 block tolerance catches
    // a full vanilla gravity tick while ignoring active upward jumps).
    let was_standing = entity_vel[1] <= 0.12
        && is_supported_in_local(prev_local, half_width, blocks, 0.35);
    let mut pos = if was_standing {
        carried_world
    } else {
        entity_pos
    };
    let mut vel = entity_vel;
    let mut touched = was_standing
        && (carry_delta[0].abs() > 1e-6
            || carry_delta[1].abs() > 1e-6
            || carry_delta[2].abs() > 1e-6);

    // 2. Transform into current ship-local space and resolve AABB overlaps against local shapes.
    let mut local_pos = world_to_local(pos, pose.pos, pose.yaw_deg);
    let mut on_ship_ground = false;

    for block in blocks {
        let bx = f64::from(block.local[0]);
        let by = f64::from(block.local[1]);
        let bz = f64::from(block.local[2]);
        let shapes: &[[f64; 6]] = if block.shape_boxes.is_empty() {
            &[[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]
        } else {
            &block.shape_boxes
        };
        for s in shapes {
            let bmin = [bx + s[0], by + s[1], bz + s[2]];
            let bmax = [bx + s[3], by + s[4], bz + s[5]];

            let emin = [local_pos[0] - half_width, local_pos[1], local_pos[2] - half_width];
            let emax = [
                local_pos[0] + half_width,
                local_pos[1] + height,
                local_pos[2] + half_width,
            ];

            if emax[0] <= bmin[0]
                || emin[0] >= bmax[0]
                || emax[1] <= bmin[1]
                || emin[1] >= bmax[1]
                || emax[2] <= bmin[2]
                || emin[2] >= bmax[2]
            {
                continue;
            }

            let pen_x_pos = bmax[0] - emin[0];
            let pen_x_neg = emax[0] - bmin[0];
            let pen_y_pos = bmax[1] - emin[1];
            let pen_y_neg = emax[1] - bmin[1];
            let pen_z_pos = bmax[2] - emin[2];
            let pen_z_neg = emax[2] - bmin[2];

            // Support smooth step-up onto slabs/stairs on deck.
            if pen_y_pos > 0.0 && pen_y_pos <= max_up_step && vel[1] <= 0.05 {
                local_pos[1] += pen_y_pos;
                vel[1] = vel[1].max(0.0);
                on_ship_ground = true;
                touched = true;
                continue;
            }

            let min_pen = pen_x_pos
                .min(pen_x_neg)
                .min(pen_y_pos)
                .min(pen_y_neg)
                .min(pen_z_pos)
                .min(pen_z_neg);

            if (min_pen - pen_y_pos).abs() < 1e-9 {
                local_pos[1] += pen_y_pos;
                vel[1] = vel[1].max(0.0);
                on_ship_ground = true;
            } else if (min_pen - pen_y_neg).abs() < 1e-9 {
                local_pos[1] -= pen_y_neg;
                vel[1] = vel[1].min(0.0);
            } else if (min_pen - pen_x_pos).abs() < 1e-9 {
                local_pos[0] += pen_x_pos;
            } else if (min_pen - pen_x_neg).abs() < 1e-9 {
                local_pos[0] -= pen_x_neg;
            } else if (min_pen - pen_z_pos).abs() < 1e-9 {
                local_pos[2] += pen_z_pos;
            } else {
                local_pos[2] -= pen_z_neg;
            }
            touched = true;
        }
    }

    if !on_ship_ground
        && was_standing
        && let Some(deck_top) = support_top_in_local(local_pos, half_width, blocks, 0.35)
    {
        if local_pos[1] > deck_top && (local_pos[1] - deck_top) <= 0.25 {
            local_pos[1] = deck_top;
            touched = true;
        }
        on_ship_ground = true;
        vel[1] = vel[1].max(0.0);
    }

    pos = local_to_world(local_pos, pose.pos, pose.yaw_deg);
    EntityCollisionResult {
        position: pos,
        velocity: vel,
        on_ship_ground,
        touched,
    }
}

fn is_supported_in_local(
    local_pos: [f64; 3],
    half_width: f64,
    blocks: &[VesselBlock],
    tolerance: f64,
) -> bool {
    support_top_in_local(local_pos, half_width, blocks, tolerance).is_some()
}

fn support_top_in_local(
    local_pos: [f64; 3],
    half_width: f64,
    blocks: &[VesselBlock],
    tolerance: f64,
) -> Option<f64> {
    let emin_x = local_pos[0] - half_width;
    let emax_x = local_pos[0] + half_width;
    let emin_z = local_pos[2] - half_width;
    let emax_z = local_pos[2] + half_width;
    let mut best_top: Option<f64> = None;
    for block in blocks {
        let bx = f64::from(block.local[0]);
        let by = f64::from(block.local[1]);
        let bz = f64::from(block.local[2]);
        let shapes: &[[f64; 6]] = if block.shape_boxes.is_empty() {
            &[[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]
        } else {
            &block.shape_boxes
        };
        for s in shapes {
            let top = by + s[4];
            let gap = local_pos[1] - top;
            if gap >= -0.05
                && gap <= tolerance
                && emax_x > bx + s[0]
                && emin_x < bx + s[3]
                && emax_z > bz + s[2]
                && emin_z < bz + s[5]
            {
                best_top = Some(best_top.map_or(top, |cur| cur.max(top)));
            }
        }
    }
    best_top
}

/// Ray hit against a block inside a flying vessel.
#[derive(Clone, Debug, PartialEq)]
pub struct VesselRayHit {
    pub local_pos: [i32; 3],
    pub block_id: String,
    pub distance: f64,
}

/// Casts a world-space ray against all collision boxes of a vessel, returning the closest hit.
pub fn raycast_vessel(
    eye_world: [f64; 3],
    dir_world: [f64; 3],
    max_dist: f64,
    pose: &VesselPose,
    blocks: &[VesselBlock],
) -> Option<VesselRayHit> {
    let origin = world_to_local(eye_world, pose.pos, pose.yaw_deg);
    let dlen = (dir_world[0] * dir_world[0]
        + dir_world[1] * dir_world[1]
        + dir_world[2] * dir_world[2])
        .sqrt();
    if dlen < 1e-9 {
        return None;
    }
    let dir = world_dir_to_local(
        [dir_world[0] / dlen, dir_world[1] / dlen, dir_world[2] / dlen],
        pose.yaw_deg,
    );

    let mut best: Option<VesselRayHit> = None;
    for block in blocks {
        let bx = f64::from(block.local[0]);
        let by = f64::from(block.local[1]);
        let bz = f64::from(block.local[2]);
        let shapes: &[[f64; 6]] = if block.shape_boxes.is_empty() {
            &[[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]
        } else {
            &block.shape_boxes
        };
        for s in shapes {
            let bmin = [bx + s[0], by + s[1], bz + s[2]];
            let bmax = [bx + s[3], by + s[4], bz + s[5]];
            if let Some(t) = ray_aabb(origin, dir, bmin, bmax, max_dist)
                && best.as_ref().is_none_or(|cur| t < cur.distance)
            {
                best = Some(VesselRayHit {
                    local_pos: block.local,
                    block_id: block.block_id.clone(),
                    distance: t,
                });
            }
        }
    }
    best
}

fn ray_aabb(origin: [f64; 3], dir: [f64; 3], bmin: [f64; 3], bmax: [f64; 3], max_t: f64) -> Option<f64> {
    let mut tmin = 0.0f64;
    let mut tmax = max_t;
    for i in 0..3 {
        if dir[i].abs() < 1e-9 {
            if origin[i] < bmin[i] || origin[i] > bmax[i] {
                return None;
            }
        } else {
            let inv = 1.0 / dir[i];
            let mut t1 = (bmin[i] - origin[i]) * inv;
            let mut t2 = (bmax[i] - origin[i]) * inv;
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            tmin = tmin.max(t1);
            tmax = tmax.min(t2);
            if tmin > tmax {
                return None;
            }
        }
    }
    (tmin >= 0.0 && tmin <= max_t).then_some(tmin)
}
