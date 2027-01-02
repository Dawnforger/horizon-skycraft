//! Dimensional Rift Portal entity (`skycraft:rift_portal`) — server lifecycle, client sync,
//! and multi-layer counter-rotating 3D volumetric wormhole renderer.
//!
//! Visual DNA (6 fullbright, double-sided 3D layers with real tunnel parallax):
//! - Deep starry black-hole event horizon core (`skycraft:block/rift_event_horizon`)
//! - Dual counter-rotating 3D depth-funnel prismatic nebula vortexes (`skycraft:block/rift_nebula_swirl`)
//! - Fast crackling electric-violet / sapphire / white-hot plasma ring (`skycraft:block/rift_plasma_ring`)
//! - Sweeping outer cosmic mist, arcane navigation ticks, and starlight (`skycraft:block/rift_outer_halo`)

use crate::game::{self, lock};
use crate::world_store::SkycraftState;
use mod_api::{
    BlockEntityDrawContext, EntityRenderState, EntityRenderer, EntitySpawn, LevelRef, PayloadBytes,
    ServerHost, SpawnBody,
};
use std::collections::BTreeMap;
use std::sync::Mutex;

pub const ENTITY_RIFT_PORTAL: &str = "skycraft:rift_portal";

const SPRITE_CORE: &str = "skycraft:block/rift_event_horizon";
const SPRITE_SWIRL: &str = "skycraft:block/rift_nebula_swirl";
const SPRITE_PLASMA: &str = "skycraft:block/rift_plasma_ring";
const SPRITE_HALO: &str = "skycraft:block/rift_outer_halo";

/// Ticks for a newly opened dimensional rift to tear open to full ship-passage radius.
const OPEN_DURATION_TICKS: u32 = 30;
/// Ticks for a closing rift to collapse cleanly back into a singularity.
const CLOSE_DURATION_TICKS: u32 = 20;

/// Color/atmosphere preset matching the destination dimension.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PortalTheme {
    /// Full prismatic gold -> magenta -> violet -> cyan nebula + violet-sapphire plasma rim.
    #[default]
    Cosmic,
    /// Blazing crimson-solar-violet rift for The Nether.
    Nether,
    /// Deep electric-violet / sapphire void singularity for The End.
    End,
}

impl PortalTheme {
    pub fn from_name(raw: &str) -> Self {
        match raw.to_ascii_lowercase().as_str() {
            "nether" | "minecraft:the_nether" | "the_nether" => Self::Nether,
            "end" | "minecraft:the_end" | "the_end" => Self::End,
            _ => Self::Cosmic,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Cosmic => "cosmic",
            Self::Nether => "nether",
            Self::End => "end",
        }
    }

    /// `(swirl_tint, plasma_tint, halo_tint)` RGB hex multipliers.
    fn tints(self) -> (u32, u32, u32) {
        match self {
            Self::Cosmic => (0xFFFFFF, 0xFFFFFF, 0xFFFFFF),
            Self::Nether => (0xFF9664, 0xFF7A5C, 0xFF6B4A),
            Self::End => (0xC69CFF, 0xD8B4FF, 0x9AD8FF),
        }
    }
}

/// Server-side tracked dimensional rift entity.
#[allow(dead_code)] // `dimension`, `center`, `yaw_deg`, `target_dimension` are used by upcoming Portal Generator fly-through transit.
#[derive(Clone, Debug)]
pub struct ActiveRiftPortal {
    pub entity_id: u32,
    pub dimension: String,
    pub center: [f64; 3],
    pub yaw_deg: f32,
    pub radius: f32,
    pub theme: PortalTheme,
    pub target_dimension: String,
    pub age_ticks: u32,
    pub max_lifetime_ticks: u32,
    pub closing: bool,
    pub close_ticks: u32,
}

impl ActiveRiftPortal {
    /// Current animated scale factor in `0.0..=1.0` (smooth cubic tear-open and collapse).
    pub fn scale_factor(&self) -> f32 {
        if self.closing {
            let t = (self.close_ticks as f32 / CLOSE_DURATION_TICKS as f32).clamp(0.0, 1.0);
            let inv = 1.0 - t;
            inv * inv
        } else {
            let t = (self.age_ticks as f32 / OPEN_DURATION_TICKS as f32).clamp(0.0, 1.0);
            let inv = 1.0 - t;
            1.0 - inv * inv * inv
        }
    }
}

/// Client-side render mirror synced from the server via `skycraft:rift_sync`.
#[derive(Clone, Copy, Debug)]
struct ClientRiftMeta {
    radius: f32,
    theme: PortalTheme,
    scale: f32,
    prev_scale: f32,
    #[allow(dead_code)]
    closing: bool,
}

impl Default for ClientRiftMeta {
    fn default() -> Self {
        Self {
            radius: 6.0,
            theme: PortalTheme::Cosmic,
            scale: 1.0,
            prev_scale: 1.0,
            closing: false,
        }
    }
}

static CLIENT_RIFTS: Mutex<BTreeMap<u32, ClientRiftMeta>> = Mutex::new(BTreeMap::new());

/// Encodes a compact `skycraft:rift_sync` payload for client renderers.
pub fn encode_rift_upsert(portal: &ActiveRiftPortal) -> Vec<u8> {
    format!(
        "ADD|{}|{:.2}|{}|{:.4}|{}\n",
        portal.entity_id,
        portal.radius,
        portal.theme.code(),
        portal.scale_factor(),
        u8::from(portal.closing),
    )
    .into_bytes()
}

pub fn encode_rift_remove(entity_id: u32) -> Vec<u8> {
    format!("DEL|{entity_id}\n").into_bytes()
}

/// Applies an incoming `skycraft:rift_sync` payload on the client.
pub fn apply_client_sync(bytes: &[u8]) {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return;
    };
    let mut map = lock(&CLIENT_RIFTS);
    for line in text.lines() {
        let mut p = line.split('|');
        match p.next() {
            Some("ADD") => {
                let Some(id) = p.next().and_then(|v| v.parse::<u32>().ok()) else {
                    continue;
                };
                let radius = p
                    .next()
                    .and_then(|v| v.parse::<f32>().ok())
                    .unwrap_or(6.0)
                    .clamp(2.0, 28.0);
                let theme = p.next().map(PortalTheme::from_name).unwrap_or_default();
                let scale = p
                    .next()
                    .and_then(|v| v.parse::<f32>().ok())
                    .unwrap_or(1.0)
                    .clamp(0.0, 1.0);
                let closing = p.next().is_some_and(|v| v == "1");
                let prev_scale = map.get(&id).map_or(scale, |old| old.scale);
                map.insert(
                    id,
                    ClientRiftMeta {
                        radius,
                        theme,
                        scale,
                        prev_scale,
                        closing,
                    },
                );
            }
            Some("DEL") => {
                if let Some(id) = p.next().and_then(|v| v.parse::<u32>().ok()) {
                    map.remove(&id);
                }
            }
            _ => {}
        }
    }
}

fn broadcast_rift_payload(host: &mut dyn ServerHost, bytes: Vec<u8>) {
    let ch = game::rift_sync_channel();
    let players = host.players().server_players();
    if !players.is_empty() {
        let _ = host.send_payload_to_players(&players, &ch, PayloadBytes(bytes));
    }
}

/// Spawns a live `skycraft:rift_portal` entity centered at `center`, facing `yaw_deg` with
/// passage radius `radius` blocks (`diameter = 2 * radius`).
pub fn spawn_rift_portal(
    state: &SkycraftState,
    host: &mut dyn ServerHost,
    level: LevelRef,
    dimension: &str,
    center: [f64; 3],
    yaw_deg: f32,
    radius: f32,
    theme: PortalTheme,
    target_dimension: String,
    lifetime_ticks: u32,
) -> Option<u32> {
    let radius = radius.clamp(2.5, 24.0);
    let diameter = f64::from(radius) * 2.0;
    // Entity position is its bottom/feet so its center sits at `center[1]` and frustum bounds
    // encompass the entire giant wormhole ring.
    let feet = [center[0], center[1] - f64::from(radius), center[2]];

    let mut spec = EntitySpawn::new(SpawnBody::General);
    spec.rotation = Some([yaw_deg, 0.0]);
    let entity = level.spawn_entity(host, ENTITY_RIFT_PORTAL, feet, &spec)?;
    let _ = entity.set_no_gravity(host, true);
    let _ = entity.set_invulnerable(host, true);
    let _ = entity.set_silent(host, true);
    let _ = entity.set_dimensions(host, diameter, diameter);

    let eid = entity.id();
    let portal = ActiveRiftPortal {
        entity_id: eid,
        dimension: dimension.to_owned(),
        center,
        yaw_deg,
        radius,
        theme,
        target_dimension,
        age_ticks: 0,
        max_lifetime_ticks: lifetime_ticks,
        closing: false,
        close_ticks: 0,
    };
    let payload = encode_rift_upsert(&portal);
    lock(&state.rift_portals).insert(eid, portal);
    broadcast_rift_payload(host, payload);
    Some(eid)
}

/// Begins smoothly collapsing all active dimensional rifts (returns how many were closing).
pub fn close_all_rifts(state: &SkycraftState) -> usize {
    let mut map = lock(&state.rift_portals);
    let mut count = 0;
    for p in map.values_mut() {
        if !p.closing {
            p.closing = true;
            p.close_ticks = 0;
            count += 1;
        }
    }
    count
}

/// Server-side `level_tick_post` update advancing opening/closing animations, syncing active
/// portals to clients, and cleaning up expired/collapsed rifts.
pub fn tick_rift_portals(state: &SkycraftState, host: &mut dyn ServerHost) {
    let mut updates: Vec<Vec<u8>> = Vec::new();
    let mut to_discard: Vec<u32> = Vec::new();

    {
        let mut map = lock(&state.rift_portals);
        if map.is_empty() {
            return;
        }
        let ids: Vec<u32> = map.keys().copied().collect();
        for eid in ids {
            let Some(p) = map.get_mut(&eid) else {
                continue;
            };
            if host.entity(eid).is_none() {
                to_discard.push(eid);
                continue;
            }
            p.age_ticks = p.age_ticks.saturating_add(1);
            if !p.closing && p.max_lifetime_ticks > 0 && p.age_ticks >= p.max_lifetime_ticks {
                p.closing = true;
                p.close_ticks = 0;
            }
            if p.closing {
                p.close_ticks = p.close_ticks.saturating_add(1);
                if p.close_ticks >= CLOSE_DURATION_TICKS {
                    to_discard.push(eid);
                    continue;
                }
                updates.push(encode_rift_upsert(p));
            } else if p.age_ticks <= OPEN_DURATION_TICKS || p.age_ticks.is_multiple_of(20) {
                updates.push(encode_rift_upsert(p));
            }
        }
        for eid in &to_discard {
            map.remove(eid);
        }
    }

    for bytes in updates {
        broadcast_rift_payload(host, bytes);
    }
    for eid in to_discard {
        if let Some(e) = host.entity(eid) {
            let _ = e.discard(host);
        }
        broadcast_rift_payload(host, encode_rift_remove(eid));
    }
}

/// Draws a centered, double-sided fullbright square quad in the portal's XY plane at depth `z`.
fn draw_double_sided_disc(
    draw: &mut dyn BlockEntityDrawContext,
    sprite: &str,
    half: f32,
    z: f32,
    spin_deg: f32,
    tint: u32,
) {
    let uv = [0.0, 0.0, 16.0, 16.0];
    draw.push();
    draw.rotate_about([0.0, 0.0, 1.0], spin_deg, [0.0, 0.0, 0.0]);
    // Front face (+Z normal)
    draw.quad(
        sprite,
        [
            [-half, half, z],
            [-half, -half, z],
            [half, -half, z],
            [half, half, z],
        ],
        uv,
        tint,
    );
    // Back face (-Z normal, mirrored winding so both sides of the rift render cleanly)
    draw.quad(
        sprite,
        [
            [half, half, z],
            [half, -half, z],
            [-half, -half, z],
            [-half, half, z],
        ],
        uv,
        tint,
    );
    draw.pop();
}

/// Horizon `EntityRenderer` for `skycraft:rift_portal` rendering a 6-layer counter-rotating
/// 3D volumetric cosmic wormhole.
pub struct RiftPortalRenderer;

impl EntityRenderer for RiftPortalRenderer {
    fn submit(
        &self,
        state: &EntityRenderState,
        draw: &mut dyn BlockEntityDrawContext,
    ) -> Result<(), String> {
        let meta = lock(&CLIENT_RIFTS)
            .get(&state.id)
            .copied()
            .unwrap_or_default();

        let partial = state.partial.clamp(0.0, 1.0);
        let open_scale = (meta.prev_scale + (meta.scale - meta.prev_scale) * partial).clamp(0.0, 1.0);
        if open_scale <= 0.01 {
            return Ok(());
        }

        let t = state.age; // continuous ticks (20 ticks/sec)
        let breath = 1.0 + 0.025 * (t * 0.14).sin();
        let r = meta.radius * open_scale * breath;
        let (swirl_tint, plasma_tint, halo_tint) = meta.theme.tints();

        // Energetic opening twist burst that eases into stately wormhole rotation
        let burst = (1.0 - open_scale) * 210.0;

        let saved_light = draw.light();
        draw.push();
        // Lift from feet to portal center, then face along the entity's yaw (`-yaw` for right-handed Y).
        draw.translate([0.0, meta.radius, 0.0]);
        draw.rotate_about([0.0, 1.0, 0.0], -state.yaw, [0.0, 0.0, 0.0]);

        draw.set_light(0x00F0_00F0);
        draw.set_shade(false);
        draw.unlit(true);

        // Layer 1: Outer billowing cosmic mist, arcane navigation ticks, and drifting starlight
        draw_double_sided_disc(
            draw,
            SPRITE_HALO,
            r * 1.48,
            0.0,
            t * 0.65 + burst * 0.4,
            halo_tint,
        );

        // Layer 2: 3D Wormhole Depth Funnel (front & back recessed swirling nebula rings create
        // true volumetric tunnel parallax when flying beside or straight into the portal!)
        let funnel_z = (r * 0.22).clamp(0.35, 3.2);
        draw_double_sided_disc(
            draw,
            SPRITE_SWIRL,
            r * 0.86,
            -funnel_z,
            t * 1.65 - burst,
            swirl_tint,
        );
        draw_double_sided_disc(
            draw,
            SPRITE_SWIRL,
            r * 0.86,
            funnel_z,
            t * 1.65 - burst,
            swirl_tint,
        );

        // Layer 3: Primary prismatic cosmic nebula spiral vortex (gold -> magenta -> violet -> cyan)
        let swirl_z = (r * 0.06).clamp(0.10, 0.90);
        draw_double_sided_disc(
            draw,
            SPRITE_SWIRL,
            r * 1.18,
            -swirl_z,
            -t * 1.35 + burst,
            swirl_tint,
        );
        draw_double_sided_disc(
            draw,
            SPRITE_SWIRL,
            r * 1.18,
            swirl_z,
            -t * 1.35 + burst,
            swirl_tint,
        );

        // Layer 4: Deep starry black-hole event horizon core right in the center
        draw_double_sided_disc(draw, SPRITE_CORE, r * 0.66, 0.0, t * 0.22, 0xFFFFFF);

        // Layer 5: Blazing incandescent electric-violet / sapphire / white-hot plasma ring (Ref #2!)
        let plasma_z = (r * 0.11).clamp(0.16, 1.40);
        draw_double_sided_disc(
            draw,
            SPRITE_PLASMA,
            r * 0.98,
            -plasma_z,
            t * 2.55 - burst * 1.2,
            plasma_tint,
        );
        draw_double_sided_disc(
            draw,
            SPRITE_PLASMA,
            r * 0.98,
            plasma_z,
            -t * 2.15 + burst * 1.2,
            plasma_tint,
        );

        draw.unlit(false);
        draw.set_shade(true);
        draw.set_light(saved_light);
        draw.pop();
        Ok(())
    }
}
