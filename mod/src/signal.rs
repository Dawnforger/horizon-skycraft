//! Signal Link item pairing, Helm trigger slots, and genuine strength-15 redstone pulse emission.
//!
//! Workflow:
//! 1. Shift-right-click any block (e.g. a Lumen Lance emitter, dispenser, piston, lamp) while
//!    holding `skycraft:signal_link` to bind its coordinates, face, and block ID.
//! 2. Open the Ship Helm GUI -> `Controls & Links` tab -> click `[Insert]` on any of the 6 slots.
//! 3. Assign any trigger keybind and pick `PULSE` (10 ticks) or `TOG` (latch ON/OFF).
//! 4. Press the key while piloting (or click `[TEST]` in the Helm GUI) to fire redstone!

use crate::blocks;
use crate::game::lock;
use crate::keybinds;
use crate::sim::vessel::{
    ID_SIGNAL_PULSE, ITEM_SIGNAL_LINK, MAX_SIGNAL_LINKS, SignalLinkEntry, SignalMode,
};
use crate::world_store::{ActivePulse, SkycraftState};
use mod_api::{
    BlockPart, BlockSignalEvent, BlockUpdateFlags, ClientHost, Compound, Host, IsSignalSourceEvent,
    ItemPart, ItemStack, LevelHost, LevelRef, NeighbourUpdate, PlayerRef, ServerHost, Tag, Text,
    TooltipEvent,
};
use std::sync::Arc;

const PULSE_DURATION_TICKS: u64 = 10;

/// BlockPart attached to the invisible, replaceable `skycraft:signal_pulse` block.
/// Emits a genuine strength-15 redstone signal (weak and direct) to adjacent blocks.
pub struct SignalPulseBlockPart;

#[mod_api::horizon_part]
impl BlockPart for SignalPulseBlockPart {
    fn is_signal_source(&self, _level: &dyn LevelHost, event: &mut IsSignalSourceEvent) {
        event.source = true;
    }

    fn block_signal(&self, _level: &dyn LevelHost, event: &mut BlockSignalEvent) {
        event.signal = 15;
    }
}

/// ItemPart attached to `skycraft:signal_link` for informative hover tooltips.
pub struct SignalLinkItemPart;

#[mod_api::horizon_part]
impl ItemPart for SignalLinkItemPart {
    fn tooltip(&self, host: &dyn ClientHost, event: &mut TooltipEvent<'_>) {
        if let Some((pos, _face, block_id, label)) = read_bound_link(host, event.stack) {
            event.lines.push((
                Text::literal(format!("Bound: {label} ({block_id})")),
                0xFF5CE1E6,
            ));
            event.lines.push((
                Text::literal(format!("Target: ({}, {}, {})", pos[0], pos[1], pos[2])),
                0xFFB8C4D4,
            ));
            event.lines.push((
                Text::literal("Slot into Ship Helm -> Controls & Links"),
                0xFFE3BD62,
            ));
        } else {
            event.lines.push((
                Text::literal("Unbound Signal Link"),
                0xFFB8C4D4,
            ));
            event.lines.push((
                Text::literal("Shift-Right-Click any block to bind"),
                0xFFE3BD62,
            ));
        }
    }
}

type BoundLinkData = ([i32; 3], [i32; 3], String, String);

/// Extracts `(target_pos, target_face, block_id, label)` from a bound `skycraft:signal_link` stack.
pub fn read_bound_link(host: &dyn Host, stack: &ItemStack) -> Option<BoundLinkData> {
    let root = stack.to_nbt(host)?;
    let comps = match root.get(&"components".into()) {
        Some(Tag::Compound(c)) => c,
        _ => return None,
    };
    let custom = match comps.get(&"minecraft:custom_data".into()) {
        Some(Tag::Compound(c)) => c,
        _ => return None,
    };
    let get_i32 = |k: &str| -> Option<i32> {
        match custom.get(&k.into()) {
            Some(Tag::Int(v)) => Some(*v),
            _ => None,
        }
    };
    let get_str = |k: &str| -> Option<String> {
        match custom.get(&k.into()) {
            Some(Tag::String(v)) => Some(v.to_string_lossy()),
            _ => None,
        }
    };
    let pos = [
        get_i32("skycraft_x")?,
        get_i32("skycraft_y")?,
        get_i32("skycraft_z")?,
    ];
    let face = [
        get_i32("skycraft_fx").unwrap_or(0),
        get_i32("skycraft_fy").unwrap_or(1),
        get_i32("skycraft_fz").unwrap_or(0),
    ];
    let block_id = get_str("skycraft_block")?;
    let label = get_str("skycraft_label").unwrap_or_else(|| short_block_label(&block_id));
    Some((pos, face, block_id, label))
}

/// Compact readable label from a namespaced block ID (`lumenlance:emitter` → `emitter`).
pub fn short_block_label(block_id: &str) -> String {
    let base = block_id.split_once(':').map_or(block_id, |(_, name)| name);
    let clean = base.replace('_', " ");
    let mut chars = clean.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Block".to_owned(),
    }
}

fn build_bound_patch(
    pos: [i32; 3],
    face: [i32; 3],
    block_id: &str,
    label: &str,
) -> Compound {
    let mut custom = Compound::new();
    custom.insert("skycraft_x".into(), Tag::Int(pos[0]));
    custom.insert("skycraft_y".into(), Tag::Int(pos[1]));
    custom.insert("skycraft_z".into(), Tag::Int(pos[2]));
    custom.insert("skycraft_fx".into(), Tag::Int(face[0]));
    custom.insert("skycraft_fy".into(), Tag::Int(face[1]));
    custom.insert("skycraft_fz".into(), Tag::Int(face[2]));
    custom.insert("skycraft_block".into(), Tag::String(block_id.into()));
    custom.insert("skycraft_label".into(), Tag::String(label.into()));

    let mut patch = Compound::new();
    patch.insert("minecraft:custom_data".into(), Tag::Compound(custom));
    patch.insert(
        "minecraft:custom_name".into(),
        Tag::String(format!("Signal Link: {label}").as_str().into()),
    );
    patch
}

/// Handles Shift + Right-Click with `skycraft:signal_link` on any block to bind it.
pub fn bind_held_link(
    host: &mut dyn ServerHost,
    player_id: u128,
    pos: [i32; 3],
    face: [i32; 3],
) -> bool {
    let Some(player) = host.player(player_id) else {
        return false;
    };
    let Some(level) = player.level(host) else {
        return false;
    };
    let Some(sel) = player.selected_slot(host) else {
        return false;
    };
    let Some(mut stack) = player
        .inventory_slots(host)
        .and_then(|slots| slots.into_iter().find(|(i, _)| *i as usize == sel).map(|(_, s)| s))
    else {
        return false;
    };
    if stack.item().id(host) != ITEM_SIGNAL_LINK {
        return false;
    }

    let raw_state = level
        .block_state(host, pos)
        .and_then(|st| host.block_state_string(st))
        .unwrap_or_else(|| "minecraft:block".to_owned());
    let (block_id, _) = crate::game::parse_state_string(&raw_state);
    let label = short_block_label(&block_id);
    let patch = build_bound_patch(pos, face, &block_id, &label);
    if stack.apply_components(&patch).is_err() {
        return false;
    }
    let _ = player.set_inventory_slot(host, sel as u32, Some(stack));
    let _ = player.tell(
        host,
        Text::literal(format!(
            "Signal Link bound to {label} at ({}, {}, {}). Insert it in Ship Helm -> Controls & Links.",
            pos[0], pos[1], pos[2]
        )),
    );
    true
}

fn make_bound_stack(host: &dyn ServerHost, entry: &SignalLinkEntry) -> Option<ItemStack> {
    let id = mod_api::Identifier::parse(ITEM_SIGNAL_LINK).ok()?;
    let key = host.item_key(&id)?;
    let mut stack = ItemStack::new(key, 1)?;
    let patch = build_bound_patch(
        entry.target_world,
        entry.target_face,
        &entry.block_id,
        &entry.label,
    );
    let _ = stack.apply_components(&patch);
    Some(stack)
}

fn find_bound_link_in_inventory(
    host: &dyn ServerHost,
    player: PlayerRef,
) -> Option<(u32, BoundLinkData)> {
    let slots = player.inventory_slots(host)?;
    let sel = player.selected_slot(host).unwrap_or(0) as u32;
    // Prefer the selected hotbar slot first.
    if let Some((_, s)) = slots.iter().find(|(idx, _)| *idx == sel)
        && s.item().id(host) == ITEM_SIGNAL_LINK
        && let Some(bound) = read_bound_link(host, s)
    {
        return Some((sel, bound));
    }
    for (idx, s) in &slots {
        if s.item().id(host) == ITEM_SIGNAL_LINK
            && let Some(bound) = read_bound_link(host, s)
        {
            return Some((*idx, bound));
        }
    }
    None
}

/// Inserts a bound `skycraft:signal_link` from the player's inventory into a Helm slot.
pub fn insert_link(
    state: &Arc<SkycraftState>,
    host: &mut dyn ServerHost,
    player_id: u128,
    helm_pos: [i32; 3],
    ship_id: &str,
    slot: u8,
) {
    if usize::from(slot) >= MAX_SIGNAL_LINKS {
        return;
    }
    let Some(player) = host.player(player_id) else {
        return;
    };
    let Some(level) = player.level(host) else {
        return;
    };
    let Some((inv_slot, (target_world, target_face, block_id, label))) =
        find_bound_link_in_inventory(host, player)
    else {
        let _ = player.tell(
            host,
            Text::literal("Hold a bound Signal Link (Shift-Right-Click any block first)."),
        );
        return;
    };

    // If slot already holds a link, return it first.
    let existing = take_link_from_store(state, helm_pos, ship_id, slot);
    if let Some(prev) = existing
        && let Some(prev_stack) = make_bound_stack(host, &prev)
    {
        let _ = player.give_stack(host, prev_stack);
    }

    let _ = player.set_inventory_slot(host, inv_slot, None);
    let entry = SignalLinkEntry {
        slot,
        target_world,
        target_face,
        local_pos: None,
        block_id,
        label,
        key: SignalLinkEntry::default_key_for_slot(slot),
        mode: SignalMode::Pulse,
        active: false,
    };
    put_link_in_store(state, helm_pos, ship_id, entry);
    state.save_docked_state();
    if !ship_id.is_empty() {
        state.flush_one(ship_id);
    }

    let sid = (!ship_id.is_empty()).then_some(ship_id);
    let snap = blocks::snapshot_for_helm(state, host, level, helm_pos, sid);
    blocks::send_helm_snapshot(host, player_id, &snap);
}

/// Ejects a slotted Signal Link back into the player's inventory (clearing any active pulse).
pub fn remove_link(
    state: &Arc<SkycraftState>,
    host: &mut dyn ServerHost,
    player_id: u128,
    helm_pos: [i32; 3],
    ship_id: &str,
    slot: u8,
) {
    let Some(player) = host.player(player_id) else {
        return;
    };
    let Some(level) = player.level(host) else {
        return;
    };
    if let Some(entry) = take_link_from_store(state, helm_pos, ship_id, slot) {
        if entry.active {
            clear_pulse_for_target(state, host, level, entry.target_world);
        }
        if let Some(stack) = make_bound_stack(host, &entry) {
            let _ = player.give_stack(host, stack);
        }
        state.save_docked_state();
        if !ship_id.is_empty() {
            state.flush_one(ship_id);
        }
    }
    let sid = (!ship_id.is_empty()).then_some(ship_id);
    let snap = blocks::snapshot_for_helm(state, host, level, helm_pos, sid);
    blocks::send_helm_snapshot(host, player_id, &snap);
}

/// Assigns a normalized key name to a slotted Signal Link.
pub fn bind_link_key(
    state: &Arc<SkycraftState>,
    host: &mut dyn ServerHost,
    player_id: u128,
    helm_pos: [i32; 3],
    ship_id: &str,
    slot: u8,
    raw_key: &str,
) {
    let Some(player) = host.player(player_id) else {
        return;
    };
    let Some(level) = player.level(host) else {
        return;
    };
    let norm = keybinds::normalize_key_name(raw_key);
    mutate_link_in_store(state, helm_pos, ship_id, slot, |e| e.key = norm);
    state.save_docked_state();
    if !ship_id.is_empty() {
        state.flush_one(ship_id);
    }
    let sid = (!ship_id.is_empty()).then_some(ship_id);
    let snap = blocks::snapshot_for_helm(state, host, level, helm_pos, sid);
    blocks::send_helm_snapshot(host, player_id, &snap);
}

/// Switches a slotted Signal Link between `PULSE` (10 ticks) and `TOG` (latching ON/OFF).
pub fn toggle_link_mode(
    state: &Arc<SkycraftState>,
    host: &mut dyn ServerHost,
    player_id: u128,
    helm_pos: [i32; 3],
    ship_id: &str,
    slot: u8,
) {
    let Some(player) = host.player(player_id) else {
        return;
    };
    let Some(level) = player.level(host) else {
        return;
    };
    let mut cleared_target = None;
    mutate_link_in_store(state, helm_pos, ship_id, slot, |e| {
        e.mode = match e.mode {
            SignalMode::Pulse => SignalMode::Toggle,
            SignalMode::Toggle => {
                if e.active {
                    e.active = false;
                    cleared_target = Some(e.target_world);
                }
                SignalMode::Pulse
            }
        };
    });
    if let Some(target) = cleared_target {
        clear_pulse_for_target(state, host, level, target);
    }
    state.save_docked_state();
    if !ship_id.is_empty() {
        state.flush_one(ship_id);
    }
    let sid = (!ship_id.is_empty()).then_some(ship_id);
    let snap = blocks::snapshot_for_helm(state, host, level, helm_pos, sid);
    blocks::send_helm_snapshot(host, player_id, &snap);
}

/// Fires a paired redstone signal (strength 15) on a slotted Signal Link!
/// Works on stationary world blocks (Lumen Lance emitters, dispensers, lamps, pistons...)
/// AND toggles `powered`/`lit` on onboard blocks captured inside a flying vessel.
pub fn trigger_link(
    state: &Arc<SkycraftState>,
    host: &mut dyn ServerHost,
    player_id: u128,
    helm_pos: [i32; 3],
    ship_id: &str,
    slot: u8,
) {
    let Some(player) = host.player(player_id) else {
        return;
    };
    let Some(level) = player.level(host) else {
        return;
    };
    let Some(mut entry) = get_link_from_store(state, helm_pos, ship_id, slot) else {
        return;
    };

    let now = state.server_tick.load(std::sync::atomic::Ordering::Relaxed);
    let turn_on = match entry.mode {
        SignalMode::Pulse => true,
        SignalMode::Toggle => !entry.active,
    };
    entry.active = turn_on;

    // 1. If captured inside a flying ship, trigger onboard Portal Generators directly OR flip
    //    any `powered`/`lit` visual state on the flying mesh!
    if !ship_id.is_empty()
        && let Some(local_pos) = entry.local_pos
    {
        if entry.block_id == crate::sim::vessel::ID_PORTAL_GEN {
            if turn_on {
                match crate::portal::trigger_onboard_portal_generator(
                    state,
                    host,
                    ship_id,
                    Some(player_id),
                ) {
                    Ok(_) => {}
                    Err(err) => {
                        let _ = player.tell(host, Text::literal(format!("Portal Generator: {err}")));
                    }
                }
            } else {
                let closed = crate::portal::close_all_rifts(state);
                let _ = player.tell(
                    host,
                    Text::literal(format!("Collapsed {closed} dimensional rift(s).")),
                );
            }
            mutate_link_in_store(state, helm_pos, ship_id, slot, |e| e.active = entry.active);
            state.flush_one(ship_id);
            return;
        }
        let mut map = lock(&state.vessels);
        if let Some(v) = map.get_mut(ship_id)
            && let Some(blk) = v.record.blocks.iter_mut().find(|b| b.local == local_pos)
        {
            if blk.properties.contains_key("powered") {
                blk.properties
                    .insert("powered".to_owned(), if turn_on { "true" } else { "false" }.to_owned());
            }
            if blk.properties.contains_key("lit") {
                blk.properties
                    .insert("lit".to_owned(), if turn_on { "true" } else { "false" }.to_owned());
            }
            v.dirty = true;
        }
    } else {
        // 2. Real world block target (docked ship OR stationary base/orbital emitter!).
        if turn_on {
            let expires = (entry.mode == SignalMode::Pulse).then_some(now + PULSE_DURATION_TICKS);
            emit_world_pulse(state, host, level, entry.target_world, entry.target_face, expires);
        } else {
            clear_pulse_for_target(state, host, level, entry.target_world);
        }
    }

    mutate_link_in_store(state, helm_pos, ship_id, slot, |e| e.active = entry.active);
    state.save_docked_state();
    if !ship_id.is_empty() {
        state.flush_one(ship_id);
    }

    // Only push full HelmSnapshot refresh if they're interacting from the Helm GUI.
    if host.player(player_id).is_some() {
        let mode_str = if turn_on { "ON" } else { "OFF" };
        let _ = player.tell(
            host,
            Text::literal(format!(
                "Signal [{}] {} -> {mode_str}",
                keybinds::short_key_label(&entry.key),
                entry.label
            )),
        );
    }
}

/// Cleans up expired Pulse-mode redstone blocks every server tick.
pub fn tick_active_pulses(state: &Arc<SkycraftState>, host: &mut dyn ServerHost, level: LevelRef) {
    let now = state.server_tick.load(std::sync::atomic::Ordering::Relaxed);
    let expired: Vec<([i32; 3], [i32; 3])> = {
        let mut map = lock(&state.active_pulses);
        let keys: Vec<[i32; 3]> = map
            .iter()
            .filter_map(|(pos, entry)| {
                entry.expires_at_tick.is_some_and(|exp| now >= exp).then_some(*pos)
            })
            .collect();
        keys.into_iter()
            .filter_map(|p| map.remove(&p).map(|e| (p, e.target_world)))
            .collect()
    };

    if expired.is_empty() {
        return;
    }

    let (Some(air_key), Some(pulse_key)) =
        (host.block_key("minecraft:air"), host.block_key(ID_SIGNAL_PULSE))
    else {
        return;
    };
    let (Some(air_state), Some(pulse_state)) = (
        host.block_state_default(air_key),
        host.block_state_default(pulse_key),
    ) else {
        return;
    };
    let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
    for (pulse_pos, target_pos) in expired {
        let is_ours = level
            .block_state(host, pulse_pos)
            .and_then(|st| host.block_state_string(st))
            .is_some_and(|s| s.starts_with(ID_SIGNAL_PULSE));
        if is_ours {
            let _ = level.set_block(host, pulse_pos, air_state, flags);
            let _ = level.update_neighbors(host, pulse_pos, air_state, NeighbourUpdate::Neighbours);
            let _ = level.neighbor_changed(host, target_pos, pulse_state);
        }
        // Clear `active` flag on any matching Pulse-mode link.
        for list in lock(&state.docked_links).values_mut() {
            for l in list.iter_mut() {
                if l.target_world == target_pos && l.mode == SignalMode::Pulse {
                    l.active = false;
                }
            }
        }
        for v in lock(&state.vessels).values_mut() {
            for l in v.record.signal_links.iter_mut() {
                if l.target_world == target_pos && l.mode == SignalMode::Pulse {
                    l.active = false;
                }
            }
        }
    }
}

fn emit_world_pulse(
    state: &Arc<SkycraftState>,
    host: &mut dyn ServerHost,
    level: LevelRef,
    target_pos: [i32; 3],
    preferred_face: [i32; 3],
    expires_at_tick: Option<u64>,
) {
    let (Some(pulse_key), Some(pulse_state)) = (
        host.block_key(ID_SIGNAL_PULSE),
        host.block_key(ID_SIGNAL_PULSE).and_then(|k| host.block_state_default(k)),
    ) else {
        return;
    };
    let _ = pulse_key;

    // Prefer placing the invisible signal block on the clicked face, then any adjacent air cell.
    let candidates = [
        preferred_face,
        [0, 1, 0],
        [0, -1, 0],
        [1, 0, 0],
        [-1, 0, 0],
        [0, 0, 1],
        [0, 0, -1],
    ];
    let mut placed_at = None;
    let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
    for d in candidates {
        let p = [target_pos[0] + d[0], target_pos[1] + d[1], target_pos[2] + d[2]];
        let raw = level
            .block_state(host, p)
            .and_then(|st| host.block_state_string(st))
            .unwrap_or_default();
        if raw == "minecraft:air"
            || raw == "minecraft:cave_air"
            || raw == "minecraft:void_air"
            || raw.starts_with(ID_SIGNAL_PULSE)
        {
            let _ = level.set_block(host, p, pulse_state, flags);
            let _ = level.update_neighbors(host, p, pulse_state, NeighbourUpdate::Neighbours);
            placed_at = Some(p);
            break;
        }
    }
    let _ = level.neighbor_changed(host, target_pos, pulse_state);
    if let Some(p) = placed_at {
        lock(&state.active_pulses).insert(
            p,
            ActivePulse {
                target_world: target_pos,
                expires_at_tick,
            },
        );
    }
}

fn clear_pulse_for_target(
    state: &Arc<SkycraftState>,
    host: &mut dyn ServerHost,
    level: LevelRef,
    target_pos: [i32; 3],
) {
    let pulse_positions: Vec<[i32; 3]> = {
        let mut map = lock(&state.active_pulses);
        let keys: Vec<[i32; 3]> = map
            .iter()
            .filter_map(|(pos, e)| (e.target_world == target_pos).then_some(*pos))
            .collect();
        for k in &keys {
            map.remove(k);
        }
        keys
    };
    let Some(air_key) = host.block_key("minecraft:air") else {
        return;
    };
    let Some(air_state) = host.block_state_default(air_key) else {
        return;
    };
    let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
    for p in pulse_positions {
        let is_ours = level
            .block_state(host, p)
            .and_then(|st| host.block_state_string(st))
            .is_some_and(|s| s.starts_with(ID_SIGNAL_PULSE));
        if is_ours {
            let _ = level.set_block(host, p, air_state, flags);
            let _ = level.update_neighbors(host, p, air_state, NeighbourUpdate::Neighbours);
        }
    }
    let _ = level.neighbor_changed(host, target_pos, air_state);
}

fn get_link_from_store(
    state: &SkycraftState,
    helm_pos: [i32; 3],
    ship_id: &str,
    slot: u8,
) -> Option<SignalLinkEntry> {
    if !ship_id.is_empty() {
        lock(&state.vessels)
            .get(ship_id)
            .and_then(|v| v.record.signal_links.iter().find(|l| l.slot == slot).cloned())
    } else {
        lock(&state.docked_links)
            .get(&helm_pos)
            .and_then(|list| list.iter().find(|l| l.slot == slot).cloned())
    }
}

fn take_link_from_store(
    state: &SkycraftState,
    helm_pos: [i32; 3],
    ship_id: &str,
    slot: u8,
) -> Option<SignalLinkEntry> {
    if !ship_id.is_empty() {
        let mut map = lock(&state.vessels);
        let v = map.get_mut(ship_id)?;
        let idx = v.record.signal_links.iter().position(|l| l.slot == slot)?;
        v.dirty = true;
        Some(v.record.signal_links.remove(idx))
    } else {
        let mut list = state.get_docked_links(helm_pos);
        let idx = list.iter().position(|l| l.slot == slot)?;
        let removed = list.remove(idx);
        state.set_docked_links(helm_pos, list);
        Some(removed)
    }
}

fn put_link_in_store(
    state: &SkycraftState,
    helm_pos: [i32; 3],
    ship_id: &str,
    entry: SignalLinkEntry,
) {
    if !ship_id.is_empty() {
        let mut map = lock(&state.vessels);
        if let Some(v) = map.get_mut(ship_id) {
            v.record.signal_links.retain(|l| l.slot != entry.slot);
            v.record.signal_links.push(entry);
            v.record.signal_links.sort_by_key(|l| l.slot);
            v.dirty = true;
        }
    } else {
        let mut list = state.get_docked_links(helm_pos);
        list.retain(|l| l.slot != entry.slot);
        list.push(entry);
        list.sort_by_key(|l| l.slot);
        state.set_docked_links(helm_pos, list);
    }
}

fn mutate_link_in_store(
    state: &SkycraftState,
    helm_pos: [i32; 3],
    ship_id: &str,
    slot: u8,
    f: impl FnOnce(&mut SignalLinkEntry),
) {
    if !ship_id.is_empty() {
        let mut map = lock(&state.vessels);
        if let Some(v) = map.get_mut(ship_id)
            && let Some(e) = v.record.signal_links.iter_mut().find(|l| l.slot == slot)
        {
            f(e);
            v.dirty = true;
        }
    } else {
        let mut list = state.get_docked_links(helm_pos);
        if let Some(e) = list.iter_mut().find(|l| l.slot == slot) {
            f(e);
            state.set_docked_links(helm_pos, list);
        }
    }
}
