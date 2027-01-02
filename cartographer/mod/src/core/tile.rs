//! Persistent 256×256-block Region Tile Cache with CRC32 binary codec,
//! multi-level LOD overview pyramid, bounded RAM LRU budget, and Skycraft POI tracking.

use crate::core::color::{MapMode, shade_column};
use crate::core::crc32::crc32;
use std::collections::{BTreeMap, HashMap};

/// Side of one region tile in blocks (`16 × 16` chunks = `256 × 256` blocks).
pub const REGION_BLOCKS: usize = 256;
/// Number of chunks along one side of a region tile.
pub const REGION_CHUNKS: i32 = 16;
/// Total block columns per region tile (`65,536`).
pub const REGION_CELLS: usize = REGION_BLOCKS * REGION_BLOCKS;
/// Overview LOD downsampling factor (`8 × 8` blocks per overview pixel -> `32 × 32` per region).
pub const OVERVIEW_STEP: usize = 8;
pub const OVERVIEW_SIDE: usize = REGION_BLOCKS / OVERVIEW_STEP;

/// Binary container magic (`HCRT` = Horizon Cartographer Region Tile).
pub const REGION_MAGIC: [u8; 4] = *b"HCRT";
pub const REGION_FORMAT_VERSION: u16 = 1;

pub const FLAG_POPULATED: u8 = 1 << 0;
pub const FLAG_WATER: u8 = 1 << 1;
pub const FLAG_CAVE_PRESENT: u8 = 1 << 2;

/// Key for a 256×256-block region tile in world coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RegionKey {
    pub rx: i32,
    pub rz: i32,
}

impl RegionKey {
    /// Region containing world block `(wx, wz)`.
    #[inline]
    pub fn from_block(wx: i32, wz: i32) -> Self {
        Self {
            rx: wx.div_euclid(REGION_BLOCKS as i32),
            rz: wz.div_euclid(REGION_BLOCKS as i32),
        }
    }

    /// Region containing chunk `(cx, cz)`.
    #[inline]
    pub fn from_chunk(cx: i32, cz: i32) -> Self {
        Self {
            rx: cx.div_euclid(REGION_CHUNKS),
            rz: cz.div_euclid(REGION_CHUNKS),
        }
    }

    /// World block origin `(x, z)` of this region's north-west corner.
    #[inline]
    pub fn origin_block(self) -> (i32, i32) {
        (self.rx * REGION_BLOCKS as i32, self.rz * REGION_BLOCKS as i32)
    }

    /// Stable filename under the dimension directory (`r.<rx>.<rz>.hcrt`).
    pub fn file_name(self) -> String {
        format!("r.{}.{}.hcrt", self.rx, self.rz)
    }
}

/// Compact per-column terrain + underground slice record.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColumnSample {
    pub height: i16,
    pub base_rgb: [u8; 3],
    pub biome_idx: u16,
    pub sky_light: u8,
    pub block_light: u8,
    pub water_depth: u8,
    pub cave_height: i16,
    pub cave_rgb: [u8; 3],
    pub cave_light: u8,
    pub flags: u8,
}

impl ColumnSample {
    #[inline]
    pub fn is_populated(self) -> bool {
        (self.flags & FLAG_POPULATED) != 0
    }

    #[inline]
    pub fn is_water(self) -> bool {
        (self.flags & FLAG_WATER) != 0
    }

    #[inline]
    pub fn has_cave(self) -> bool {
        (self.flags & FLAG_CAVE_PRESENT) != 0
    }
}

/// Horizon Skycraft point-of-interest detected during chunk scanning.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SkycraftPoiKind {
    MooringPost,
    ShipHelm,
    ShipAnchor,
}

impl SkycraftPoiKind {
    pub fn code(self) -> u8 {
        match self {
            Self::MooringPost => 1,
            Self::ShipHelm => 2,
            Self::ShipAnchor => 3,
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::MooringPost),
            2 => Some(Self::ShipHelm),
            3 => Some(Self::ShipAnchor),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::MooringPost => "Mooring Post",
            Self::ShipHelm => "Docked Ship Helm",
            Self::ShipAnchor => "Skyship Anchor",
        }
    }
}

/// One Skycraft static/docked marker stored inside a region tile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkycraftPoi {
    pub kind: SkycraftPoiKind,
    pub pos: [i32; 3],
}

/// One 256×256-block region tile holding all 5 map layers' source data + Skycraft POIs.
#[derive(Clone, Debug)]
pub struct RegionTile {
    pub key: RegionKey,
    pub biome_palette: Vec<String>,
    biome_lookup: HashMap<String, u16>,
    pub columns: Vec<ColumnSample>,
    pub pois: Vec<SkycraftPoi>,
    pub revision: u64,
    pub dirty_disk: bool,
    pub dirty_gpu: bool,
    pub last_used_tick: u64,
    pub populated_count: u32,
}

impl RegionTile {
    pub fn new(key: RegionKey) -> Self {
        let mut biome_lookup = HashMap::new();
        biome_lookup.insert("minecraft:plains".to_owned(), 0);
        Self {
            key,
            biome_palette: vec!["minecraft:plains".to_owned()],
            biome_lookup,
            columns: vec![ColumnSample::default(); REGION_CELLS],
            pois: Vec::new(),
            revision: 1,
            dirty_disk: false,
            dirty_gpu: true,
            last_used_tick: 0,
            populated_count: 0,
        }
    }

    /// Interns a biome string into this region's compact `u16` palette.
    pub fn intern_biome(&mut self, biome: &str) -> u16 {
        if let Some(&idx) = self.biome_lookup.get(biome) {
            return idx;
        }
        if self.biome_palette.len() >= u16::MAX as usize {
            return 0;
        }
        let idx = self.biome_palette.len() as u16;
        let owned = biome.to_owned();
        self.biome_palette.push(owned.clone());
        self.biome_lookup.insert(owned, idx);
        idx
    }

    #[inline]
    pub fn biome_name(&self, idx: u16) -> &str {
        self.biome_palette
            .get(usize::from(idx))
            .map(String::as_str)
            .unwrap_or("minecraft:plains")
    }

    #[inline]
    pub fn index(lx: usize, lz: usize) -> usize {
        lz * REGION_BLOCKS + lx
    }

    /// Writes a column sample at region-local `(lx, lz)` (`0..256`).
    pub fn set_column(&mut self, lx: usize, lz: usize, sample: ColumnSample) {
        if lx >= REGION_BLOCKS || lz >= REGION_BLOCKS {
            return;
        }
        let idx = Self::index(lx, lz);
        let prev = self.columns[idx];
        if !prev.is_populated() && sample.is_populated() {
            self.populated_count = self.populated_count.saturating_add(1);
        } else if prev.is_populated() && !sample.is_populated() {
            self.populated_count = self.populated_count.saturating_sub(1);
        }
        if prev != sample {
            self.columns[idx] = sample;
            self.revision = self.revision.saturating_add(1);
            self.dirty_disk = true;
            self.dirty_gpu = true;
        }
    }

    #[inline]
    pub fn get_column(&self, lx: usize, lz: usize) -> ColumnSample {
        if lx < REGION_BLOCKS && lz < REGION_BLOCKS {
            self.columns[Self::index(lx, lz)]
        } else {
            ColumnSample::default()
        }
    }

    /// Replaces all Skycraft POIs inside chunk `(cx, cz)` within this region.
    pub fn replace_chunk_pois(&mut self, cx: i32, cz: i32, new_pois: &[SkycraftPoi]) {
        let min_x = cx * 16;
        let max_x = min_x + 15;
        let min_z = cz * 16;
        let max_z = min_z + 15;
        let before = self.pois.len();
        self.pois.retain(|p| {
            !(p.pos[0] >= min_x && p.pos[0] <= max_x && p.pos[2] >= min_z && p.pos[2] <= max_z)
        });
        let changed = self.pois.len() != before || !new_pois.is_empty();
        self.pois.extend_from_slice(new_pois);
        if changed {
            self.revision = self.revision.saturating_add(1);
            self.dirty_disk = true;
        }
    }

    /// Renders this entire 256×256 region tile into an RGBA8 buffer (`256 * 256 * 4` bytes)
    /// for `mode`, using transparent `[0, 0, 0, 0]` for unexplored columns.
    pub fn render_rgba(&self, mode: MapMode) -> Vec<u8> {
        let mut rgba = vec![0u8; REGION_CELLS * 4];
        for lz in 0..REGION_BLOCKS {
            for lx in 0..REGION_BLOCKS {
                let idx = Self::index(lx, lz);
                let col = self.columns[idx];
                if !col.is_populated() {
                    continue;
                }
                let north_h = if lz > 0 && self.columns[Self::index(lx, lz - 1)].is_populated() {
                    self.columns[Self::index(lx, lz - 1)].height
                } else {
                    col.height
                };
                let west_h = if lx > 0 && self.columns[Self::index(lx - 1, lz)].is_populated() {
                    self.columns[Self::index(lx - 1, lz)].height
                } else {
                    col.height
                };
                let biome = self.biome_name(col.biome_idx);
                let px = shade_column(
                    mode,
                    col.base_rgb,
                    biome,
                    col.height,
                    north_h,
                    west_h,
                    col.sky_light,
                    col.block_light,
                    col.water_depth,
                    col.is_water(),
                    col.has_cave(),
                    col.cave_height,
                    col.cave_rgb,
                    col.cave_light,
                );
                let off = idx * 4;
                rgba[off..off + 4].copy_from_slice(&px);
            }
        }
        rgba
    }

    /// Computes a compact 32×32 RGBA overview thumbnail (8×8 block cells) for distant zoom.
    pub fn build_overview(&self, mode: MapMode) -> OverviewTile {
        let full = self.render_rgba(mode);
        let mut pixels = vec![0u8; OVERVIEW_SIDE * OVERVIEW_SIDE * 4];
        for oz in 0..OVERVIEW_SIDE {
            for ox in 0..OVERVIEW_SIDE {
                let mut r_sum: u32 = 0;
                let mut g_sum: u32 = 0;
                let mut b_sum: u32 = 0;
                let mut count: u32 = 0;
                for dz in 0..OVERVIEW_STEP {
                    let lz = oz * OVERVIEW_STEP + dz;
                    for dx in 0..OVERVIEW_STEP {
                        let lx = ox * OVERVIEW_STEP + dx;
                        let off = Self::index(lx, lz) * 4;
                        if full[off + 3] > 0 {
                            r_sum += u32::from(full[off]);
                            g_sum += u32::from(full[off + 1]);
                            b_sum += u32::from(full[off + 2]);
                            count += 1;
                        }
                    }
                }
                if count > 0 {
                    let dst = (oz * OVERVIEW_SIDE + ox) * 4;
                    pixels[dst] = (r_sum / count) as u8;
                    pixels[dst + 1] = (g_sum / count) as u8;
                    pixels[dst + 2] = (b_sum / count) as u8;
                    pixels[dst + 3] = 255;
                }
            }
        }
        OverviewTile {
            key: self.key,
            mode,
            pixels,
        }
    }

    /// Encodes this region tile into a compact CRC32-checksummed binary container.
    ///
    /// Only populated columns are emitted (sparse `(u16 idx, ColumnSample)` encoding),
    /// keeping partially explored regions tiny on disk while preserving O(1) reload.
    pub fn encode_binary(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + self.populated_count as usize * 18);
        out.extend_from_slice(&REGION_MAGIC);
        out.extend_from_slice(&REGION_FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&self.key.rx.to_le_bytes());
        out.extend_from_slice(&self.key.rz.to_le_bytes());

        // Biome palette
        let palette_len = (self.biome_palette.len().min(u16::MAX as usize)) as u16;
        out.extend_from_slice(&palette_len.to_le_bytes());
        for biome in self.biome_palette.iter().take(usize::from(palette_len)) {
            let bytes = biome.as_bytes();
            let len = bytes.len().min(255) as u8;
            out.push(len);
            out.extend_from_slice(&bytes[..usize::from(len)]);
        }

        // Sparse populated columns
        let pop_count = self.columns.iter().filter(|c| c.is_populated()).count() as u32;
        out.extend_from_slice(&pop_count.to_le_bytes());
        for (i, col) in self.columns.iter().enumerate() {
            if !col.is_populated() {
                continue;
            }
            out.extend_from_slice(&(i as u16).to_le_bytes());
            out.extend_from_slice(&col.height.to_le_bytes());
            out.extend_from_slice(&col.base_rgb);
            out.extend_from_slice(&col.biome_idx.to_le_bytes());
            out.push(col.sky_light);
            out.push(col.block_light);
            out.push(col.water_depth);
            out.extend_from_slice(&col.cave_height.to_le_bytes());
            out.extend_from_slice(&col.cave_rgb);
            out.push(col.cave_light);
            out.push(col.flags);
        }

        // Skycraft POIs
        let poi_count = self.pois.len().min(u16::MAX as usize) as u16;
        out.extend_from_slice(&poi_count.to_le_bytes());
        for poi in self.pois.iter().take(usize::from(poi_count)) {
            out.push(poi.kind.code());
            out.extend_from_slice(&poi.pos[0].to_le_bytes());
            out.extend_from_slice(&poi.pos[1].to_le_bytes());
            out.extend_from_slice(&poi.pos[2].to_le_bytes());
        }

        let checksum = crc32(&out);
        out.extend_from_slice(&checksum.to_le_bytes());
        out
    }

    /// Decodes a CRC32-verified binary region container. Returns `None` on any corruption
    /// or version mismatch so damaged files never crash or poison the map cache.
    pub fn decode_binary(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 18 {
            return None;
        }
        let payload = &bytes[..bytes.len() - 4];
        let expected_crc = u32::from_le_bytes(bytes[bytes.len() - 4..].try_into().ok()?);
        if crc32(payload) != expected_crc {
            return None;
        }
        let mut cursor = 0usize;
        if payload.get(0..4)? != REGION_MAGIC {
            return None;
        }
        cursor += 4;
        let version = read_u16(payload, &mut cursor)?;
        if version != REGION_FORMAT_VERSION {
            return None;
        }
        let rx = read_i32(payload, &mut cursor)?;
        let rz = read_i32(payload, &mut cursor)?;
        let palette_len = usize::from(read_u16(payload, &mut cursor)?);
        let mut biome_palette = Vec::with_capacity(palette_len.max(1));
        let mut biome_lookup = HashMap::with_capacity(palette_len.max(1));
        for i in 0..palette_len {
            let slen = usize::from(read_u8(payload, &mut cursor)?);
            let sbytes = payload.get(cursor..cursor + slen)?;
            cursor += slen;
            let name = std::str::from_utf8(sbytes).ok()?.to_owned();
            biome_lookup.insert(name.clone(), i as u16);
            biome_palette.push(name);
        }
        if biome_palette.is_empty() {
            biome_palette.push("minecraft:plains".to_owned());
            biome_lookup.insert("minecraft:plains".to_owned(), 0);
        }

        let pop_count = read_u32(payload, &mut cursor)? as usize;
        if pop_count > REGION_CELLS {
            return None;
        }
        let mut columns = vec![ColumnSample::default(); REGION_CELLS];
        let mut actual_pop: u32 = 0;
        for _ in 0..pop_count {
            let idx = usize::from(read_u16(payload, &mut cursor)?);
            let height = read_i16(payload, &mut cursor)?;
            let base_rgb = [
                read_u8(payload, &mut cursor)?,
                read_u8(payload, &mut cursor)?,
                read_u8(payload, &mut cursor)?,
            ];
            let biome_idx = read_u16(payload, &mut cursor)?;
            let sky_light = read_u8(payload, &mut cursor)?;
            let block_light = read_u8(payload, &mut cursor)?;
            let water_depth = read_u8(payload, &mut cursor)?;
            let cave_height = read_i16(payload, &mut cursor)?;
            let cave_rgb = [
                read_u8(payload, &mut cursor)?,
                read_u8(payload, &mut cursor)?,
                read_u8(payload, &mut cursor)?,
            ];
            let cave_light = read_u8(payload, &mut cursor)?;
            let flags = read_u8(payload, &mut cursor)?;
            if idx < REGION_CELLS {
                let sample = ColumnSample {
                    height,
                    base_rgb,
                    biome_idx: if usize::from(biome_idx) < biome_palette.len() {
                        biome_idx
                    } else {
                        0
                    },
                    sky_light,
                    block_light,
                    water_depth,
                    cave_height,
                    cave_rgb,
                    cave_light,
                    flags,
                };
                if !columns[idx].is_populated() && sample.is_populated() {
                    actual_pop += 1;
                }
                columns[idx] = sample;
            }
        }

        let poi_count = usize::from(read_u16(payload, &mut cursor)?);
        let mut pois = Vec::with_capacity(poi_count);
        for _ in 0..poi_count {
            let code = read_u8(payload, &mut cursor)?;
            let x = read_i32(payload, &mut cursor)?;
            let y = read_i32(payload, &mut cursor)?;
            let z = read_i32(payload, &mut cursor)?;
            if let Some(kind) = SkycraftPoiKind::from_code(code) {
                pois.push(SkycraftPoi { kind, pos: [x, y, z] });
            }
        }

        if cursor != payload.len() {
            return None;
        }

        Some(Self {
            key: RegionKey { rx, rz },
            biome_palette,
            biome_lookup,
            columns,
            pois,
            revision: 1,
            dirty_disk: false,
            dirty_gpu: true,
            last_used_tick: 0,
            populated_count: actual_pop,
        })
    }
}

/// Compact 32×32 LOD overview thumbnail retained even after a full RegionTile is evicted.
#[derive(Clone, Debug)]
pub struct OverviewTile {
    pub key: RegionKey,
    pub mode: MapMode,
    pub pixels: Vec<u8>,
}

/// Bounded-RAM per-dimension tile cache with LRU eviction and overview retention.
#[derive(Debug)]
pub struct DimensionMapCache {
    pub dimension: String,
    pub regions: BTreeMap<RegionKey, RegionTile>,
    pub overviews: BTreeMap<RegionKey, OverviewTile>,
    pub max_regions: usize,
}

impl DimensionMapCache {
    /// Estimates region slot capacity from a RAM budget in MiB (each region is ~1.2 MiB).
    pub fn max_regions_for_mib(ram_mib: u32) -> usize {
        let clamped = ram_mib.clamp(16, 512) as usize;
        (clamped * 10 / 12).max(12)
    }

    pub fn new(dimension: impl Into<String>, ram_mib: u32) -> Self {
        Self {
            dimension: dimension.into(),
            regions: BTreeMap::new(),
            overviews: BTreeMap::new(),
            max_regions: Self::max_regions_for_mib(ram_mib),
        }
    }

    pub fn set_ram_mib(&mut self, ram_mib: u32) {
        self.max_regions = Self::max_regions_for_mib(ram_mib);
    }

    /// Gets or creates a region tile and stamps its LRU tick.
    pub fn get_or_create(&mut self, key: RegionKey, tick: u64) -> &mut RegionTile {
        let entry = self
            .regions
            .entry(key)
            .or_insert_with(|| RegionTile::new(key));
        entry.last_used_tick = tick;
        entry
    }

    /// Inserts a region loaded from disk (preserving newer edits if already resident).
    pub fn insert_loaded(&mut self, mut tile: RegionTile, tick: u64) {
        tile.last_used_tick = tick;
        let key = tile.key;
        self.overviews
            .entry(key)
            .or_insert_with(|| tile.build_overview(MapMode::Day));
        self.regions.entry(key).or_insert(tile);
    }

    /// Reads the column sample and biome name at world block `(wx, wz)` if resident.
    pub fn sample_at(&self, wx: i32, wz: i32) -> Option<(ColumnSample, &str)> {
        let key = RegionKey::from_block(wx, wz);
        let region = self.regions.get(&key)?;
        let lx = wx.rem_euclid(REGION_BLOCKS as i32) as usize;
        let lz = wz.rem_euclid(REGION_BLOCKS as i32) as usize;
        let col = region.get_column(lx, lz);
        if !col.is_populated() {
            return None;
        }
        Some((col, region.biome_name(col.biome_idx)))
    }

    /// Computes explored bounding box in world blocks across all loaded regions.
    pub fn explored_block_bounds(&self) -> Option<[i32; 4]> {
        let mut min_x = i32::MAX;
        let mut min_z = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_z = i32::MIN;
        for (key, reg) in &self.regions {
            if reg.populated_count == 0 {
                continue;
            }
            let (ox, oz) = key.origin_block();
            for lz in 0..REGION_BLOCKS {
                for lx in 0..REGION_BLOCKS {
                    if reg.columns[RegionTile::index(lx, lz)].is_populated() {
                        let wx = ox + lx as i32;
                        let wz = oz + lz as i32;
                        min_x = min_x.min(wx);
                        min_z = min_z.min(wz);
                        max_x = max_x.max(wx);
                        max_z = max_z.max(wz);
                    }
                }
            }
        }
        if min_x <= max_x && min_z <= max_z {
            Some([min_x, min_z, max_x, max_z])
        } else {
            None
        }
    }

    /// Evicts least-recently-used regions above `max_regions`, preserving their
    /// 32×32 overview thumbnails and returning any evicted dirty regions so the caller
    /// can flush them to disk before dropping.
    pub fn evict_lru(&mut self, protect_center: RegionKey) -> Vec<RegionTile> {
        let mut evicted_dirty = Vec::new();
        while self.regions.len() > self.max_regions {
            let victim = self
                .regions
                .iter()
                .filter(|(k, _)| {
                    (k.rx - protect_center.rx).abs() > 1 || (k.rz - protect_center.rz).abs() > 1
                })
                .min_by_key(|(_, r)| r.last_used_tick)
                .map(|(k, _)| *k);
            let Some(victim_key) = victim else {
                break;
            };
            if let Some(region) = self.regions.remove(&victim_key) {
                self.overviews
                    .insert(victim_key, region.build_overview(MapMode::Day));
                if region.dirty_disk {
                    evicted_dirty.push(region);
                }
            }
        }
        evicted_dirty
    }

    /// Collects all Skycraft POIs currently known in this dimension.
    pub fn all_skycraft_pois(&self) -> Vec<SkycraftPoi> {
        let mut out = Vec::new();
        for reg in self.regions.values() {
            out.extend(reg.pois.iter().cloned());
        }
        out
    }

    /// Renders an arbitrary world-space rectangle (`origin_x, origin_z`, `width × height` blocks)
    /// at `scale` blocks-per-pixel into an RGBA buffer (used for both minimap and PNG export).
    pub fn render_world_rect(
        &self,
        mode: MapMode,
        min_x: i32,
        min_z: i32,
        width: usize,
        height: usize,
        blocks_per_pixel: usize,
    ) -> Vec<u8> {
        let step = blocks_per_pixel.max(1) as i32;
        let mut out = vec![0u8; width * height * 4];
        for py in 0..height {
            let wz = min_z + (py as i32) * step;
            for px in 0..width {
                let wx = min_x + (px as i32) * step;
                let Some((col, biome)) = self.sample_at(wx, wz) else {
                    continue;
                };
                let north_h = self
                    .sample_at(wx, wz - 1)
                    .map(|(c, _)| c.height)
                    .unwrap_or(col.height);
                let west_h = self
                    .sample_at(wx - 1, wz)
                    .map(|(c, _)| c.height)
                    .unwrap_or(col.height);
                let rgba = shade_column(
                    mode,
                    col.base_rgb,
                    biome,
                    col.height,
                    north_h,
                    west_h,
                    col.sky_light,
                    col.block_light,
                    col.water_depth,
                    col.is_water(),
                    col.has_cave(),
                    col.cave_height,
                    col.cave_rgb,
                    col.cave_light,
                );
                let off = (py * width + px) * 4;
                out[off..off + 4].copy_from_slice(&rgba);
            }
        }
        out
    }
}

fn read_u8(buf: &[u8], cursor: &mut usize) -> Option<u8> {
    let v = *buf.get(*cursor)?;
    *cursor += 1;
    Some(v)
}

fn read_u16(buf: &[u8], cursor: &mut usize) -> Option<u16> {
    let slice: [u8; 2] = buf.get(*cursor..*cursor + 2)?.try_into().ok()?;
    *cursor += 2;
    Some(u16::from_le_bytes(slice))
}

fn read_i16(buf: &[u8], cursor: &mut usize) -> Option<i16> {
    let slice: [u8; 2] = buf.get(*cursor..*cursor + 2)?.try_into().ok()?;
    *cursor += 2;
    Some(i16::from_le_bytes(slice))
}

fn read_u32(buf: &[u8], cursor: &mut usize) -> Option<u32> {
    let slice: [u8; 4] = buf.get(*cursor..*cursor + 4)?.try_into().ok()?;
    *cursor += 4;
    Some(u32::from_le_bytes(slice))
}

fn read_i32(buf: &[u8], cursor: &mut usize) -> Option<i32> {
    let slice: [u8; 4] = buf.get(*cursor..*cursor + 4)?.try_into().ok()?;
    *cursor += 4;
    Some(i32::from_le_bytes(slice))
}
