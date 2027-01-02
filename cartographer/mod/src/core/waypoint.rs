//! Waypoint management, groups, deathpoints, Nether 8:1 coordinate projection,
//! chat sharing codec, and CRC32-verified persistence.

use crate::core::crc32::crc32;

pub const DIM_OVERWORLD: &str = "minecraft:overworld";
pub const DIM_NETHER: &str = "minecraft:the_nether";
pub const DIM_END: &str = "minecraft:the_end";

pub const MAX_WAYPOINT_NAME: usize = 48;
pub const MAX_GROUP_NAME: usize = 24;
pub const MAX_COORD: i32 = 30_000_000;

/// Built-in original waypoint icons (matching `tools/build_content.py` sprites).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WaypointIcon {
    #[default]
    Pin,
    Star,
    Home,
    Skull,
    Anchor,
    Ship,
    Portal,
    Mine,
    Chest,
    Flag,
}

impl WaypointIcon {
    pub const ALL: [Self; 10] = [
        Self::Pin,
        Self::Star,
        Self::Home,
        Self::Skull,
        Self::Anchor,
        Self::Ship,
        Self::Portal,
        Self::Mine,
        Self::Chest,
        Self::Flag,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Pin => "pin",
            Self::Star => "star",
            Self::Home => "home",
            Self::Skull => "skull",
            Self::Anchor => "anchor",
            Self::Ship => "ship",
            Self::Portal => "portal",
            Self::Mine => "mine",
            Self::Chest => "chest",
            Self::Flag => "flag",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Pin => "Pin",
            Self::Star => "Star",
            Self::Home => "Home",
            Self::Skull => "Death",
            Self::Anchor => "Mooring",
            Self::Ship => "Airship",
            Self::Portal => "Portal",
            Self::Mine => "Mine",
            Self::Chest => "Stash",
            Self::Flag => "Flag",
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Self::Pin => "P",
            Self::Star => "*",
            Self::Home => "H",
            Self::Skull => "X",
            Self::Anchor => "A",
            Self::Ship => "^",
            Self::Portal => "O",
            Self::Mine => "M",
            Self::Chest => "C",
            Self::Flag => "F",
        }
    }

    pub fn sprite_id(self) -> &'static str {
        match self {
            Self::Pin => "cartographer:wp_pin",
            Self::Star => "cartographer:wp_star",
            Self::Home => "cartographer:wp_home",
            Self::Skull => "cartographer:wp_skull",
            Self::Anchor => "cartographer:wp_anchor",
            Self::Ship => "cartographer:wp_ship",
            Self::Portal => "cartographer:wp_portal",
            Self::Mine => "cartographer:wp_mine",
            Self::Chest => "cartographer:wp_chest",
            Self::Flag => "cartographer:wp_flag",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "star" => Self::Star,
            "home" => Self::Home,
            "skull" | "death" => Self::Skull,
            "anchor" | "mooring" => Self::Anchor,
            "ship" | "airship" => Self::Ship,
            "portal" => Self::Portal,
            "mine" => Self::Mine,
            "chest" | "stash" => Self::Chest,
            "flag" => Self::Flag,
            _ => Self::Pin,
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&v| v == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }
}

/// Curated brass-and-jewel preset swatch colors (`0xAARRGGBB`).
pub const WAYPOINT_SWATCHES: [u32; 12] = [
    0xFFE3_A83B, // Brass Gold
    0xFF4C_C9D8, // Aether Cyan
    0xFF48_C774, // Emerald
    0xFFE6_5550, // Crimson
    0xFF5B_9BFF, // Sky Blue
    0xFFC0_78F0, // Amethyst
    0xFFF4_8C38, // Amber Flame
    0xFFF0_ECE2, // Ivory
    0xFFFF_7EB6, // Blossom Pink
    0xFF7D_E04C, // Lime
    0xFF2E_A89A, // Teal
    0xFF9C_A6B5, // Slate Silver
];

/// A saved world waypoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waypoint {
    pub id: u64,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub dimension: String,
    pub group: String,
    pub color: u32,
    pub icon: WaypointIcon,
    pub enabled: bool,
    pub show_beam: bool,
    pub is_death: bool,
    pub temporary: bool,
    pub created_seq: u64,
}

impl Waypoint {
    /// Projects this waypoint's `(x, y, z)` into `target_dim`, handling Overworld <-> Nether 8:1
    /// coordinate conversion when `cross_dim_nether` is enabled.
    pub fn position_in_dimension(
        &self,
        target_dim: &str,
        cross_dim_nether: bool,
    ) -> Option<([i32; 3], bool)> {
        if self.dimension == target_dim {
            return Some(([self.x, self.y, self.z], false));
        }
        if !cross_dim_nether {
            return None;
        }
        if self.dimension == DIM_OVERWORLD && target_dim == DIM_NETHER {
            return Some(([self.x.div_euclid(8), self.y, self.z.div_euclid(8)], true));
        }
        if self.dimension == DIM_NETHER && target_dim == DIM_OVERWORLD {
            return Some((
                [
                    self.x.saturating_mul(8),
                    self.y,
                    self.z.saturating_mul(8),
                ],
                true,
            ));
        }
        None
    }

    /// 3D Euclidean distance from `origin` in blocks.
    pub fn distance_from(&self, origin: [f64; 3], target_dim: &str, cross_dim: bool) -> Option<f64> {
        let (pos, _) = self.position_in_dimension(target_dim, cross_dim)?;
        let dx = f64::from(pos[0]) + 0.5 - origin[0];
        let dy = f64::from(pos[1]) + 0.5 - origin[1];
        let dz = f64::from(pos[2]) + 0.5 - origin[2];
        Some((dx * dx + dy * dy + dz * dz).sqrt())
    }

    /// Short 1-2 character badge for compact map pins.
    pub fn initials(&self) -> String {
        let mut chars = self
            .name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric());
        let first = chars.next().map(|c| c.to_ascii_uppercase());
        match first {
            Some(c) => c.to_string(),
            None => self.icon.glyph().to_owned(),
        }
    }

    /// Encodes a safe chat-shareable string (`[Cartographer:Name|x|y|z|dim|RRGGBB|icon]`).
    pub fn encode_chat_share(&self) -> String {
        let safe_name = sanitize_text(&self.name, MAX_WAYPOINT_NAME);
        let safe_dim = sanitize_dim(&self.dimension);
        format!(
            "[Cartographer:{}|{}|{}|{}|{}|{:06X}|{}]",
            safe_name,
            self.x,
            self.y,
            self.z,
            safe_dim,
            self.color & 0x00FF_FFFF,
            self.icon.id()
        )
    }

    /// Parses a shared waypoint token embedded anywhere inside a chat message.
    pub fn decode_chat_share(line: &str) -> Option<Waypoint> {
        let start = line.find("[Cartographer:")?;
        let rest = &line[start + "[Cartographer:".len()..];
        let end = rest.find(']')?;
        let body = &rest[..end];
        let parts: Vec<&str> = body.split('|').collect();
        if parts.len() < 5 || parts.len() > 7 {
            return None;
        }
        let name = sanitize_text(parts[0], MAX_WAYPOINT_NAME);
        if name.is_empty() {
            return None;
        }
        let x: i32 = parts[1].trim().parse().ok()?;
        let y: i32 = parts[2].trim().parse().ok()?;
        let z: i32 = parts[3].trim().parse().ok()?;
        if x.abs() > MAX_COORD || z.abs() > MAX_COORD || !(-2048..=4096).contains(&y) {
            return None;
        }
        let dim = sanitize_dim(parts[4]);
        let color = parts
            .get(5)
            .and_then(|hex| u32::from_str_radix(hex.trim().trim_start_matches('#'), 16).ok())
            .map(|rgb| 0xFF00_0000 | (rgb & 0x00FF_FFFF))
            .unwrap_or(WAYPOINT_SWATCHES[0]);
        let icon = parts
            .get(6)
            .map(|s| WaypointIcon::parse(s))
            .unwrap_or(WaypointIcon::Pin);
        Some(Waypoint {
            id: 0,
            name,
            x,
            y,
            z,
            dimension: dim,
            group: "Shared".to_owned(),
            color,
            icon,
            enabled: true,
            show_beam: true,
            is_death: false,
            temporary: false,
            created_seq: 0,
        })
    }
}

/// Per-world/server waypoint store with deathpoint retention & CRC32 persistence.
#[derive(Clone, Debug, Default)]
pub struct WaypointStore {
    pub waypoints: Vec<Waypoint>,
    next_id: u64,
    next_seq: u64,
    death_counter: u32,
    pub dirty: bool,
}

impl WaypointStore {
    pub fn new() -> Self {
        Self {
            waypoints: Vec::new(),
            next_id: 1,
            next_seq: 1,
            death_counter: 0,
            dirty: false,
        }
    }

    /// Adds a waypoint and returns its assigned unique ID.
    #[allow(clippy::too_many_arguments)]
    pub fn add(
        &mut self,
        name: &str,
        x: i32,
        y: i32,
        z: i32,
        dimension: &str,
        group: &str,
        color: u32,
        icon: WaypointIcon,
    ) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        let seq = self.next_seq.max(1);
        self.next_seq = seq + 1;
        let clean_name = sanitize_text(name, MAX_WAYPOINT_NAME);
        let final_name = if clean_name.is_empty() {
            format!("Waypoint {id}")
        } else {
            clean_name
        };
        let clean_group = sanitize_text(group, MAX_GROUP_NAME);
        let final_group = if clean_group.is_empty() {
            "Default".to_owned()
        } else {
            clean_group
        };
        self.waypoints.push(Waypoint {
            id,
            name: final_name,
            x: x.clamp(-MAX_COORD, MAX_COORD),
            y: y.clamp(-2048, 4096),
            z: z.clamp(-MAX_COORD, MAX_COORD),
            dimension: sanitize_dim(dimension),
            group: final_group,
            color: 0xFF00_0000 | (color & 0x00FF_FFFF),
            icon,
            enabled: true,
            show_beam: true,
            is_death: false,
            temporary: false,
            created_seq: seq,
        });
        self.dirty = true;
        id
    }

    /// Records an automatic deathpoint and enforces `max_deathpoints` retention.
    pub fn record_death(
        &mut self,
        x: i32,
        y: i32,
        z: i32,
        dimension: &str,
        max_deathpoints: usize,
    ) -> Option<u64> {
        if max_deathpoints == 0 {
            return None;
        }
        self.death_counter = self.death_counter.saturating_add(1);
        let name = format!("Death #{}", self.death_counter);
        let id = self.add(
            &name,
            x,
            y,
            z,
            dimension,
            "Deaths",
            0xFFE6_5550,
            WaypointIcon::Skull,
        );
        if let Some(wp) = self.get_mut(id) {
            wp.is_death = true;
        }
        // Evict oldest auto-deathpoints beyond the cap.
        let mut death_ids: Vec<(u64, u64)> = self
            .waypoints
            .iter()
            .filter(|w| w.is_death)
            .map(|w| (w.created_seq, w.id))
            .collect();
        death_ids.sort_by_key(|(seq, _)| *seq);
        while death_ids.len() > max_deathpoints {
            let (_, oldest_id) = death_ids.remove(0);
            self.remove(oldest_id);
        }
        Some(id)
    }

    /// Removes auto-deathpoints within `radius` blocks of the player in `dimension`.
    pub fn clear_reached_deathpoints(
        &mut self,
        player_pos: [f64; 3],
        dimension: &str,
        radius: f64,
    ) -> usize {
        if radius <= 0.0 {
            return 0;
        }
        let r2 = radius * radius;
        let before = self.waypoints.len();
        self.waypoints.retain(|w| {
            if !w.is_death || w.dimension != dimension {
                return true;
            }
            let dx = f64::from(w.x) + 0.5 - player_pos[0];
            let dy = f64::from(w.y) + 0.5 - player_pos[1];
            let dz = f64::from(w.z) + 0.5 - player_pos[2];
            (dx * dx + dy * dy + dz * dz) > r2
        });
        let removed = before.saturating_sub(self.waypoints.len());
        if removed > 0 {
            self.dirty = true;
        }
        removed
    }

    pub fn get(&self, id: u64) -> Option<&Waypoint> {
        self.waypoints.iter().find(|w| w.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Waypoint> {
        self.waypoints.iter_mut().find(|w| w.id == id)
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.waypoints.len();
        self.waypoints.retain(|w| w.id != id);
        let removed = self.waypoints.len() != before;
        if removed {
            self.dirty = true;
        }
        removed
    }

    pub fn toggle_enabled(&mut self, id: u64) -> bool {
        if let Some(w) = self.get_mut(id) {
            w.enabled = !w.enabled;
            self.dirty = true;
            return true;
        }
        false
    }

    pub fn toggle_beam(&mut self, id: u64) -> bool {
        if let Some(w) = self.get_mut(id) {
            w.show_beam = !w.show_beam;
            self.dirty = true;
            return true;
        }
        false
    }

    /// Returns all unique group names sorted alphabetically.
    pub fn groups(&self) -> Vec<String> {
        let mut groups: Vec<String> = self.waypoints.iter().map(|w| w.group.clone()).collect();
        groups.sort();
        groups.dedup();
        groups
    }

    /// Filters waypoints by dimension (or all if `None`), optional group, and case-insensitive search.
    pub fn filter(
        &self,
        dimension: Option<&str>,
        cross_dim_nether: bool,
        group: Option<&str>,
        search: &str,
    ) -> Vec<&Waypoint> {
        let needle = search.trim().to_ascii_lowercase();
        self.waypoints
            .iter()
            .filter(|w| {
                if let Some(dim) = dimension
                    && w.position_in_dimension(dim, cross_dim_nether).is_none()
                {
                    return false;
                }
                if let Some(g) = group
                    && !g.is_empty()
                    && g != "All"
                    && w.group != g
                {
                    return false;
                }
                if !needle.is_empty()
                    && !w.name.to_ascii_lowercase().contains(&needle)
                    && !w.group.to_ascii_lowercase().contains(&needle)
                {
                    return false;
                }
                true
            })
            .collect()
    }

    /// Encodes all waypoints into a human-readable, CRC32-checksummed file.
    pub fn encode(&self) -> Vec<u8> {
        let mut body = String::new();
        body.push_str("# Horizon Cartographer Waypoints v1\n");
        body.push_str(&format!(
            "meta|{}|{}|{}\n",
            self.next_id, self.next_seq, self.death_counter
        ));
        for w in &self.waypoints {
            body.push_str(&format!(
                "wp|{}|{}|{}|{}|{}|{}|{}|{:08X}|{}|{}|{}|{}|{}|{}\n",
                w.id,
                escape_field(&w.name),
                w.x,
                w.y,
                w.z,
                escape_field(&w.dimension),
                escape_field(&w.group),
                w.color,
                w.icon.id(),
                u8::from(w.enabled),
                u8::from(w.show_beam),
                u8::from(w.is_death),
                u8::from(w.temporary),
                w.created_seq
            ));
        }
        let checksum = crc32(body.as_bytes());
        body.push_str(&format!("crc32|{checksum:08X}\n"));
        body.into_bytes()
    }

    /// Decodes a CRC32-verified waypoint file. Returns `None` if checksum mismatches.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let crc_pos = text.rfind("crc32|")?;
        let payload = &text[..crc_pos];
        let crc_line = text[crc_pos + "crc32|".len()..].trim();
        let expected = u32::from_str_radix(crc_line, 16).ok()?;
        if crc32(payload.as_bytes()) != expected {
            return None;
        }

        let mut store = Self::new();
        for line in payload.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = line.split('|').collect();
            match parts.first().copied() {
                Some("meta") if parts.len() >= 4 => {
                    store.next_id = parts[1].parse().unwrap_or(1).max(1);
                    store.next_seq = parts[2].parse().unwrap_or(1).max(1);
                    store.death_counter = parts[3].parse().unwrap_or(0);
                }
                Some("wp") if parts.len() >= 15 => {
                    let Ok(id) = parts[1].parse::<u64>() else {
                        continue;
                    };
                    let Ok(x) = parts[3].parse::<i32>() else {
                        continue;
                    };
                    let Ok(y) = parts[4].parse::<i32>() else {
                        continue;
                    };
                    let Ok(z) = parts[5].parse::<i32>() else {
                        continue;
                    };
                    let color = u32::from_str_radix(parts[8], 16).unwrap_or(WAYPOINT_SWATCHES[0]);
                    let wp = Waypoint {
                        id,
                        name: sanitize_text(&unescape_field(parts[2]), MAX_WAYPOINT_NAME),
                        x: x.clamp(-MAX_COORD, MAX_COORD),
                        y: y.clamp(-2048, 4096),
                        z: z.clamp(-MAX_COORD, MAX_COORD),
                        dimension: sanitize_dim(&unescape_field(parts[6])),
                        group: sanitize_text(&unescape_field(parts[7]), MAX_GROUP_NAME),
                        color: 0xFF00_0000 | (color & 0x00FF_FFFF),
                        icon: WaypointIcon::parse(parts[9]),
                        enabled: parts[10] != "0",
                        show_beam: parts[11] != "0",
                        is_death: parts[12] == "1",
                        temporary: parts[13] == "1",
                        created_seq: parts[14].parse().unwrap_or(id),
                    };
                    store.next_id = store.next_id.max(id.saturating_add(1));
                    store.next_seq = store.next_seq.max(wp.created_seq.saturating_add(1));
                    store.waypoints.push(wp);
                }
                _ => {}
            }
        }
        store.dirty = false;
        Some(store)
    }
}

/// Strips control characters, pipe/bracket delimiters, and enforces max length.
pub fn sanitize_text(raw: &str, max_len: usize) -> String {
    raw.chars()
        .filter(|c| !c.is_control() && *c != '|' && *c != '[' && *c != ']')
        .take(max_len)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Normalizes a dimension identifier to `namespace:path`.
pub fn sanitize_dim(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '/' | '.'))
        .take(64)
        .collect();
    if cleaned.contains(':') {
        cleaned
    } else if cleaned.is_empty() {
        DIM_OVERWORLD.to_owned()
    } else {
        format!("minecraft:{cleaned}")
    }
}

fn escape_field(s: &str) -> String {
    s.replace('%', "%25")
        .replace('|', "%7C")
        .replace('\n', "%0A")
        .replace('\r', "")
}

fn unescape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte as char);
            i += 3;
            continue;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}
