//! Client-side ship renderer using `BlockEntityDrawContext::block` + `rotate_about` + `translate`.

use crate::game::{lock, parse_state_string};
use crate::sim::physics::VesselPose;
use crate::sim::vessel::{ID_PROPELLER, VesselBlock};
use mod_api::{BlockEntityDrawContext, ClientHost};
use std::collections::BTreeMap;
use std::sync::Mutex;

/// Compact client mirror of a flying vessel synced from the server.
#[derive(Clone, Debug)]
pub struct ClientVessel {
    pub id: String,
    pub anchor_cell: [i32; 3],
    pub pose: VesselPose,
    pub propeller_spin_deg: f32,
    pub blocks: Vec<VesselBlock>,
    pub min_local: [i32; 3],
    pub max_local: [i32; 3],
}

static CLIENT_VESSELS: Mutex<BTreeMap<String, ClientVessel>> = Mutex::new(BTreeMap::new());

pub fn upsert(vessel: ClientVessel) {
    lock(&CLIENT_VESSELS).insert(vessel.id.clone(), vessel);
}

pub fn remove(ship_id: &str) {
    lock(&CLIENT_VESSELS).remove(ship_id);
}

pub fn all() -> Vec<ClientVessel> {
    lock(&CLIENT_VESSELS).values().cloned().collect()
}

pub fn at_anchor(pos: [i32; 3]) -> Option<ClientVessel> {
    lock(&CLIENT_VESSELS)
        .values()
        .find(|v| v.anchor_cell == pos)
        .cloned()
}

/// Widens the anchor block entity's render bounding box to cover the entire hull.
pub fn expand_bounds(pos: [i32; 3], bounds: &mut [f32; 6]) {
    let Some(v) = at_anchor(pos) else {
        return;
    };
    let pad = 4.0f32;
    bounds[0] = bounds[0].min(v.min_local[0] as f32 - pad);
    bounds[1] = bounds[1].min(v.min_local[1] as f32 - pad);
    bounds[2] = bounds[2].min(v.min_local[2] as f32 - pad);
    bounds[3] = bounds[3].max(v.max_local[0] as f32 + 1.0 + pad);
    bounds[4] = bounds[4].max(v.max_local[1] as f32 + 1.0 + pad);
    bounds[5] = bounds[5].max(v.max_local[2] as f32 + 1.0 + pad);
}

/// Submits every captured block of the vessel anchored at `pos` under interpolated pose.
pub fn submit(host: &dyn ClientHost, pos: [i32; 3], draw: &mut dyn BlockEntityDrawContext) {
    let Some(v) = at_anchor(pos) else {
        return;
    };
    let alpha = f64::from(draw.partial());
    let (interp_pos, yaw, pitch) = v.pose.lerp(alpha);

    let dx = (interp_pos[0] - f64::from(pos[0])) as f32;
    let dy = (interp_pos[1] - f64::from(pos[1])) as f32;
    let dz = (interp_pos[2] - f64::from(pos[2])) as f32;

    draw.push();
    draw.translate([dx, dy, dz]);
    // Rotate around the ship origin (helm center at [0.5, 0.5, 0.5]).
    draw.rotate_about([0.0, 1.0, 0.0], yaw, [0.5, 0.5, 0.5]);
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
        }
        draw.block(key, &prop_pairs);
        draw.pop();
    }
    draw.pop();
}

/// Encodes a compact ship visual/collision sync snapshot for clients.
pub fn encode_sync(
    id: &str,
    anchor: [i32; 3],
    pose: &crate::sim::physics::VesselPose,
    spin_deg: f32,
    blocks: &[VesselBlock],
    min_local: [i32; 3],
    max_local: [i32; 3],
) -> Vec<u8> {
    let mut s = String::with_capacity(128 + blocks.len() * 28);
    // Header line: id|ax,ay,az|px,py,pz|ppx,ppy,ppz|yaw,pyaw,pitch,ppitch,spin|min|max
    s.push_str(&format!(
        "{id}|{},{},{}|{:.4},{:.4},{:.4}|{:.4},{:.4},{:.4}|{:.3},{:.3},{:.3},{:.3},{:.2}|{},{},{}|{},{},{}\n",
        anchor[0], anchor[1], anchor[2],
        pose.pos[0], pose.pos[1], pose.pos[2],
        pose.prev_pos[0], pose.prev_pos[1], pose.prev_pos[2],
        pose.yaw_deg, pose.prev_yaw_deg, pose.pitch_deg, pose.prev_pitch_deg, spin_deg,
        min_local[0], min_local[1], min_local[2],
        max_local[0], max_local[1], max_local[2],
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

/// Decodes a compact ship visual/collision sync snapshot received on the client.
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
        pose,
        propeller_spin_deg,
        blocks,
        min_local,
        max_local,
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
