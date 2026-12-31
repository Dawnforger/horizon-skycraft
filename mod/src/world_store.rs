//! World-level O(1) append-log store for active airships (`world/skycraft/ships/<id>.bin`).
//!
//! Keeps ships completely out of chunk NBT (matching Occultism's storage design) and handles
//! automatic persistence, crash recovery, reload, and safe anchor migration across chunk bounds.

use crate::game::lock;
use crate::sim::persistence::VesselRecord;
use crate::sim::physics::PilotInput;
use crate::toolkit::append_store::{self, AppendLog};
use mod_api::ServerHost;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

const STORE_EXT: &str = "bin";
const DOCKED_MAGIC: [u8; 4] = *b"DKS1";
const FLUSH_INTERVAL_TICKS: u64 = 20;

/// One active vessel kept in memory with its backing append-log file.
pub struct ActiveVessel {
    pub record: VesselRecord,
    pub log: Option<AppendLog>,
    pub pilot_uuid: Option<u128>,
    pub input: PilotInput,
    pub dirty: bool,
    pub ticks_since_flush: u64,
}

type GroundedEntry = (bool, [f64; 3], u64);

/// Shared mod state across hooks, parts, and payload handlers.
#[derive(Default)]
pub struct SkycraftState {
    next_seq: AtomicU64,
    pub vessels: Mutex<BTreeMap<String, ActiveVessel>>,
    pub mooring_posts: Mutex<BTreeSet<[i32; 3]>>,
    pub docked_energy: Mutex<BTreeMap<[i32; 3], u64>>,
    pub docked_fuel: Mutex<BTreeMap<[i32; 3], u64>>,
    docked_log: Mutex<Option<AppendLog>>,
    docked_dirty: Mutex<bool>,
    pub loaded_world: Mutex<Option<PathBuf>>,
    pub grounded_players: Mutex<BTreeMap<u128, GroundedEntry>>,
    pub server_tick: AtomicU64,
}

impl SkycraftState {
    pub fn ship_dir(host: &dyn ServerHost) -> Option<PathBuf> {
        Some(host.world_dir()?.join("skycraft").join("ships"))
    }

    pub fn docked_store_path(host: &dyn ServerHost) -> Option<PathBuf> {
        Some(host.world_dir()?.join("skycraft").join("docked_state.bin"))
    }

    pub fn new_ship_id(&self, host: &dyn ServerHost) -> String {
        let base = self.next_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let t = self.server_tick.load(Ordering::Relaxed);
        let candidate = format!("ship-{t:x}-{base:04x}");
        if append_store::valid_id(&candidate) {
            let _ = host;
            candidate
        } else {
            format!("ship-{base}")
        }
    }

    /// Loads every persisted vessel record and docked energy/fuel state once per world session.
    pub fn ensure_loaded(&self, host: &dyn ServerHost) {
        let Some(dir) = Self::ship_dir(host) else {
            return;
        };
        {
            let mut lw = lock(&self.loaded_world);
            if lw.as_ref() == Some(&dir) {
                return;
            }
            *lw = Some(dir.clone());
        }

        if let Some(docked_path) = Self::docked_store_path(host)
            && let Ok((log, frames)) = AppendLog::open_and_read(docked_path)
        {
            if let Some(last) = frames.last()
                && let Some((energy, fuel)) = decode_docked_state(last)
            {
                *lock(&self.docked_energy) = energy;
                *lock(&self.docked_fuel) = fuel;
            }
            *lock(&self.docked_log) = Some(log);
            *lock(&self.docked_dirty) = false;
        }

        let ids = append_store::list_store_ids(&dir, STORE_EXT).unwrap_or_default();
        let mut map = lock(&self.vessels);
        map.clear();
        for id in ids {
            let Some(path) = append_store::safe_store_path(&dir, &id, STORE_EXT) else {
                continue;
            };
            let Ok((log, frames)) = AppendLog::open_and_read(path) else {
                continue;
            };
            if let Some(last) = frames.last()
                && let Ok(record) = VesselRecord::decode(last)
            {
                let input = PilotInput {
                    hover_lock: record.hover_lock,
                    ..PilotInput::default()
                };
                map.insert(
                    record.id.clone(),
                    ActiveVessel {
                        record,
                        log: Some(log),
                        pilot_uuid: None,
                        input,
                        dirty: false,
                        ticks_since_flush: 0,
                    },
                );
            }
        }
    }

    /// Persists a newly assembled vessel immediately and inserts it into the live registry.
    pub fn insert_and_save(&self, host: &dyn ServerHost, record: VesselRecord) -> Result<String, String> {
        let id = record.id.clone();
        if !append_store::valid_id(&id) {
            return Err("invalid ship id".to_owned());
        }
        let log = if let Some(dir) = Self::ship_dir(host) {
            let path = append_store::safe_store_path(&dir, &id, STORE_EXT)
                .ok_or_else(|| "invalid ship store path".to_owned())?;
            let (mut log, _) = AppendLog::open_and_read(path).map_err(|e| e.to_string())?;
            let encoded = record.encode().map_err(|e| e.to_string())?;
            log.append_snapshot(&encoded).map_err(|e| e.to_string())?;
            Some(log)
        } else {
            None
        };
        let input = PilotInput {
            hover_lock: record.hover_lock,
            ..PilotInput::default()
        };
        lock(&self.vessels).insert(
            id.clone(),
            ActiveVessel {
                record,
                log,
                pilot_uuid: None,
                input,
                dirty: false,
                ticks_since_flush: 0,
            },
        );
        Ok(id)
    }

    /// Removes a vessel from memory and deletes its backing log file after safe snap-dock.
    pub fn remove_after_dock(&self, ship_id: &str) {
        if let Some(mut v) = lock(&self.vessels).remove(ship_id)
            && let Some(log) = &mut v.log
        {
            let _ = log.remove_file();
        }
    }

    /// Periodically appends dirty vessels to their world-level logs.
    pub fn flush_dirty(&self) {
        let mut map = lock(&self.vessels);
        for v in map.values_mut() {
            v.ticks_since_flush += 1;
            if v.dirty && v.ticks_since_flush >= FLUSH_INTERVAL_TICKS {
                if let Some(log) = &mut v.log
                    && let Ok(encoded) = v.record.encode()
                {
                    let _ = log.append_snapshot(&encoded);
                }
                v.dirty = false;
                v.ticks_since_flush = 0;
            }
        }
    }

    /// Forces immediate persistence for all dirty vessels (called on docking/shutdown/status changes).
    pub fn flush_one(&self, ship_id: &str) {
        let mut map = lock(&self.vessels);
        if let Some(v) = map.get_mut(ship_id)
            && let Some(log) = &mut v.log
            && let Ok(encoded) = v.record.encode()
        {
            let _ = log.append_snapshot(&encoded);
            v.dirty = false;
            v.ticks_since_flush = 0;
        }
    }

    /// Finds the active vessel anchored at world cell `pos`, if any.
    pub fn vessel_id_at_anchor(&self, pos: [i32; 3]) -> Option<String> {
        lock(&self.vessels)
            .values()
            .find(|v| v.record.anchor_cell == pos)
            .map(|v| v.record.id.clone())
    }

    /// Finds the active vessel currently piloted by player `uuid`, if any.
    #[allow(dead_code)] // Used by Slice 2 mid-flight disconnect/helm safety checks.
    pub fn vessel_id_for_pilot(&self, uuid: u128) -> Option<String> {
        lock(&self.vessels)
            .values()
            .find(|v| v.pilot_uuid == Some(uuid))
            .map(|v| v.record.id.clone())
    }

    /// Returns the nearest registered mooring post within `max_dist` blocks of `pos`.
    pub fn nearest_mooring(&self, pos: [f64; 3], max_dist: f64) -> Option<[i32; 3]> {
        let max_sq = max_dist * max_dist;
        lock(&self.mooring_posts)
            .iter()
            .copied()
            .filter_map(|p| {
                let dx = f64::from(p[0]) + 0.5 - pos[0];
                let dy = f64::from(p[1]) + 0.5 - pos[1];
                let dz = f64::from(p[2]) + 0.5 - pos[2];
                let d2 = dx * dx + dy * dy + dz * dz;
                (d2 <= max_sq).then_some((d2, p))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, p)| p)
    }

    /// Returns `(count, total_blocks)` across all active vessels for op diagnostics.
    pub fn summary(&self) -> (usize, usize) {
        let map = lock(&self.vessels);
        (map.len(), map.values().map(|v| v.record.stats.block_count).sum())
    }

    pub fn get_docked_energy(&self, pos: [i32; 3]) -> u64 {
        lock(&self.docked_energy).get(&pos).copied().unwrap_or(0)
    }

    pub fn add_docked_energy(&self, pos: [i32; 3], amount: u64, cap: u64) -> u64 {
        let mut map = lock(&self.docked_energy);
        let cur = map.get(&pos).copied().unwrap_or(0);
        let room = cap.saturating_sub(cur);
        let added = amount.min(room);
        if added > 0 {
            map.insert(pos, cur + added);
            *lock(&self.docked_dirty) = true;
        }
        added
    }

    pub fn set_docked_energy(&self, pos: [i32; 3], amount: u64) {
        let mut map = lock(&self.docked_energy);
        if amount == 0 {
            if map.remove(&pos).is_some() {
                *lock(&self.docked_dirty) = true;
            }
        } else {
            map.insert(pos, amount);
            *lock(&self.docked_dirty) = true;
        }
    }

    pub fn take_docked_energy(&self, pos: [i32; 3]) -> u64 {
        let taken = lock(&self.docked_energy).remove(&pos).unwrap_or(0);
        if taken > 0 {
            *lock(&self.docked_dirty) = true;
        }
        taken
    }

    pub fn get_docked_fuel(&self, pos: [i32; 3]) -> u64 {
        lock(&self.docked_fuel).get(&pos).copied().unwrap_or(0)
    }

    pub fn add_docked_fuel(&self, pos: [i32; 3], ticks: u64) -> u64 {
        let mut map = lock(&self.docked_fuel);
        let next = map.get(&pos).copied().unwrap_or(0).saturating_add(ticks);
        map.insert(pos, next);
        *lock(&self.docked_dirty) = true;
        next
    }

    pub fn set_docked_fuel(&self, pos: [i32; 3], ticks: u64) {
        let mut map = lock(&self.docked_fuel);
        if ticks == 0 {
            if map.remove(&pos).is_some() {
                *lock(&self.docked_dirty) = true;
            }
        } else {
            map.insert(pos, ticks);
            *lock(&self.docked_dirty) = true;
        }
    }

    pub fn take_docked_fuel(&self, pos: [i32; 3]) -> u64 {
        let taken = lock(&self.docked_fuel).remove(&pos).unwrap_or(0);
        if taken > 0 {
            *lock(&self.docked_dirty) = true;
        }
        taken
    }

    /// Persists docked energy and fuel buffers to `world/skycraft/docked_state.bin` if dirty.
    pub fn save_docked_state(&self) {
        let dirty = {
            let mut d = lock(&self.docked_dirty);
            let prev = *d;
            *d = false;
            prev
        };
        if !dirty {
            return;
        }
        let energy = lock(&self.docked_energy).clone();
        let fuel = lock(&self.docked_fuel).clone();
        let bytes = encode_docked_state(&energy, &fuel);
        if let Some(log) = lock(&self.docked_log).as_mut() {
            let _ = log.append_snapshot(&bytes);
        }
    }
}

pub fn encode_docked_state(
    energy: &BTreeMap<[i32; 3], u64>,
    fuel: &BTreeMap<[i32; 3], u64>,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + (energy.len() + fuel.len()) * 20);
    out.extend_from_slice(&DOCKED_MAGIC);
    out.extend_from_slice(&(energy.len() as u32).to_le_bytes());
    for (pos, val) in energy {
        for c in pos {
            out.extend_from_slice(&c.to_le_bytes());
        }
        out.extend_from_slice(&val.to_le_bytes());
    }
    out.extend_from_slice(&(fuel.len() as u32).to_le_bytes());
    for (pos, val) in fuel {
        for c in pos {
            out.extend_from_slice(&c.to_le_bytes());
        }
        out.extend_from_slice(&val.to_le_bytes());
    }
    out
}

type DockedMaps = (BTreeMap<[i32; 3], u64>, BTreeMap<[i32; 3], u64>);

pub fn decode_docked_state(bytes: &[u8]) -> Option<DockedMaps> {
    if bytes.len() < 8 || bytes[..4] != DOCKED_MAGIC {
        return None;
    }
    let mut idx = 4usize;
    let read_u32 = |b: &[u8], i: &mut usize| -> Option<u32> {
        let end = i.checked_add(4)?;
        let arr: [u8; 4] = b.get(*i..end)?.try_into().ok()?;
        *i = end;
        Some(u32::from_le_bytes(arr))
    };
    let read_i32 = |b: &[u8], i: &mut usize| -> Option<i32> {
        let end = i.checked_add(4)?;
        let arr: [u8; 4] = b.get(*i..end)?.try_into().ok()?;
        *i = end;
        Some(i32::from_le_bytes(arr))
    };
    let read_u64 = |b: &[u8], i: &mut usize| -> Option<u64> {
        let end = i.checked_add(8)?;
        let arr: [u8; 8] = b.get(*i..end)?.try_into().ok()?;
        *i = end;
        Some(u64::from_le_bytes(arr))
    };

    let mut energy = BTreeMap::new();
    let e_count = read_u32(bytes, &mut idx)? as usize;
    if e_count > 65_536 {
        return None;
    }
    for _ in 0..e_count {
        let pos = [
            read_i32(bytes, &mut idx)?,
            read_i32(bytes, &mut idx)?,
            read_i32(bytes, &mut idx)?,
        ];
        energy.insert(pos, read_u64(bytes, &mut idx)?);
    }

    let mut fuel = BTreeMap::new();
    let f_count = read_u32(bytes, &mut idx)? as usize;
    if f_count > 65_536 {
        return None;
    }
    for _ in 0..f_count {
        let pos = [
            read_i32(bytes, &mut idx)?,
            read_i32(bytes, &mut idx)?,
            read_i32(bytes, &mut idx)?,
        ];
        fuel.insert(pos, read_u64(bytes, &mut idx)?);
    }
    Some((energy, fuel))
}
