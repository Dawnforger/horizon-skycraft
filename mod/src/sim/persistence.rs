//! Compact deterministic binary codec for persisting vessels outside chunk NBT.

use super::physics::{FlightState, VesselPose};
use super::vessel::{SignalLinkEntry, SignalMode, VesselBlock, VesselStats, compute_stats};
use std::collections::BTreeMap;
use std::io;

const RECORD_MAGIC: [u8; 4] = *b"SHP1";
const RECORD_VERSION: u16 = 3;

/// Complete world-level persistent record of an active flying airship or starship.
#[derive(Clone, Debug, PartialEq)]
pub struct VesselRecord {
    pub id: String,
    pub name: String,
    pub owner_uuid: String,
    pub owner_name: String,
    pub dimension: String,
    pub anchor_cell: [i32; 3],
    pub pose: VesselPose,
    pub flight: FlightState,
    pub hover_lock: bool,
    pub blocks: Vec<VesselBlock>,
    pub stats: VesselStats,
    pub signal_links: Vec<SignalLinkEntry>,
}

impl VesselRecord {
    /// Constructs a new record and recomputes authoritative physical stats.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: String,
        name: String,
        owner_uuid: String,
        owner_name: String,
        dimension: String,
        anchor_cell: [i32; 3],
        pose: VesselPose,
        flight: FlightState,
        hover_lock: bool,
        blocks: Vec<VesselBlock>,
    ) -> Self {
        let stats = compute_stats(&blocks);
        Self {
            id,
            name,
            owner_uuid,
            owner_name,
            dimension,
            anchor_cell,
            pose,
            flight,
            hover_lock,
            blocks,
            stats,
            signal_links: Vec::new(),
        }
    }

    /// Encodes the vessel record deterministically into compact binary bytes.
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        let mut out = Vec::with_capacity(256 + self.blocks.len() * 24);
        out.extend_from_slice(&RECORD_MAGIC);
        out.extend_from_slice(&RECORD_VERSION.to_le_bytes());

        put_str(&mut out, &self.id)?;
        put_str(&mut out, &self.name)?;
        put_str(&mut out, &self.owner_uuid)?;
        put_str(&mut out, &self.owner_name)?;
        put_str(&mut out, &self.dimension)?;
        put_i32_3(&mut out, self.anchor_cell);

        put_f64_3(&mut out, self.pose.pos);
        put_f64_3(&mut out, self.pose.prev_pos);
        out.extend_from_slice(&self.pose.yaw_deg.to_le_bytes());
        out.extend_from_slice(&self.pose.prev_yaw_deg.to_le_bytes());
        out.extend_from_slice(&self.pose.pitch_deg.to_le_bytes());
        out.extend_from_slice(&self.pose.prev_pitch_deg.to_le_bytes());

        put_f64_3(&mut out, self.flight.vel);
        out.extend_from_slice(&self.flight.yaw_rate_deg.to_le_bytes());
        out.extend_from_slice(&self.flight.target_altitude.to_le_bytes());
        out.extend_from_slice(&self.flight.fuel_ticks.to_le_bytes());
        out.extend_from_slice(&self.flight.energy_fe.to_le_bytes());
        out.extend_from_slice(&self.flight.energy_capacity_fe.to_le_bytes());
        out.extend_from_slice(&self.flight.propeller_spin_deg.to_le_bytes());
        out.push(u8::from(self.hover_lock));

        // Build deterministic block palette `(block_id, properties)` to avoid repeating strings.
        let mut palette: Vec<(String, BTreeMap<String, String>)> = Vec::new();
        let mut palette_idx: BTreeMap<(String, BTreeMap<String, String>), u32> = BTreeMap::new();
        for b in &self.blocks {
            let key = (b.block_id.clone(), b.properties.clone());
            palette_idx.entry(key.clone()).or_insert_with(|| {
                let idx = palette.len() as u32;
                palette.push(key);
                idx
            });
        }

        put_u32(&mut out, palette.len() as u32);
        for (bid, props) in &palette {
            put_str(&mut out, bid)?;
            put_u32(&mut out, props.len() as u32);
            for (k, v) in props {
                put_str(&mut out, k)?;
                put_str(&mut out, v)?;
            }
        }

        put_u32(&mut out, self.blocks.len() as u32);
        for b in &self.blocks {
            put_i32_3(&mut out, b.local);
            let idx = palette_idx[&(b.block_id.clone(), b.properties.clone())];
            put_u32(&mut out, idx);
            match &b.be_nbt {
                Some(bytes) => {
                    out.push(1);
                    put_bytes(&mut out, bytes)?;
                }
                None => out.push(0),
            }
            put_u32(&mut out, b.shape_boxes.len() as u32);
            for s in &b.shape_boxes {
                for &v in s {
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
        }

        // v2 tail: slotted Signal Link entries.
        put_u32(&mut out, self.signal_links.len() as u32);
        for link in &self.signal_links {
            out.push(link.slot);
            put_i32_3(&mut out, link.target_world);
            put_i32_3(&mut out, link.target_face);
            match link.local_pos {
                Some(lp) => {
                    out.push(1);
                    put_i32_3(&mut out, lp);
                }
                None => out.push(0),
            }
            put_str(&mut out, &link.block_id)?;
            put_str(&mut out, &link.label)?;
            put_str(&mut out, &link.key)?;
            out.push(link.mode.as_u8());
            out.push(u8::from(link.active));
        }

        // v3 tail: per-vessel thruster ramp rate and live spool state.
        out.push(self.flight.ramp_rate_pct_per_sec.clamp(1, 100));
        out.extend_from_slice(&self.flight.thrust_output.to_le_bytes());
        out.extend_from_slice(&self.flight.vertical_output.to_le_bytes());
        Ok(out)
    }

    /// Decodes a vessel record from bytes produced by [`Self::encode`] (supports v1, v2, and v3).
    pub fn decode(bytes: &[u8]) -> io::Result<Self> {
        let mut c = Cursor::new(bytes);
        if c.take_arr::<4>()? != RECORD_MAGIC {
            return Err(invalid("bad vessel magic"));
        }
        let ver = c.take_u16()?;
        if ver == 0 || ver > RECORD_VERSION {
            return Err(invalid("unsupported vessel record version"));
        }

        let id = c.take_str()?;
        let name = c.take_str()?;
        let owner_uuid = c.take_str()?;
        let owner_name = c.take_str()?;
        let dimension = c.take_str()?;
        let anchor_cell = c.take_i32_3()?;

        let pose = VesselPose {
            pos: c.take_f64_3()?,
            prev_pos: c.take_f64_3()?,
            yaw_deg: c.take_f32()?,
            prev_yaw_deg: c.take_f32()?,
            pitch_deg: c.take_f32()?,
            prev_pitch_deg: c.take_f32()?,
        };

        let flight = FlightState {
            vel: c.take_f64_3()?,
            yaw_rate_deg: c.take_f32()?,
            target_altitude: c.take_f64()?,
            fuel_ticks: c.take_u64()?,
            energy_fe: c.take_u64()?,
            energy_capacity_fe: c.take_u64()?,
            propeller_spin_deg: c.take_f32()?,
            ramp_rate_pct_per_sec: 100,
            thrust_output: 0.0,
            vertical_output: 0.0,
        };
        let hover_lock = c.take_u8()? != 0;

        let pal_len = c.take_u32()? as usize;
        if pal_len > 10_000 {
            return Err(invalid("palette too large"));
        }
        let mut palette = Vec::with_capacity(pal_len);
        for _ in 0..pal_len {
            let bid = c.take_str()?;
            let prop_len = c.take_u32()? as usize;
            if prop_len > 128 {
                return Err(invalid("too many block properties"));
            }
            let mut props = BTreeMap::new();
            for _ in 0..prop_len {
                let k = c.take_str()?;
                let v = c.take_str()?;
                props.insert(k, v);
            }
            palette.push((bid, props));
        }

        let blk_len = c.take_u32()? as usize;
        if blk_len > 8192 {
            return Err(invalid("block count too large"));
        }
        let mut blocks = Vec::with_capacity(blk_len);
        for _ in 0..blk_len {
            let local = c.take_i32_3()?;
            let pal_idx = c.take_u32()? as usize;
            let (bid, props) = palette
                .get(pal_idx)
                .ok_or_else(|| invalid("palette index out of bounds"))?;
            let be_nbt = if c.take_u8()? != 0 {
                Some(c.take_bytes()?)
            } else {
                None
            };
            let shape_len = c.take_u32()? as usize;
            if shape_len > 64 {
                return Err(invalid("too many shape boxes"));
            }
            let mut shape_boxes = Vec::with_capacity(shape_len);
            for _ in 0..shape_len {
                shape_boxes.push([
                    c.take_f64()?,
                    c.take_f64()?,
                    c.take_f64()?,
                    c.take_f64()?,
                    c.take_f64()?,
                    c.take_f64()?,
                ]);
            }
            blocks.push(VesselBlock {
                local,
                block_id: bid.clone(),
                properties: props.clone(),
                be_nbt,
                shape_boxes,
            });
        }

        let mut rec = Self::new(
            id,
            name,
            owner_uuid,
            owner_name,
            dimension,
            anchor_cell,
            pose,
            flight,
            hover_lock,
            blocks,
        );

        if ver >= 2 && c.pos < bytes.len() {
            let link_len = c.take_u32()? as usize;
            if link_len > 32 {
                return Err(invalid("too many signal links"));
            }
            let mut links = Vec::with_capacity(link_len);
            for _ in 0..link_len {
                let slot = c.take_u8()?;
                let target_world = c.take_i32_3()?;
                let target_face = c.take_i32_3()?;
                let local_pos = if c.take_u8()? != 0 {
                    Some(c.take_i32_3()?)
                } else {
                    None
                };
                let block_id = c.take_str()?;
                let label = c.take_str()?;
                let key = c.take_str()?;
                let mode = SignalMode::from_u8(c.take_u8()?);
                let active = c.take_u8()? != 0;
                links.push(SignalLinkEntry {
                    slot,
                    target_world,
                    target_face,
                    local_pos,
                    block_id,
                    label,
                    key,
                    mode,
                    active,
                });
            }
            rec.signal_links = links;
        }

        if ver >= 3 && c.pos < bytes.len() {
            rec.flight.ramp_rate_pct_per_sec = c.take_u8()?.clamp(1, 100);
            rec.flight.thrust_output = c.take_f64()?.clamp(0.0, 1.0);
            rec.flight.vertical_output = c.take_f64()?.clamp(0.0, 1.0);
        }
        Ok(rec)
    }
}

fn invalid(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_i32_3(out: &mut Vec<u8>, v: [i32; 3]) {
    for x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
}

fn put_f64_3(out: &mut Vec<u8>, v: [f64; 3]) {
    for x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
}

fn put_bytes(out: &mut Vec<u8>, data: &[u8]) -> io::Result<()> {
    let len = u32::try_from(data.len()).map_err(|_| invalid("byte field too large"))?;
    put_u32(out, len);
    out.extend_from_slice(data);
    Ok(())
}

fn put_str(out: &mut Vec<u8>, s: &str) -> io::Result<()> {
    put_bytes(out, s.as_bytes())
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| invalid("cursor overflow"))?;
        if end > self.data.len() {
            return Err(invalid("unexpected EOF"));
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn take_arr<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        self.take(N)?
            .try_into()
            .map_err(|_| invalid("slice length mismatch"))
    }

    fn take_u8(&mut self) -> io::Result<u8> {
        Ok(self.take_arr::<1>()?[0])
    }

    fn take_u16(&mut self) -> io::Result<u16> {
        Ok(u16::from_le_bytes(self.take_arr::<2>()?))
    }

    fn take_u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take_arr::<4>()?))
    }

    fn take_u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take_arr::<8>()?))
    }

    fn take_f32(&mut self) -> io::Result<f32> {
        Ok(f32::from_le_bytes(self.take_arr::<4>()?))
    }

    fn take_f64(&mut self) -> io::Result<f64> {
        Ok(f64::from_le_bytes(self.take_arr::<8>()?))
    }

    fn take_i32_3(&mut self) -> io::Result<[i32; 3]> {
        Ok([
            i32::from_le_bytes(self.take_arr::<4>()?),
            i32::from_le_bytes(self.take_arr::<4>()?),
            i32::from_le_bytes(self.take_arr::<4>()?),
        ])
    }

    fn take_f64_3(&mut self) -> io::Result<[f64; 3]> {
        Ok([self.take_f64()?, self.take_f64()?, self.take_f64()?])
    }

    fn take_bytes(&mut self) -> io::Result<Vec<u8>> {
        let len = self.take_u32()? as usize;
        Ok(self.take(len)?.to_vec())
    }

    fn take_str(&mut self) -> io::Result<String> {
        let b = self.take_bytes()?;
        String::from_utf8(b).map_err(|_| invalid("invalid utf-8"))
    }
}
