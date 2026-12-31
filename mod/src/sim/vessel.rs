//! Hull assembly, block classification, mass/lift/thrust budgets, and safe capture rules.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Hard block limit for a single airship assembly (matches Create contraption budget).
pub const MAX_HULL_BLOCKS: usize = 2048;

pub const ID_HELM: &str = "skycraft:ship_helm";
pub const ID_ANCHOR: &str = "skycraft:ship_anchor";
pub const ID_BALLOON: &str = "skycraft:balloon_envelope";
pub const ID_PROPELLER: &str = "skycraft:ship_propeller";
pub const ID_THRUSTER: &str = "skycraft:aether_thruster";
pub const ID_BOILER: &str = "skycraft:steam_boiler";
pub const ID_BALLAST: &str = "skycraft:ballast_tank";
pub const ID_MOORING: &str = "skycraft:mooring_post";

/// Functional role of a block inside an airship hull.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BlockRole {
    Helm,
    Balloon,
    Propeller,
    Thruster,
    Boiler,
    Ballast,
    Seat,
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
            ID_THRUSTER => Self::Thruster,
            ID_BOILER => Self::Boiler,
            ID_BALLAST => Self::Ballast,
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

    /// Relative structural mass in airship mass units.
    pub fn mass(self, block_id: &str) -> f64 {
        match self {
            Self::Balloon => 0.25,
            Self::Helm => 2.0,
            Self::Propeller => 1.5,
            Self::Thruster => 3.0,
            Self::Boiler => 6.0,
            Self::Ballast => 4.0,
            Self::Seat => 1.0,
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

    /// Lift provided by this block (balloon envelopes lift ~12 mass units each).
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
            Self::Thruster => 18.0,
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
            | "minecraft:short_grass"
            | "minecraft:tall_grass"
            | "minecraft:obsidian"
            | "minecraft:crying_obsidian"
            | "minecraft:reinforced_deepslate"
            | ID_ANCHOR
            | ID_MOORING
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
    pub boiler_count: usize,
    pub ballast_count: usize,
    pub storage_count: usize,
    pub mass: f64,
    pub lift_capacity: f64,
    pub forward_thrust: f64,
    pub yaw_torque: f64,
    pub center_of_mass: [f64; 3],
    pub min_local: [i32; 3],
    pub max_local: [i32; 3],
}

impl VesselStats {
    /// Whether the hull has exactly one helm and enough buoyancy to lift off.
    pub fn can_fly(&self) -> bool {
        self.helm_count == 1 && self.block_count > 0 && self.lift_capacity + 1e-6 >= self.mass
    }

    /// Additional balloon envelopes needed before takeoff (0 if buoyant).
    pub fn balloons_needed(&self) -> usize {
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
            return format!("Too heavy: add {needed} more Balloon Envelope(s)");
        }
        if self.propeller_count == 0 && self.thruster_count == 0 {
            return "Ready to hover (add Propeller or Thruster to fly)".to_owned();
        }
        "Ready for launch".to_owned()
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

/// Computes vessel mass, lift, thrust, center of mass, and bounds from captured blocks.
pub fn compute_stats(blocks: &[VesselBlock]) -> VesselStats {
    let mut stats = VesselStats {
        block_count: blocks.len(),
        helm_count: 0,
        balloon_count: 0,
        propeller_count: 0,
        thruster_count: 0,
        boiler_count: 0,
        ballast_count: 0,
        storage_count: 0,
        mass: 0.0,
        lift_capacity: 0.0,
        forward_thrust: 0.0,
        yaw_torque: 0.0,
        center_of_mass: [0.0; 3],
        min_local: [i32::MAX; 3],
        max_local: [i32::MIN; 3],
    };
    if blocks.is_empty() {
        stats.min_local = [0; 3];
        stats.max_local = [0; 3];
        return stats;
    }

    let mut weighted_sum = [0.0f64; 3];
    for b in blocks {
        let role = BlockRole::classify(&b.block_id);
        match role {
            BlockRole::Helm => stats.helm_count += 1,
            BlockRole::Balloon => stats.balloon_count += 1,
            BlockRole::Propeller => stats.propeller_count += 1,
            BlockRole::Thruster => stats.thruster_count += 1,
            BlockRole::Boiler => stats.boiler_count += 1,
            BlockRole::Ballast => stats.ballast_count += 1,
            BlockRole::Storage => stats.storage_count += 1,
            BlockRole::Seat | BlockRole::Hull => {}
        }
        let m = role.mass(&b.block_id);
        stats.mass += m;
        stats.lift_capacity += role.lift();
        stats.forward_thrust += role.thrust();
        // Thrust blocks farther from center provide greater turning leverage.
        let lever = (f64::from(b.local[0]).powi(2) + f64::from(b.local[2]).powi(2))
            .sqrt()
            .max(1.0);
        stats.yaw_torque += role.thrust() * 0.45 * lever;

        for (i, w) in weighted_sum.iter_mut().enumerate() {
            *w += (f64::from(b.local[i]) + 0.5) * m;
            stats.min_local[i] = stats.min_local[i].min(b.local[i]);
            stats.max_local[i] = stats.max_local[i].max(b.local[i]);
        }
    }

    // Even a compact helm+balloon ship retains responsive yaw control via rudder bias.
    stats.yaw_torque = stats.yaw_torque.max(8.0);
    if stats.mass > 0.0 {
        stats.center_of_mass = [
            weighted_sum[0] / stats.mass,
            weighted_sum[1] / stats.mass,
            weighted_sum[2] / stats.mass,
        ];
    }
    stats
}
