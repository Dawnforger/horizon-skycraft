//! Hull assembly, block classification, mass/lift/thrust budgets, and safe capture rules.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Hard block limit for a single airship assembly (matches Create contraption budget).
pub const MAX_HULL_BLOCKS: usize = 2048;

pub const ID_HELM: &str = "skycraft:ship_helm";
pub const ID_PILOT_SEAT: &str = "skycraft:pilot_seat";
pub const ID_PORTAL_GEN: &str = "skycraft:portal_generator";
pub const ENTITY_SEAT: &str = "skycraft:seat";
pub const ID_ANCHOR: &str = "skycraft:ship_anchor";
pub const ID_BALLOON: &str = "skycraft:balloon_envelope";
pub const ID_PROPELLER: &str = "skycraft:ship_propeller";
pub const ID_THRUSTER: &str = "skycraft:aether_thruster";
pub const ID_ION_THRUSTER: &str = "skycraft:ion_thruster";
pub const ID_PLASMA_THRUSTER: &str = "skycraft:plasma_thruster";
pub const ID_CAPACITOR: &str = "skycraft:aether_capacitor";
pub const ID_GYRO: &str = "skycraft:rcs_gyro";
pub const ID_BOILER: &str = "skycraft:steam_boiler";
pub const ID_BALLAST: &str = "skycraft:ballast_tank";
pub const ID_MOORING: &str = "skycraft:mooring_post";
pub const ID_SIGNAL_PULSE: &str = "skycraft:signal_pulse";
pub const ITEM_SIGNAL_LINK: &str = "skycraft:signal_link";

/// Number of programmable Signal Link trigger slots on each Ship Helm.
pub const MAX_SIGNAL_LINKS: usize = 6;

/// Altitude where atmosphere starts thinning out (full 100% density below this).
pub const ATMO_FULL_Y: f64 = 160.0;
/// Altitude where unpressurized cabins get a thin-atmosphere warning.
pub const THIN_ATMO_Y: f64 = 240.0;
/// Karman line: zero atmospheric density and microgravity above this altitude.
pub const KARMAN_Y: f64 = 280.0;

/// Tiered FE thruster specifications (Tier 1 Aether, Tier 2 Ion, Tier 3 Plasma).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThrusterSpec {
    pub tier: u8,
    pub capacity_fe: u64,
    pub forward_thrust: f64,
    pub vertical_lift: f64,
    pub horiz_fe_per_tick: u64,
    pub vert_fe_per_tick: u64,
}

pub const SPEC_AETHER_THRUSTER: ThrusterSpec = ThrusterSpec {
    tier: 1,
    capacity_fe: 50_000,
    forward_thrust: 22.0,
    vertical_lift: 28.0,
    horiz_fe_per_tick: 25,
    vert_fe_per_tick: 12,
};

pub const SPEC_ION_THRUSTER: ThrusterSpec = ThrusterSpec {
    tier: 2,
    capacity_fe: 250_000,
    forward_thrust: 40.0,
    vertical_lift: 46.0,
    horiz_fe_per_tick: 15,
    vert_fe_per_tick: 8,
};

pub const SPEC_PLASMA_THRUSTER: ThrusterSpec = ThrusterSpec {
    tier: 3,
    capacity_fe: 1_000_000,
    forward_thrust: 78.0,
    vertical_lift: 95.0,
    horiz_fe_per_tick: 60,
    vert_fe_per_tick: 30,
};

/// Returns the FE thruster specification for a block ID, if it is a thruster.
pub fn thruster_spec(block_id: &str) -> Option<ThrusterSpec> {
    match block_id {
        ID_THRUSTER => Some(SPEC_AETHER_THRUSTER),
        ID_ION_THRUSTER => Some(SPEC_ION_THRUSTER),
        ID_PLASMA_THRUSTER => Some(SPEC_PLASMA_THRUSTER),
        _ => None,
    }
}

/// Returns the FE storage capacity of any ship energy block (thrusters, capacitors, or portal generators).
pub fn block_energy_capacity(block_id: &str) -> Option<u64> {
    if block_id == ID_CAPACITOR {
        Some(CAPACITOR_FE)
    } else if block_id == ID_PORTAL_GEN {
        Some(PORTAL_GEN_FE)
    } else {
        thruster_spec(block_id).map(|s| s.capacity_fe)
    }
}

/// Orientation family for directional Skycraft blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FacingKind {
    /// 4 horizontal cardinals (`north`, `east`, `south`, `west`).
    Horizontal,
    /// Full 6-way orientation (`north`, `east`, `south`, `west`, `up`, `down`).
    SixWay,
}

/// Returns the orientation family of any directional Skycraft block, or `None` if non-directional.
pub fn directional_block_kind(block_id: &str) -> Option<FacingKind> {
    match block_id {
        ID_HELM | ID_PILOT_SEAT | ID_PORTAL_GEN | ID_BOILER => Some(FacingKind::Horizontal),
        ID_PROPELLER | ID_THRUSTER | ID_ION_THRUSTER | ID_PLASMA_THRUSTER => {
            Some(FacingKind::SixWay)
        }
        _ => None,
    }
}

/// Computes horizontal `facing` in the direction the placing player is looking
/// (ideal for seats/chairs placed behind a Ship Helm so the chair faces straight into the Helm).
pub fn facing_away_from_yaw(yaw_deg: f32) -> &'static str {
    if !yaw_deg.is_finite() {
        return "north";
    }
    let norm = yaw_deg.rem_euclid(360.0);
    match ((norm + 45.0) / 90.0).floor() as i32 % 4 {
        0 => "south",
        1 => "west",
        2 => "north",
        _ => "east",
    }
}

/// Converts a cardinal `facing` string into Minecraft yaw degrees (`south=0, west=90, north=180, east=270`).
pub fn facing_to_yaw_deg(facing: &str) -> f32 {
    match facing {
        "south" => 0.0,
        "west" => 90.0,
        "north" => 180.0,
        "east" => 270.0,
        _ => 180.0,
    }
}

/// Returns the `(dx, dz)` unit block offset in the direction of a cardinal `facing`.
pub fn facing_to_offset_xz(facing: &str) -> [i32; 2] {
    match facing {
        "north" => [0, -1],
        "east" => [1, 0],
        "south" => [0, 1],
        "west" => [-1, 0],
        _ => [0, -1],
    }
}

/// Returns the opposite cardinal `facing` string.
pub fn opposite_facing(facing: &str) -> &'static str {
    match facing {
        "north" => "south",
        "east" => "west",
        "south" => "north",
        "west" => "east",
        _ => "south",
    }
}

/// Seat entity Y offset inside a `skycraft:pilot_seat` block (`0.42 + 0.10 entity height = 0.52`,
/// placing the captain's seated hips right on top of the 7.9px plush tan leather cushion).
pub const PILOT_SEAT_LOCAL_Y: f64 = 0.42;

/// Picks the best ship-local `(pos, yaw_deg)` seat spot for the ship's pilot:
/// 1. Nearest `skycraft:pilot_seat` block within 5 blocks of the Ship Helm (`[0, 0, 0]`).
/// 2. Otherwise an automatic invisible seat 1 block in front of the Helm's console face
///    (facing back into the holographic visor), falling back to above the Helm if blocked.
pub fn find_pilot_seat_local(blocks: &[VesselBlock]) -> ([f64; 3], f32) {
    let best_chair = blocks
        .iter()
        .filter(|b| b.block_id == ID_PILOT_SEAT)
        .filter_map(|b| {
            let d2 = b.local[0] * b.local[0] + b.local[1] * b.local[1] + b.local[2] * b.local[2];
            (d2 <= 25).then_some((d2, b))
        })
        .min_by_key(|(d2, _)| *d2)
        .map(|(_, b)| b);

    if let Some(chair) = best_chair {
        let facing = chair
            .properties
            .get("facing")
            .map(String::as_str)
            .unwrap_or("north");
        return (
            [
                f64::from(chair.local[0]) + 0.5,
                f64::from(chair.local[1]) + PILOT_SEAT_LOCAL_Y,
                f64::from(chair.local[2]) + 0.5,
            ],
            facing_to_yaw_deg(facing),
        );
    }

    // Automatic invisible seat right in front of the Ship Helm console face.
    let helm_facing = blocks
        .iter()
        .find(|b| b.local == [0, 0, 0] && b.block_id == ID_HELM)
        .and_then(|b| b.properties.get("facing").map(String::as_str))
        .unwrap_or("north");
    let off = facing_to_offset_xz(helm_facing);
    let stand_cell = [off[0], 0, off[1]];
    let blocked = blocks.iter().any(|b| b.local == stand_cell);
    let yaw = facing_to_yaw_deg(opposite_facing(helm_facing));
    if !blocked {
        (
            [
                f64::from(stand_cell[0]) + 0.5,
                PILOT_SEAT_LOCAL_Y,
                f64::from(stand_cell[2]) + 0.5,
            ],
            yaw,
        )
    } else {
        ([0.5, 1.15, 0.5], yaw)
    }
}

/// Computes horizontal `facing` toward the placing player from Minecraft yaw degrees
/// (`0` = looking South -> faces `north`, `90` = West -> `east`, `180` = North -> `south`, `270` = East -> `west`).
pub fn horizontal_facing_from_yaw(yaw_deg: f32) -> &'static str {
    if !yaw_deg.is_finite() {
        return "north";
    }
    let norm = yaw_deg.rem_euclid(360.0);
    match ((norm + 45.0) / 90.0).floor() as i32 % 4 {
        0 => "north",
        1 => "east",
        2 => "south",
        _ => "west",
    }
}

/// Computes 6-way `facing` pointing toward the placing player from yaw and pitch degrees
/// (Minecraft pitch: `+90` looking straight down -> `up`, `-90` looking straight up -> `down`).
pub fn six_way_facing_from_look(yaw_deg: f32, pitch_deg: f32) -> &'static str {
    if pitch_deg.is_finite() {
        if pitch_deg >= 45.0 {
            return "up";
        }
        if pitch_deg <= -45.0 {
            return "down";
        }
    }
    horizontal_facing_from_yaw(yaw_deg)
}

/// Cycles a directional block's `facing` value forward (or backward when `reverse == true`).
pub fn next_wrench_facing(current: &str, kind: FacingKind, reverse: bool) -> &'static str {
    const RING_4: [&str; 4] = ["north", "east", "south", "west"];
    const RING_6: [&str; 6] = ["north", "east", "south", "west", "up", "down"];
    let ring: &[&str] = match kind {
        FacingKind::Horizontal => &RING_4,
        FacingKind::SixWay => &RING_6,
    };
    let len = ring.len();
    let idx = ring.iter().position(|&d| d == current).unwrap_or(0);
    let next = if reverse {
        (idx + len - 1) % len
    } else {
        (idx + 1) % len
    };
    ring[next]
}

/// Backwards-compatible constants for Tier 1 Aether Thruster & Capacitor.
#[allow(dead_code)] // Exported constant retained for compatibility with Slice 1/2 callers.
pub const THRUSTER_VERTICAL_LIFT: f64 = SPEC_AETHER_THRUSTER.vertical_lift;
pub const THRUSTER_FORWARD_THRUST: f64 = SPEC_AETHER_THRUSTER.forward_thrust;
/// Vacuum yaw torque provided by one `skycraft:rcs_gyro`.
pub const GYRO_YAW_TORQUE: f64 = 24.0;
/// Energy capacity (FE) per `skycraft:aether_capacitor`.
pub const CAPACITOR_FE: u64 = 250_000;
/// Energy capacity (FE) per `skycraft:portal_generator`.
pub const PORTAL_GEN_FE: u64 = 250_000;
/// FE consumed to tear open one ship-sized dimensional rift portal.
pub const PORTAL_OPEN_COST_FE: u64 = 50_000;
/// Energy capacity (FE) per Tier 1 `skycraft:aether_thruster`.
pub const THRUSTER_FE: u64 = SPEC_AETHER_THRUSTER.capacity_fe;

/// Computes the recommended dimensional rift passage radius (in blocks) for a hull spanning
/// `min_local..=max_local`, leaving generous clearance so the entire ship flies smoothly through.
pub fn compute_portal_radius(min_local: [i32; 3], max_local: [i32; 3]) -> f32 {
    let sx = (max_local[0] - min_local[0] + 1).max(1) as f32;
    let sy = (max_local[1] - min_local[1] + 1).max(1) as f32;
    let sz = (max_local[2] - min_local[2] + 1).max(1) as f32;
    let span = sx.max(sy).max(sz);
    (0.5 * span + 3.0).clamp(5.5, 24.0)
}

/// Computes `(portal_center, face_back_yaw_deg, radius)` placed directly ahead of a flying
/// ship's bow so the captain can fly straight through it.
pub fn compute_bow_portal_spawn(
    pos: [f64; 3],
    pose_yaw_deg: f32,
    bow_yaw_deg: f32,
    min_local: [i32; 3],
    max_local: [i32; 3],
    radius_override: u8,
) -> ([f64; 3], f32, f32) {
    let radius = if radius_override >= 3 {
        f32::from(radius_override).clamp(3.0, 24.0)
    } else {
        compute_portal_radius(min_local, max_local)
    };
    let sx = (max_local[0] - min_local[0] + 1).max(1) as f64;
    let sz = (max_local[2] - min_local[2] + 1).max(1) as f64;
    let mid_y = 0.5 * f64::from(min_local[1] + max_local[1] + 1);
    let heading_deg = (pose_yaw_deg + bow_yaw_deg).rem_euclid(360.0);
    let rad = f64::from(heading_deg).to_radians();
    let fwd_x = -rad.sin();
    let fwd_z = rad.cos();
    let stand_off = 0.5 * sx.max(sz) + f64::from(radius) + 6.0;
    let center = [
        pos[0] + 0.5 + fwd_x * stand_off,
        pos[1] + mid_y,
        pos[2] + 0.5 + fwd_z * stand_off,
    ];
    let face_back_yaw = (heading_deg + 180.0).rem_euclid(360.0);
    (center, face_back_yaw, radius)
}

/// Applies vanilla Overworld <-> Nether 8:1 coordinate scaling (and safe End island offset)
/// when calculating the default arrival coordinates in `dst_dim`.
pub fn scaled_target_xz(src_dim: &str, dst_dim: &str, pos: [f64; 3]) -> [i32; 2] {
    let (x, z) = (pos[0], pos[2]);
    if src_dim == "minecraft:overworld" && dst_dim == "minecraft:the_nether" {
        [(x / 8.0).round() as i32, (z / 8.0).round() as i32]
    } else if src_dim == "minecraft:the_nether" && dst_dim == "minecraft:overworld" {
        [(x * 8.0).round() as i32, (z * 8.0).round() as i32]
    } else if dst_dim == "minecraft:the_end" {
        // Keep clear of the central obsidian pillar ring while framing the End island nicely.
        let r2 = x * x + z * z;
        if r2 < 64.0 * 64.0 {
            [88, 0]
        } else {
            [x.round() as i32, z.round() as i32]
        }
    } else {
        [x.round() as i32, z.round() as i32]
    }
}

/// Deterministic expanding-spiral 3D airspace scanner: searches outward from `hint_xz` and
/// `prefer_y` inside `[y_min, y_max]` for a 100% clear bounding box covering
/// `[min_local - margin ..= max_local + margin]` so an arriving ship never clips terrain.
#[allow(clippy::too_many_arguments)]
pub fn find_safe_airspace<F>(
    hint_xz: [i32; 2],
    min_local: [i32; 3],
    max_local: [i32; 3],
    y_min: i32,
    y_max: i32,
    prefer_y: i32,
    margin: i32,
    mut is_clear: F,
) -> Option<[i32; 3]>
where
    F: FnMut([i32; 3]) -> bool,
{
    let low_y = y_min - min_local[1] + margin;
    let high_y = y_max - max_local[1] - margin;
    if low_y > high_y {
        return None;
    }
    let start_y = prefer_y.clamp(low_y, high_y);

    // Build vertical search order radiating outward from `start_y` in 4-block steps.
    let mut y_candidates = Vec::new();
    y_candidates.push(start_y);
    let mut step = 4;
    while start_y + step <= high_y || start_y - step >= low_y {
        if start_y + step <= high_y {
            y_candidates.push(start_y + step);
        }
        if start_y - step >= low_y {
            y_candidates.push(start_y - step);
        }
        step += 4;
    }

    // Horizontal expanding spiral rings (0, 8, 16, 24, 36, 48, 64 blocks).
    const RADII: [i32; 7] = [0, 8, 16, 24, 36, 48, 64];
    const DIRS: [[i32; 2]; 8] = [
        [1, 0],
        [-1, 0],
        [0, 1],
        [0, -1],
        [1, 1],
        [1, -1],
        [-1, 1],
        [-1, -1],
    ];

    let x0 = min_local[0] - margin;
    let x1 = max_local[0] + margin;
    let ly0 = min_local[1] - margin;
    let ly1 = max_local[1] + margin;
    let z0 = min_local[2] - margin;
    let z1 = max_local[2] + margin;

    for &r in &RADII {
        let offsets: &[[i32; 2]] = if r == 0 { &[[0, 0]] } else { &DIRS };
        for &[dx, dz] in offsets {
            let cx = hint_xz[0] + dx * r;
            let cz = hint_xz[1] + dz * r;
            'next_y: for &cy in &y_candidates {
                for dy in ly0..=ly1 {
                    for dx_b in x0..=x1 {
                        for dz_b in z0..=z1 {
                            if !is_clear([cx + dx_b, cy + dy, cz + dz_b]) {
                                continue 'next_y;
                            }
                        }
                    }
                }
                return Some([cx, cy, cz]);
            }
        }
    }
    None
}

/// Redstone emission mode for a slotted Signal Link.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SignalMode {
    /// Emits a 10-tick (0.5s) strength-15 redstone pulse on trigger.
    #[default]
    Pulse,
    /// Toggles strength-15 redstone ON/OFF each time the trigger is pressed.
    Toggle,
}

impl SignalMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pulse => "PULSE",
            Self::Toggle => "TOG",
        }
    }

    pub fn from_u8(v: u8) -> Self {
        if v == 1 { Self::Toggle } else { Self::Pulse }
    }

    pub fn as_u8(self) -> u8 {
        match self {
            Self::Pulse => 0,
            Self::Toggle => 1,
        }
    }
}

/// One Signal Link slotted into a Ship Helm control bank.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignalLinkEntry {
    pub slot: u8,
    pub target_world: [i32; 3],
    pub target_face: [i32; 3],
    /// Relative offset from helm when the target block was captured inside the ship hull.
    pub local_pos: Option<[i32; 3]>,
    pub block_id: String,
    pub label: String,
    /// Normalized physical key name (e.g. `key.keyboard.1`, `key.keyboard.r`).
    pub key: String,
    pub mode: SignalMode,
    pub active: bool,
}

impl SignalLinkEntry {
    pub fn default_key_for_slot(slot: u8) -> String {
        match slot {
            0 => "key.keyboard.1",
            1 => "key.keyboard.2",
            2 => "key.keyboard.3",
            3 => "key.keyboard.4",
            4 => "key.keyboard.5",
            _ => "key.keyboard.6",
        }
        .to_owned()
    }
}

/// Atmospheric flight regime for telemetry, UI badges, and physics tuning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlightRegime {
    Atmosphere,
    Stratosphere,
    Space,
}

impl FlightRegime {
    /// Short uppercase badge suitable for the Helm Dashboard and Pilot HUD.
    pub fn label(self) -> &'static str {
        match self {
            Self::Atmosphere => "ATMO",
            Self::Stratosphere => "STRATO",
            Self::Space => "SPACE",
        }
    }
}

/// Smooth atmospheric density curve: `1.0` at `Y <= 160`, cosine taper to `0.0` at `Y >= 280`.
pub fn atmosphere_density(y: f64) -> f64 {
    if y <= ATMO_FULL_Y {
        1.0
    } else if y >= KARMAN_Y {
        0.0
    } else {
        let t = (y - ATMO_FULL_Y) / (KARMAN_Y - ATMO_FULL_Y);
        0.5 * (1.0 + (std::f64::consts::PI * t).cos())
    }
}

/// Classifies the current flight regime from world altitude `y`.
pub fn flight_regime(y: f64) -> FlightRegime {
    let rho = atmosphere_density(y);
    if rho > 0.65 {
        FlightRegime::Atmosphere
    } else if rho > 0.0 {
        FlightRegime::Stratosphere
    } else {
        FlightRegime::Space
    }
}

/// Functional role of a block inside an airship or spaceship hull.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BlockRole {
    Helm,
    Balloon,
    Propeller,
    Thruster,
    Capacitor,
    Gyro,
    Boiler,
    Ballast,
    Seat,
    PortalGen,
    Storage,
    Hull,
}

impl BlockRole {
    /// Classifies a block by its namespaced ID.
    pub fn classify(block_id: &str) -> Self {
        match block_id {
            ID_HELM => Self::Helm,
            ID_BALLOON => Self::Balloon,
            ID_PROPELLER => Self::Propeller,
            ID_THRUSTER | ID_ION_THRUSTER | ID_PLASMA_THRUSTER => Self::Thruster,
            ID_CAPACITOR => Self::Capacitor,
            ID_GYRO => Self::Gyro,
            ID_BOILER => Self::Boiler,
            ID_BALLAST => Self::Ballast,
            ID_PILOT_SEAT => Self::Seat,
            ID_PORTAL_GEN => Self::PortalGen,
            id if id.contains("seat") || id.ends_with("_stairs") && id.contains("chair") => {
                Self::Seat
            }
            id if matches!(
                id,
                "minecraft:chest"
                    | "minecraft:trapped_chest"
                    | "minecraft:barrel"
                    | "minecraft:shulker_box"
            ) || id.ends_with("_shulker_box") =>
            {
                Self::Storage
            }
            _ => Self::Hull,
        }
    }

    /// Relative structural mass in vessel mass units.
    pub fn mass(self, block_id: &str) -> f64 {
        match self {
            Self::Balloon => 0.25,
            Self::Helm => 2.0,
            Self::Propeller => 1.5,
            Self::Thruster => match block_id {
                ID_ION_THRUSTER => 4.5,
                ID_PLASMA_THRUSTER => 8.0,
                _ => 3.0,
            },
            Self::Capacitor => 4.0,
            Self::Gyro => 2.5,
            Self::Boiler => 6.0,
            Self::Ballast => 4.0,
            Self::Seat => 1.0,
            Self::PortalGen => 4.0,
            Self::Storage => 2.5,
            Self::Hull => {
                if block_id.contains("planks")
                    || block_id.contains("fence")
                    || block_id.contains("slab")
                    || block_id.contains("trapdoor")
                    || block_id.contains("door")
                    || block_id.contains("wool")
                    || block_id.contains("glass")
                {
                    1.0
                } else if block_id.contains("iron")
                    || block_id.contains("brass")
                    || block_id.contains("copper")
                    || block_id.contains("steel")
                    || block_id.contains("anvil")
                {
                    4.0
                } else {
                    1.8
                }
            }
        }
    }

    /// Lift provided by this block (balloon envelopes lift ~12 mass units each in full atmosphere).
    pub fn lift(self) -> f64 {
        match self {
            Self::Balloon => 12.0,
            _ => 0.0,
        }
    }

    /// Forward thrust units contributed by this block.
    pub fn thrust(self) -> f64 {
        match self {
            Self::Propeller => 10.0,
            Self::Thruster => THRUSTER_FORWARD_THRUST,
            _ => 0.0,
        }
    }
}

/// Returns `true` for terrain, fluids, bedrock, and world-anchor blocks that must never be
/// captured into a moving airship (prevents accidentally lifting an entire mountain or ocean).
pub fn is_uncapturable(block_id: &str) -> bool {
    matches!(
        block_id,
        "minecraft:air"
            | "minecraft:cave_air"
            | "minecraft:void_air"
            | "minecraft:bedrock"
            | "minecraft:barrier"
            | "minecraft:light"
            | "minecraft:structure_block"
            | "minecraft:structure_void"
            | "minecraft:jigsaw"
            | "minecraft:command_block"
            | "minecraft:repeating_command_block"
            | "minecraft:chain_command_block"
            | "minecraft:end_portal"
            | "minecraft:end_portal_frame"
            | "minecraft:end_gateway"
            | "minecraft:nether_portal"
            | "minecraft:water"
            | "minecraft:lava"
            | "minecraft:grass_block"
            | "minecraft:dirt"
            | "minecraft:coarse_dirt"
            | "minecraft:rooted_dirt"
            | "minecraft:podzol"
            | "minecraft:mycelium"
            | "minecraft:mud"
            | "minecraft:stone"
            | "minecraft:granite"
            | "minecraft:diorite"
            | "minecraft:andesite"
            | "minecraft:deepslate"
            | "minecraft:tuff"
            | "minecraft:sand"
            | "minecraft:red_sand"
            | "minecraft:gravel"
            | "minecraft:clay"
            | "minecraft:netherrack"
            | "minecraft:soul_sand"
            | "minecraft:soul_soil"
            | "minecraft:basalt"
            | "minecraft:end_stone"
            | "minecraft:snow_block"
            | "minecraft:snow"
            | "minecraft:powder_snow"
            | "minecraft:ice"
            | "minecraft:packed_ice"
            | "minecraft:blue_ice"
            | "minecraft:frosted_ice"
            | "minecraft:sandstone"
            | "minecraft:red_sandstone"
            | "minecraft:short_grass"
            | "minecraft:tall_grass"
            | "minecraft:obsidian"
            | "minecraft:crying_obsidian"
            | "minecraft:reinforced_deepslate"
            | ID_ANCHOR
            | ID_MOORING
            | ID_SIGNAL_PULSE
    )
}

/// Returns `true` for air or replaceable flora/fluids that snap-dock may safely ignore when
/// checking whether a target cell is empty (never destroys solid player builds).
pub fn is_replaceable_for_dock(block_id: &str) -> bool {
    matches!(
        block_id,
        "minecraft:air"
            | "minecraft:cave_air"
            | "minecraft:void_air"
            | "minecraft:short_grass"
            | "minecraft:tall_grass"
            | "minecraft:fern"
            | "minecraft:large_fern"
            | "minecraft:snow"
            | "minecraft:water"
            | ID_SIGNAL_PULSE
    )
}

/// One captured block inside a vessel hull, relative to the ship's origin (the helm cell).
#[derive(Clone, Debug, PartialEq)]
pub struct VesselBlock {
    pub local: [i32; 3],
    pub block_id: String,
    pub properties: BTreeMap<String, String>,
    pub be_nbt: Option<Vec<u8>>,
    /// Block-local collision boxes `[min_x, min_y, min_z, max_x, max_y, max_z]` in `0..=1`.
    pub shape_boxes: Vec<[f64; 6]>,
}

/// Aggregate physical capabilities calculated from a vessel's blocks.
#[derive(Clone, Debug, PartialEq)]
pub struct VesselStats {
    pub block_count: usize,
    pub helm_count: usize,
    pub balloon_count: usize,
    pub propeller_count: usize,
    pub thruster_count: usize,
    pub capacitor_count: usize,
    pub gyro_count: usize,
    pub vertical_thruster_count: usize,
    pub boiler_count: usize,
    pub ballast_count: usize,
    pub storage_count: usize,
    pub mass: f64,
    pub lift_capacity: f64,
    pub atmo_thrust: f64,
    pub vacuum_thrust: f64,
    pub forward_thrust: f64,
    pub vertical_thrust: f64,
    pub yaw_torque: f64,
    pub vacuum_yaw_torque: f64,
    pub vertical_twr: f64,
    pub cabin_sealed: bool,
    pub energy_capacity_fe: u64,
    pub horiz_fe_per_tick: u64,
    pub vert_fe_per_tick: u64,
    pub max_thruster_tier: u8,
    /// Ship's forward bow heading yaw offset in degrees derived from the Ship Helm's `facing`
    /// so `W` always thrusts straight forward out the bow regardless of hull build direction.
    pub bow_yaw_deg: f32,
    pub center_of_mass: [f64; 3],
    pub min_local: [i32; 3],
    pub max_local: [i32; 3],
}

impl VesselStats {
    /// Whether the hull has exactly one helm and enough buoyancy OR rocket vertical thrust to lift off.
    pub fn can_fly(&self) -> bool {
        self.helm_count == 1
            && self.block_count > 0
            && (self.lift_capacity + 1e-6 >= self.mass || self.vertical_twr + 1e-6 >= 1.0)
    }

    /// Whether the vessel can launch without balloons and operate in vacuum past the Karman line.
    pub fn is_space_capable(&self) -> bool {
        self.vertical_twr + 1e-6 >= 1.0 && self.thruster_count > 0
    }

    /// Additional balloon envelopes needed before buoyant takeoff (0 if buoyant or rocket-capable).
    pub fn balloons_needed(&self) -> usize {
        if self.vertical_twr + 1e-6 >= 1.0 {
            return 0;
        }
        let deficit = self.mass - self.lift_capacity;
        if deficit <= 1e-6 {
            0
        } else {
            let net_per_balloon = BlockRole::Balloon.lift() - BlockRole::Balloon.mass(ID_BALLOON);
            (deficit / net_per_balloon).ceil() as usize
        }
    }

    /// Human-readable status explanation suitable for the Helm Dashboard.
    pub fn readiness_summary(&self) -> String {
        if self.helm_count == 0 {
            return "Missing Ship Helm".to_owned();
        }
        if self.helm_count > 1 {
            return format!("Only 1 Ship Helm allowed (found {})", self.helm_count);
        }
        let needed = self.balloons_needed();
        if needed > 0 {
            return format!(
                "Too heavy: add {needed} Balloon(s) or downward Thruster(s) (TWR {:.2})",
                self.vertical_twr
            );
        }
        if self.is_space_capable() {
            let cabin = if self.cabin_sealed { "SEALED" } else { "OPEN" };
            return format!("Spaceship Ready (TWR {:.2}, Cabin {cabin})", self.vertical_twr);
        }
        if self.propeller_count == 0 && self.thruster_count == 0 {
            return "Ready to hover (add Propeller or Thruster to fly)".to_owned();
        }
        "Airship Ready (Atmo ceiling ~Y 240)".to_owned()
    }
}

/// Result of scanning and validating a hull from a world snapshot callback.
#[derive(Clone, Debug, PartialEq)]
pub struct AssemblyResult {
    pub origin_world: [i32; 3],
    pub blocks: Vec<VesselBlock>,
    pub stats: VesselStats,
}

/// Errors that prevent assembling a hull cleanly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssemblyError {
    MissingHelm,
    MultipleHelms(usize),
    TooLarge { max: usize },
    #[allow(dead_code)] // Reserved for hard-fail uncapturable cavity checks in Slice 2.
    RefusedBlock { pos: [i32; 3], block_id: String },
}

impl std::fmt::Display for AssemblyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingHelm => write!(f, "No Ship Helm at assembly origin"),
            Self::MultipleHelms(n) => write!(f, "Found {n} Ship Helms (max 1 per vessel)"),
            Self::TooLarge { max } => write!(f, "Hull exceeds {max} blocks"),
            Self::RefusedBlock { pos, block_id } => {
                write!(f, "Uncapturable block {block_id} at {:?}", pos)
            }
        }
    }
}

/// A sampled world block returned by the host during deterministic BFS flood-fill.
#[derive(Clone, Debug, PartialEq)]
pub struct SampledBlock {
    pub block_id: String,
    pub properties: BTreeMap<String, String>,
    pub be_nbt: Option<Vec<u8>>,
    pub shape_boxes: Vec<[f64; 6]>,
}

const DIRS_6: [[i32; 3]; 6] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];

/// Performs a deterministic 6-connected BFS flood-fill starting at `helm_world`.
///
/// Terrain/fluid/anchor blocks are silently treated as boundaries rather than failing assembly
/// unless a hard-locked block (like `minecraft:bedrock` or `skycraft:ship_anchor`) is explicitly
/// placed inside the hull cavity; `is_uncapturable` blocks stop expansion so ships parked on
/// grass/stone/docks never try to lift the planet!
pub fn assemble_hull<F>(
    helm_world: [i32; 3],
    max_blocks: usize,
    mut sample: F,
) -> Result<AssemblyResult, AssemblyError>
where
    F: FnMut([i32; 3]) -> Option<SampledBlock>,
{
    let Some(first) = sample(helm_world) else {
        return Err(AssemblyError::MissingHelm);
    };
    if first.block_id != ID_HELM {
        return Err(AssemblyError::MissingHelm);
    }

    let cap = max_blocks.min(MAX_HULL_BLOCKS);
    let mut visited: BTreeSet<[i32; 3]> = BTreeSet::new();
    let mut queue: VecDeque<([i32; 3], SampledBlock)> = VecDeque::new();
    visited.insert(helm_world);
    queue.push_back((helm_world, first));

    let mut blocks = Vec::new();
    while let Some((world_pos, info)) = queue.pop_front() {
        if blocks.len() >= cap {
            return Err(AssemblyError::TooLarge { max: cap });
        }
        let local = [
            world_pos[0] - helm_world[0],
            world_pos[1] - helm_world[1],
            world_pos[2] - helm_world[2],
        ];
        blocks.push(VesselBlock {
            local,
            block_id: info.block_id,
            properties: info.properties,
            be_nbt: info.be_nbt,
            shape_boxes: info.shape_boxes,
        });

        for d in DIRS_6 {
            let next = [world_pos[0] + d[0], world_pos[1] + d[1], world_pos[2] + d[2]];
            if visited.contains(&next) {
                continue;
            }
            visited.insert(next);
            let Some(neighbor) = sample(next) else {
                continue;
            };
            if is_uncapturable(&neighbor.block_id) {
                continue;
            }
            queue.push_back((next, neighbor));
        }
    }

    // Sort deterministically by local coords `(y, z, x)` for reproducible codecs and tests.
    blocks.sort_by_key(|b| (b.local[1], b.local[2], b.local[0]));
    let stats = compute_stats(&blocks);
    if stats.helm_count > 1 {
        return Err(AssemblyError::MultipleHelms(stats.helm_count));
    }

    Ok(AssemblyResult {
        origin_world: helm_world,
        blocks,
        stats,
    })
}

/// Checks whether the interior cell adjacent to the Ship Helm `[0, 0, 0]` is completely enclosed
/// by hull blocks (deterministic bounded 3D flood-fill).
pub fn check_cabin_sealed(blocks: &[VesselBlock], min_local: [i32; 3], max_local: [i32; 3]) -> bool {
    const MAX_INTERIOR_CELLS: usize = 4096;
    const PRIORITY_DIRS: [[i32; 3]; 6] = [
        [0, 1, 0],
        [0, 0, 1],
        [0, 0, -1],
        [1, 0, 0],
        [-1, 0, 0],
        [0, -1, 0],
    ];

    if blocks.is_empty() {
        return false;
    }
    let occupied: BTreeSet<[i32; 3]> = blocks
        .iter()
        .filter(|b| b.block_id != ID_ANCHOR && b.block_id != ID_SIGNAL_PULSE)
        .map(|b| b.local)
        .collect();

    let Some(helm_pos) = blocks.iter().find(|b| b.block_id == ID_HELM).map(|b| b.local) else {
        return false;
    };

    // Start from the first empty interior cell touching the helm.
    let Some(seed) = PRIORITY_DIRS
        .iter()
        .map(|d| [helm_pos[0] + d[0], helm_pos[1] + d[1], helm_pos[2] + d[2]])
        .find(|p| !occupied.contains(p))
    else {
        return false;
    };

    let mut visited: BTreeSet<[i32; 3]> = BTreeSet::new();
    let mut queue: VecDeque<[i32; 3]> = VecDeque::new();
    visited.insert(seed);
    queue.push_back(seed);

    while let Some(cur) = queue.pop_front() {
        // Escaped the vessel's bounding box -> open deck, not pressurized!
        if cur[0] < min_local[0]
            || cur[0] > max_local[0]
            || cur[1] < min_local[1]
            || cur[1] > max_local[1]
            || cur[2] < min_local[2]
            || cur[2] > max_local[2]
        {
            return false;
        }
        if visited.len() > MAX_INTERIOR_CELLS {
            return false;
        }
        for d in DIRS_6 {
            let next = [cur[0] + d[0], cur[1] + d[1], cur[2] + d[2]];
            if occupied.contains(&next) || visited.contains(&next) {
                continue;
            }
            visited.insert(next);
            queue.push_back(next);
        }
    }
    true
}

/// Computes vessel mass, lift, directional thrust, TWR, cabin seal, energy cap, and bounds.
pub fn compute_stats(blocks: &[VesselBlock]) -> VesselStats {
    let mut stats = VesselStats {
        block_count: blocks.len(),
        helm_count: 0,
        balloon_count: 0,
        propeller_count: 0,
        thruster_count: 0,
        capacitor_count: 0,
        gyro_count: 0,
        vertical_thruster_count: 0,
        boiler_count: 0,
        ballast_count: 0,
        storage_count: 0,
        mass: 0.0,
        lift_capacity: 0.0,
        atmo_thrust: 0.0,
        vacuum_thrust: 0.0,
        forward_thrust: 0.0,
        vertical_thrust: 0.0,
        yaw_torque: 0.0,
        vacuum_yaw_torque: 0.0,
        vertical_twr: 0.0,
        cabin_sealed: false,
        energy_capacity_fe: 0,
        horiz_fe_per_tick: 0,
        vert_fe_per_tick: 0,
        max_thruster_tier: 0,
        bow_yaw_deg: 0.0,
        center_of_mass: [0.0; 3],
        min_local: [i32::MAX; 3],
        max_local: [i32::MIN; 3],
    };
    if blocks.is_empty() {
        stats.min_local = [0; 3];
        stats.max_local = [0; 3];
        return stats;
    }

    let mut energy_cap = 0u64;
    let mut weighted_sum = [0.0f64; 3];
    for b in blocks {
        let role = BlockRole::classify(&b.block_id);
        let lever = (f64::from(b.local[0]).powi(2) + f64::from(b.local[2]).powi(2))
            .sqrt()
            .max(1.0);
        match role {
            BlockRole::Helm => {
                stats.helm_count += 1;
                let helm_facing = b
                    .properties
                    .get("facing")
                    .map(String::as_str)
                    .unwrap_or("north");
                stats.bow_yaw_deg = facing_to_yaw_deg(opposite_facing(helm_facing));
            }
            BlockRole::Balloon => stats.balloon_count += 1,
            BlockRole::Propeller => {
                stats.propeller_count += 1;
                stats.atmo_thrust += role.thrust();
                stats.yaw_torque += role.thrust() * 0.45 * lever;
            }
            BlockRole::Thruster => {
                stats.thruster_count += 1;
                let spec = thruster_spec(&b.block_id).unwrap_or(SPEC_AETHER_THRUSTER);
                energy_cap = energy_cap.saturating_add(spec.capacity_fe);
                stats.max_thruster_tier = stats.max_thruster_tier.max(spec.tier);
                let facing = b.properties.get("facing").map(String::as_str);
                if facing == Some("down") {
                    stats.vertical_thruster_count += 1;
                    stats.vertical_thrust += spec.vertical_lift;
                    stats.vert_fe_per_tick = stats.vert_fe_per_tick.saturating_add(spec.vert_fe_per_tick);
                    // Slight gimbal vectoring so pure VTOL saucers retain crisp horizontal control.
                    stats.vacuum_thrust += spec.forward_thrust * 0.25;
                } else {
                    stats.vacuum_thrust += spec.forward_thrust;
                    stats.horiz_fe_per_tick = stats.horiz_fe_per_tick.saturating_add(spec.horiz_fe_per_tick);
                }
                let torque = spec.forward_thrust * 0.45 * lever;
                stats.yaw_torque += torque;
                stats.vacuum_yaw_torque += torque;
            }
            BlockRole::Capacitor => {
                stats.capacitor_count += 1;
                energy_cap = energy_cap.saturating_add(CAPACITOR_FE);
            }
            BlockRole::Gyro => {
                stats.gyro_count += 1;
                stats.yaw_torque += GYRO_YAW_TORQUE;
                stats.vacuum_yaw_torque += GYRO_YAW_TORQUE;
            }
            BlockRole::Boiler => stats.boiler_count += 1,
            BlockRole::Ballast => stats.ballast_count += 1,
            BlockRole::PortalGen => {
                energy_cap = energy_cap.saturating_add(PORTAL_GEN_FE);
            }
            BlockRole::Storage => stats.storage_count += 1,
            BlockRole::Seat | BlockRole::Hull => {}
        }
        let m = role.mass(&b.block_id);
        stats.mass += m;
        stats.lift_capacity += role.lift();

        for (i, w) in weighted_sum.iter_mut().enumerate() {
            *w += (f64::from(b.local[i]) + 0.5) * m;
            stats.min_local[i] = stats.min_local[i].min(b.local[i]);
            stats.max_local[i] = stats.max_local[i].max(b.local[i]);
        }
    }

    stats.forward_thrust = stats.atmo_thrust + stats.vacuum_thrust;
    stats.yaw_torque = stats.yaw_torque.max(8.0);
    stats.energy_capacity_fe = energy_cap;
    // Gimbal horizontal burn fallback when a ship has only downward VTOL thrusters.
    if stats.horiz_fe_per_tick == 0 && stats.vertical_thruster_count > 0 {
        stats.horiz_fe_per_tick = (stats.vert_fe_per_tick / 2).max(1);
    }
    if stats.mass > 0.0 {
        stats.vertical_twr = stats.vertical_thrust / stats.mass;
        stats.center_of_mass = [
            weighted_sum[0] / stats.mass,
            weighted_sum[1] / stats.mass,
            weighted_sum[2] / stats.mass,
        ];
    }
    stats.cabin_sealed = check_cabin_sealed(blocks, stats.min_local, stats.max_local);
    stats
}
