//! Terrain block/biome color resolution and JourneyMap-class map mode shading.
//!
//! Supports five rendering modes:
//! - `Day`: sunlight surface with biome tint, water depth blending, and NW relief shading.
//! - `Night`: moonlit ambient with warm glowing block-light emission (`0..=15`).
//! - `Topo`: hypsometric elevation palette with crisp 8-block contour lines and relief.
//! - `Cave`: underground Y-slice floor shading with black void outside caverns.
//! - `Biome`: distinct deterministic biome map with subtle elevation contour lines.

/// Active map rendering layer/mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MapMode {
    #[default]
    Day,
    Night,
    Topo,
    Cave,
    Biome,
}

impl MapMode {
    pub const ALL: [Self; 5] = [Self::Day, Self::Night, Self::Topo, Self::Cave, Self::Biome];

    pub fn label(self) -> &'static str {
        match self {
            Self::Day => "Day",
            Self::Night => "Night",
            Self::Topo => "Topo",
            Self::Cave => "Cave",
            Self::Biome => "Biome",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Day => Self::Night,
            Self::Night => Self::Topo,
            Self::Topo => Self::Cave,
            Self::Cave => Self::Biome,
            Self::Biome => Self::Day,
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "night" => Self::Night,
            "topo" | "topographic" => Self::Topo,
            "cave" | "caves" | "underground" => Self::Cave,
            "biome" | "biomes" => Self::Biome,
            _ => Self::Day,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Night => "night",
            Self::Topo => "topo",
            Self::Cave => "cave",
            Self::Biome => "biome",
        }
    }
}

/// Strips `[prop=val,...]` from a serialized block state to get the base block ID.
pub fn block_id_from_state(state_str: &str) -> &str {
    state_str.split('[').next().unwrap_or(state_str)
}

/// Returns `true` if a block ID should be treated as transparent air / ignored ground cover
/// when scanning downward for the terrain surface.
pub fn is_air_or_skip(block_id: &str) -> bool {
    matches!(
        block_id,
        "minecraft:air"
            | "minecraft:cave_air"
            | "minecraft:void_air"
            | "minecraft:barrier"
            | "minecraft:light"
            | "minecraft:structure_void"
    )
}

/// Returns `true` if a block ID is water or a waterlogged fluid surface.
pub fn is_water_block(block_id: &str) -> bool {
    matches!(
        block_id,
        "minecraft:water"
            | "minecraft:bubble_column"
            | "minecraft:kelp"
            | "minecraft:kelp_plant"
            | "minecraft:seagrass"
            | "minecraft:tall_seagrass"
    )
}

/// Returns `true` if a block should receive grass/foliage biome tinting.
pub fn is_foliage_block(block_id: &str) -> bool {
    block_id == "minecraft:grass_block"
        || block_id == "minecraft:short_grass"
        || block_id == "minecraft:tall_grass"
        || block_id == "minecraft:fern"
        || block_id == "minecraft:large_fern"
        || block_id == "minecraft:vine"
        || block_id == "minecraft:sugar_cane"
        || block_id.ends_with("_leaves")
}

/// Returns a crisp, vibrant RGB fallback color for a block ID + biome when native
/// `block_state_map_color` is unavailable or needs refinement.
pub fn block_color_rgb(block_id: &str, biome_id: &str, native_rgb: Option<[u8; 3]>) -> [u8; 3] {
    // Explicit high-clarity overrides for iconic natural & Skycraft blocks.
    if let Some(special) = special_block_rgb(block_id, biome_id) {
        return special;
    }

    if let Some(rgb) = native_rgb
        && rgb != [0, 0, 0]
    {
        if is_foliage_block(block_id) {
            return multiply_rgb(rgb, biome_foliage_tint(biome_id));
        }
        return rgb;
    }

    // Fallback keyword classifier for modded blocks without a map color.
    let path = block_id.split(':').nth(1).unwrap_or(block_id);
    if path.contains("water") {
        biome_water_rgb(biome_id)
    } else if path.contains("lava") || path.contains("magma") {
        [224, 96, 28]
    } else if path.contains("snow") || path.contains("powder_snow") {
        [240, 246, 250]
    } else if path.contains("ice") {
        [156, 198, 242]
    } else if path.contains("sand") && path.contains("red") {
        [196, 112, 56]
    } else if path.contains("sand") {
        [222, 206, 152]
    } else if path.contains("grass") || path.contains("moss") {
        biome_grass_rgb(biome_id)
    } else if path.contains("leaves") {
        scale_rgb(biome_foliage_tint(biome_id), 0.78)
    } else if path.contains("deepslate") || path.contains("blackstone") || path.contains("basalt") {
        [72, 74, 82]
    } else if path.contains("nether") || path.contains("crimson") {
        [116, 48, 48]
    } else if path.contains("warped") {
        [44, 128, 122]
    } else if path.contains("end_stone") {
        [218, 222, 162]
    } else if path.contains("terracotta") {
        [156, 94, 72]
    } else if path.contains("log") || path.contains("plank") || path.contains("wood") {
        [134, 102, 68]
    } else if path.contains("copper") || path.contains("brass") {
        [194, 128, 72]
    } else if path.contains("gold") {
        [232, 194, 62]
    } else if path.contains("iron") || path.contains("steel") {
        [182, 186, 192]
    } else if path.contains("diamond") || path.contains("aether") {
        [92, 206, 218]
    } else if path.contains("stone") || path.contains("cobble") || path.contains("gravel") {
        [124, 128, 134]
    } else if path.contains("dirt") || path.contains("podzol") || path.contains("mud") {
        [128, 92, 64]
    } else {
        // Deterministic muted hash color so modded blocks are still visually distinct.
        let h = crate::core::crc32::crc32(block_id.as_bytes());
        [
            80 + ((h & 0xFF) as u8 / 2),
            80 + (((h >> 8) & 0xFF) as u8 / 2),
            80 + (((h >> 16) & 0xFF) as u8 / 2),
        ]
    }
}

fn special_block_rgb(block_id: &str, biome_id: &str) -> Option<[u8; 3]> {
    match block_id {
        "minecraft:grass_block" => Some(biome_grass_rgb(biome_id)),
        "minecraft:water" | "minecraft:bubble_column" => Some(biome_water_rgb(biome_id)),
        "minecraft:lava" => Some([232, 102, 24]),
        "minecraft:snow" | "minecraft:snow_block" | "minecraft:powder_snow" => Some([242, 247, 252]),
        "minecraft:cherry_leaves" => Some([236, 168, 194]),
        "minecraft:spruce_leaves" => Some([78, 114, 78]),
        "minecraft:birch_leaves" => Some([116, 152, 86]),
        "minecraft:mangrove_leaves" => Some([106, 138, 66]),
        "minecraft:azalea_leaves" | "minecraft:flowering_azalea_leaves" => Some([114, 158, 72]),
        "minecraft:sand" | "minecraft:sandstone" => Some([222, 206, 152]),
        "minecraft:red_sand" | "minecraft:red_sandstone" => Some([194, 108, 52]),
        "minecraft:mycelium" => Some([124, 104, 116]),
        "minecraft:podzol" => Some([112, 82, 52]),
        "minecraft:netherrack" => Some([112, 46, 46]),
        "minecraft:soul_sand" | "minecraft:soul_soil" => Some([86, 68, 58]),
        "minecraft:crimson_nylium" => Some([148, 44, 54]),
        "minecraft:warped_nylium" => Some([38, 134, 128]),
        "minecraft:end_stone" => Some([219, 224, 162]),
        "minecraft:obsidian" | "minecraft:crying_obsidian" => Some([42, 32, 58]),
        // Horizon Skycraft blocks for instant visual recognition on the map.
        "skycraft:ship_helm" => Some([224, 176, 68]),
        "skycraft:mooring_post" => Some([216, 160, 58]),
        "skycraft:balloon_envelope" => Some([226, 214, 186]),
        "skycraft:ship_propeller" => Some([178, 132, 74]),
        "skycraft:aether_thruster" => Some([96, 196, 218]),
        "skycraft:ion_thruster" => Some([78, 162, 232]),
        "skycraft:plasma_thruster" => Some([182, 102, 236]),
        "skycraft:aether_capacitor" => Some([84, 186, 198]),
        _ => None,
    }
}

/// Biome-aware grass base RGB.
pub fn biome_grass_rgb(biome_id: &str) -> [u8; 3] {
    let b = biome_id.split(':').nth(1).unwrap_or(biome_id);
    if b.contains("desert") || b.contains("badlands") || b.contains("savanna") {
        [172, 168, 92]
    } else if b.contains("swamp") || b.contains("mangrove") {
        [98, 118, 66]
    } else if b.contains("jungle") || b.contains("bamboo") {
        [86, 176, 64]
    } else if b.contains("taiga") || b.contains("grove") || b.contains("snow") || b.contains("frozen") {
        [104, 148, 108]
    } else if b.contains("dark_forest") {
        [82, 128, 66]
    } else if b.contains("cherry") || b.contains("meadow") {
        [124, 186, 102]
    } else if b.contains("mushroom") {
        [104, 184, 88]
    } else if b.contains("pale_garden") {
        [128, 136, 122]
    } else {
        [114, 174, 78]
    }
}

/// Biome-aware foliage multiplier RGB (`255` = identity).
pub fn biome_foliage_tint(biome_id: &str) -> [u8; 3] {
    let g = biome_grass_rgb(biome_id);
    [
        g[0].saturating_add(44),
        g[1].saturating_add(44),
        g[2].saturating_add(44),
    ]
}

/// Biome-aware shallow water RGB.
pub fn biome_water_rgb(biome_id: &str) -> [u8; 3] {
    let b = biome_id.split(':').nth(1).unwrap_or(biome_id);
    if b.contains("warm_ocean") {
        [52, 186, 198]
    } else if b.contains("lukewarm") {
        [52, 152, 198]
    } else if b.contains("cold") || b.contains("frozen") {
        [52, 92, 168]
    } else if b.contains("swamp") || b.contains("mangrove") {
        [84, 114, 96]
    } else {
        [56, 118, 206]
    }
}

/// Distinct, readable RGB color for Biome Map Mode.
pub fn biome_mode_rgb(biome_id: &str) -> [u8; 3] {
    let b = biome_id.split(':').nth(1).unwrap_or(biome_id);
    match b {
        "plains" | "sunflower_plains" => [140, 196, 98],
        "meadow" => [156, 212, 116],
        "forest" | "flower_forest" => [72, 146, 68],
        "birch_forest" | "old_growth_birch_forest" => [138, 178, 108],
        "dark_forest" => [54, 96, 48],
        "pale_garden" => [152, 158, 150],
        "cherry_grove" => [240, 166, 198],
        "taiga" | "old_growth_pine_taiga" | "old_growth_spruce_taiga" => [76, 128, 104],
        "snowy_taiga" | "snowy_plains" | "ice_spikes" | "frozen_peaks" | "snowy_slopes" => [216, 232, 244],
        "grove" => [168, 202, 206],
        "jungle" | "sparse_jungle" | "bamboo_jungle" => [56, 164, 58],
        "swamp" => [96, 122, 74],
        "mangrove_swamp" => [112, 134, 70],
        "desert" => [234, 210, 136],
        "savanna" | "savanna_plateau" | "windswept_savanna" => [194, 176, 98],
        "badlands" | "eroded_badlands" | "wooded_badlands" => [206, 112, 62],
        "ocean" | "deep_ocean" => [44, 98, 186],
        "cold_ocean" | "deep_cold_ocean" | "frozen_ocean" | "deep_frozen_ocean" => [48, 76, 158],
        "lukewarm_ocean" | "deep_lukewarm_ocean" => [54, 142, 194],
        "warm_ocean" => [64, 192, 204],
        "river" | "frozen_river" => [68, 144, 218],
        "beach" | "snowy_beach" => [236, 224, 168],
        "stony_shore" | "stony_peaks" | "jagged_peaks" | "windswept_hills" | "windswept_gravelly_hills" => {
            [144, 148, 156]
        }
        "mushroom_fields" => [156, 112, 158],
        "nether_wastes" => [146, 56, 56],
        "crimson_forest" => [186, 48, 66],
        "warped_forest" => [48, 158, 148],
        "soul_sand_valley" => [102, 86, 76],
        "basalt_deltas" => [94, 90, 102],
        "the_end" | "end_highlands" | "end_midlands" | "small_end_islands" | "end_barrens" => {
            [212, 214, 148]
        }
        _ => {
            let h = crate::core::crc32::crc32(biome_id.as_bytes());
            [
                76 + ((h & 0xFF) as u8 / 2),
                76 + (((h >> 8) & 0xFF) as u8 / 2),
                76 + (((h >> 16) & 0xFF) as u8 / 2),
            ]
        }
    }
}

/// Shades a single column pixel into RGBA `[r, g, b, a]` for the requested `MapMode`.
#[allow(clippy::too_many_arguments)]
pub fn shade_column(
    mode: MapMode,
    base_rgb: [u8; 3],
    biome_id: &str,
    height: i16,
    north_height: i16,
    west_height: i16,
    sky_light: u8,
    block_light: u8,
    water_depth: u8,
    is_water: bool,
    cave_present: bool,
    cave_height: i16,
    cave_rgb: [u8; 3],
    cave_light: u8,
) -> [u8; 4] {
    // North-West elevation delta for relief shading (classic JourneyMap / Cartographer depth).
    let slope = (i32::from(height) - i32::from(north_height))
        + (i32::from(height) - i32::from(west_height));
    let relief: f32 = if is_water {
        1.0
    } else if slope > 0 {
        (1.0 + (slope.min(6) as f32) * 0.045).min(1.24)
    } else if slope < 0 {
        (1.0 + (slope.max(-6) as f32) * 0.042).max(0.74)
    } else {
        1.0
    };

    match mode {
        MapMode::Day => {
            let mut rgb = base_rgb;
            if is_water && water_depth > 0 {
                let d = (f32::from(water_depth.min(20)) / 20.0).clamp(0.0, 1.0);
                let deep = [18.0_f32, 42.0, 98.0];
                rgb = [
                    lerp_u8(rgb[0], deep[0], d * 0.65),
                    lerp_u8(rgb[1], deep[1], d * 0.65),
                    lerp_u8(rgb[2], deep[2], d * 0.55),
                ];
            }
            let shaded = scale_rgb(rgb, relief);
            [shaded[0], shaded[1], shaded[2], 255]
        }
        MapMode::Night => {
            let mut rgb = base_rgb;
            if is_water && water_depth > 0 {
                let d = (f32::from(water_depth.min(20)) / 20.0).clamp(0.0, 1.0);
                rgb = [
                    lerp_u8(rgb[0], 10.0, d * 0.7),
                    lerp_u8(rgb[1], 24.0, d * 0.7),
                    lerp_u8(rgb[2], 62.0, d * 0.6),
                ];
            }
            // Cool blue moonlight baseline, boosted by warm block light (torches, lanterns, lava).
            let sky_factor = 0.24 + (f32::from(sky_light.min(15)) / 15.0) * 0.14;
            let torch = (f32::from(block_light.min(15)) / 15.0).powf(1.35);
            let r = (f32::from(rgb[0]) * (sky_factor * 0.80 + torch * 0.92) * relief + torch * 26.0)
                .clamp(0.0, 255.0) as u8;
            let g = (f32::from(rgb[1]) * (sky_factor * 0.92 + torch * 0.78) * relief + torch * 14.0)
                .clamp(0.0, 255.0) as u8;
            let b = (f32::from(rgb[2]) * (sky_factor * 1.25 + torch * 0.50) * relief)
                .clamp(0.0, 255.0) as u8;
            [r, g, b, 255]
        }
        MapMode::Topo => {
            let topo = if is_water {
                let d = (f32::from(water_depth.min(24)) / 24.0).clamp(0.0, 1.0);
                [
                    lerp_u8(66, 20.0, d),
                    lerp_u8(136, 54.0, d),
                    lerp_u8(206, 128.0, d),
                ]
            } else {
                hypsometric_rgb(height)
            };
            // Crisp contour line whenever the 8-block elevation band crosses N or W.
            let band = i32::from(height).div_euclid(8);
            let n_band = i32::from(north_height).div_euclid(8);
            let w_band = i32::from(west_height).div_euclid(8);
            let contour = if !is_water && (band != n_band || band != w_band) {
                0.70
            } else {
                relief
            };
            let shaded = scale_rgb(topo, contour);
            [shaded[0], shaded[1], shaded[2], 255]
        }
        MapMode::Cave => {
            if !cave_present {
                return [10, 12, 16, 255];
            }
            // Depth tint + block light illumination for underground caverns.
            let depth_factor = ((f32::from(cave_height) + 64.0) / 192.0).clamp(0.35, 1.15);
            let lit = 0.52 + (f32::from(cave_light.min(15)) / 15.0) * 0.65;
            let s = (depth_factor * lit).clamp(0.30, 1.30);
            let shaded = scale_rgb(cave_rgb, s);
            [shaded[0], shaded[1], shaded[2], 255]
        }
        MapMode::Biome => {
            let mut rgb = biome_mode_rgb(biome_id);
            let band = i32::from(height).div_euclid(12);
            let n_band = i32::from(north_height).div_euclid(12);
            let w_band = i32::from(west_height).div_euclid(12);
            let mult = if band != n_band || band != w_band {
                0.86
            } else {
                0.92 + (relief - 1.0) * 0.45
            };
            rgb = scale_rgb(rgb, mult);
            [rgb[0], rgb[1], rgb[2], 255]
        }
    }
}

/// Hypsometric elevation tint ramp for Topographic mode (`-64..=320`).
pub fn hypsometric_rgb(y: i16) -> [u8; 3] {
    let stops: &[(i16, [u8; 3])] = &[
        (-64, [52, 62, 74]),
        (0, [74, 118, 92]),
        (63, [118, 174, 102]),
        (96, [182, 198, 118]),
        (144, [212, 172, 112]),
        (196, [172, 134, 106]),
        (256, [224, 224, 228]),
        (320, [246, 250, 255]),
    ];
    if y <= stops[0].0 {
        return stops[0].1;
    }
    for w in stops.windows(2) {
        let (y0, c0) = w[0];
        let (y1, c1) = w[1];
        if y <= y1 {
            let t = f32::from(y - y0) / f32::from((y1 - y0).max(1));
            return [
                lerp_u8(c0[0], f32::from(c1[0]), t),
                lerp_u8(c0[1], f32::from(c1[1]), t),
                lerp_u8(c0[2], f32::from(c1[2]), t),
            ];
        }
    }
    stops[stops.len() - 1].1
}

#[inline]
pub fn scale_rgb(rgb: [u8; 3], factor: f32) -> [u8; 3] {
    [
        (f32::from(rgb[0]) * factor).clamp(0.0, 255.0) as u8,
        (f32::from(rgb[1]) * factor).clamp(0.0, 255.0) as u8,
        (f32::from(rgb[2]) * factor).clamp(0.0, 255.0) as u8,
    ]
}

#[inline]
pub fn multiply_rgb(a: [u8; 3], b: [u8; 3]) -> [u8; 3] {
    [
        ((u16::from(a[0]) * u16::from(b[0])) / 255) as u8,
        ((u16::from(a[1]) * u16::from(b[1])) / 255) as u8,
        ((u16::from(a[2]) * u16::from(b[2])) / 255) as u8,
    ]
}

#[inline]
fn lerp_u8(a: u8, b: f32, t: f32) -> u8 {
    (f32::from(a) + (b - f32::from(a)) * t.clamp(0.0, 1.0)).clamp(0.0, 255.0) as u8
}
