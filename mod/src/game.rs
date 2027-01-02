//! Thin Horizon SDK helpers shared by Skycraft glue modules.

use crate::sim::physics::PilotInput;
use crate::sim::vessel::{SignalLinkEntry, SignalMode};
use mod_api::{PayloadBytes, PayloadId};
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

pub const MOD_ID: &str = "horizon_skycraft";
pub const NS: &str = "skycraft";

/// Recovers cleanly from a poisoned mutex rather than panicking the game thread.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn helm_sync_channel() -> PayloadId {
    PayloadId(format!("{NS}:helm_sync"))
}

pub fn helm_action_channel() -> PayloadId {
    PayloadId(format!("{NS}:helm_action"))
}

pub fn pilot_input_channel() -> PayloadId {
    PayloadId(format!("{NS}:pilot_input"))
}

pub fn client_motion_channel() -> PayloadId {
    PayloadId(format!("{NS}:client_motion"))
}

pub fn ship_sync_channel() -> PayloadId {
    PayloadId(format!("{NS}:ship_sync"))
}

pub fn rift_sync_channel() -> PayloadId {
    PayloadId(format!("{NS}:rift_sync"))
}

pub fn portal_ui_sync_channel() -> PayloadId {
    PayloadId(format!("{NS}:portal_ui_sync"))
}

pub fn portal_ui_action_channel() -> PayloadId {
    PayloadId(format!("{NS}:portal_ui_action"))
}

/// Snapshot sent from server to client when opening/updating the Portal Generator screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PortalSnapshot {
    pub ship_id: String,
    pub block_pos: [i32; 3],
    pub current_dim: String,
    pub target_dim: String,
    pub available_dims: Vec<String>,
    pub custom_xz: Option<[i32; 2]>,
    pub radius_override: u8,
    pub auto_radius: u8,
    pub energy_fe: u64,
    pub energy_cap_fe: u64,
    pub active_rift: bool,
    pub status_line: String,
}

impl PortalSnapshot {
    pub fn to_payload(&self) -> PayloadBytes {
        let dims = self.available_dims.join(",");
        let xz = match self.custom_xz {
            Some([x, z]) => format!("{x},{z}"),
            None => "auto".to_owned(),
        };
        let s = format!(
            "{}|{},{},{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.ship_id,
            self.block_pos[0],
            self.block_pos[1],
            self.block_pos[2],
            self.current_dim,
            self.target_dim,
            dims,
            xz,
            self.radius_override,
            self.auto_radius,
            self.energy_fe,
            self.energy_cap_fe,
            u8::from(self.active_rift),
            self.status_line.replace('|', "/"),
        );
        PayloadBytes(s.into_bytes())
    }

    pub fn from_payload(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut p = text.split('|');
        let ship_id = p.next()?.to_owned();
        let mut bp = p.next()?.split(',');
        let block_pos = [
            bp.next()?.parse().ok()?,
            bp.next()?.parse().ok()?,
            bp.next()?.parse().ok()?,
        ];
        let current_dim = p.next()?.to_owned();
        let target_dim = p.next()?.to_owned();
        let available_dims: Vec<String> = p
            .next()?
            .split(',')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        let xz_raw = p.next()?;
        let custom_xz = if xz_raw == "auto" {
            None
        } else {
            let mut sp = xz_raw.split(',');
            Some([sp.next()?.parse().ok()?, sp.next()?.parse().ok()?])
        };
        let radius_override = p.next()?.parse().ok()?;
        let auto_radius = p.next()?.parse().ok()?;
        let energy_fe = p.next()?.parse().ok()?;
        let energy_cap_fe = p.next()?.parse().ok()?;
        let active_rift = p.next()? == "1";
        let status_line = p.next().unwrap_or("").to_owned();
        Some(Self {
            ship_id,
            block_pos,
            current_dim,
            target_dim,
            available_dims,
            custom_xz,
            radius_override,
            auto_radius,
            energy_fe,
            energy_cap_fe,
            active_rift,
            status_line,
        })
    }
}

/// Client -> server actions emitted from the Portal Generator UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortalAction {
    SetTargetDim {
        ship_id: String,
        block_pos: [i32; 3],
        target_dim: String,
    },
    SetCustomXz {
        ship_id: String,
        block_pos: [i32; 3],
        custom_xz: Option<[i32; 2]>,
    },
    SetRadius {
        ship_id: String,
        block_pos: [i32; 3],
        radius: u8,
    },
    ToggleRift {
        ship_id: String,
        block_pos: [i32; 3],
    },
}

impl PortalAction {
    pub fn to_payload(&self) -> PayloadBytes {
        let s = match self {
            Self::SetTargetDim {
                ship_id,
                block_pos,
                target_dim,
            } => format!(
                "DIM|{ship_id}|{},{},{}|{target_dim}",
                block_pos[0], block_pos[1], block_pos[2]
            ),
            Self::SetCustomXz {
                ship_id,
                block_pos,
                custom_xz,
            } => {
                let xz = match custom_xz {
                    Some([x, z]) => format!("{x},{z}"),
                    None => "auto".to_owned(),
                };
                format!(
                    "XZ|{ship_id}|{},{},{}|{xz}",
                    block_pos[0], block_pos[1], block_pos[2]
                )
            }
            Self::SetRadius {
                ship_id,
                block_pos,
                radius,
            } => format!(
                "RAD|{ship_id}|{},{},{}|{radius}",
                block_pos[0], block_pos[1], block_pos[2]
            ),
            Self::ToggleRift { ship_id, block_pos } => {
                format!("TOG|{ship_id}|{},{},{}", block_pos[0], block_pos[1], block_pos[2])
            }
        };
        PayloadBytes(s.into_bytes())
    }

    pub fn from_payload(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut p = text.split('|');
        let tag = p.next()?;
        let ship_id = p.next()?.to_owned();
        let mut bp = p.next()?.split(',');
        let block_pos = [
            bp.next()?.parse().ok()?,
            bp.next()?.parse().ok()?,
            bp.next()?.parse().ok()?,
        ];
        match tag {
            "DIM" => Some(Self::SetTargetDim {
                ship_id,
                block_pos,
                target_dim: p.next()?.to_owned(),
            }),
            "XZ" => {
                let raw = p.next()?;
                let custom_xz = if raw == "auto" {
                    None
                } else {
                    let mut sp = raw.split(',');
                    Some([sp.next()?.parse().ok()?, sp.next()?.parse().ok()?])
                };
                Some(Self::SetCustomXz {
                    ship_id,
                    block_pos,
                    custom_xz,
                })
            }
            "RAD" => Some(Self::SetRadius {
                ship_id,
                block_pos,
                radius: p.next()?.parse().ok()?,
            }),
            "TOG" => Some(Self::ToggleRift { ship_id, block_pos }),
            _ => None,
        }
    }
}

/// Snapshot sent from server to client when opening/refreshing the Helm Dashboard.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HelmSnapshot {
    pub ship_id: String,
    pub helm_pos: [i32; 3],
    pub flying: bool,
    pub piloting: bool,
    pub hover_lock: bool,
    pub block_count: usize,
    pub mass: f64,
    pub lift_capacity: f64,
    pub forward_thrust: f64,
    pub speed: f64,
    pub altitude: f64,
    pub fuel_ticks: u64,
    pub energy_fe: u64,
    pub energy_cap_fe: u64,
    pub can_fly: bool,
    pub message: String,
    pub vertical_twr: f64,
    pub atmo_density: f64,
    pub cabin_sealed: bool,
    pub gyro_count: usize,
    pub capacitor_count: usize,
    pub max_thruster_tier: u8,
    pub signal_links: Vec<SignalLinkEntry>,
    pub ramp_rate_pct_per_sec: u8,
    pub thrust_output: f64,
}

impl HelmSnapshot {
    pub fn to_payload(&self) -> PayloadBytes {
        let mut s = String::with_capacity(420);
        let push = |out: &mut String, v: &str| {
            out.push_str(&v.len().to_string());
            out.push(':');
            out.push_str(v);
            out.push(';');
        };
        push(&mut s, &self.ship_id);
        push(&mut s, &format!("{},{},{}", self.helm_pos[0], self.helm_pos[1], self.helm_pos[2]));
        push(&mut s, if self.flying { "1" } else { "0" });
        push(&mut s, if self.piloting { "1" } else { "0" });
        push(&mut s, if self.hover_lock { "1" } else { "0" });
        push(&mut s, &self.block_count.to_string());
        push(&mut s, &format!("{:.2}", self.mass));
        push(&mut s, &format!("{:.2}", self.lift_capacity));
        push(&mut s, &format!("{:.2}", self.forward_thrust));
        push(&mut s, &format!("{:.3}", self.speed));
        push(&mut s, &format!("{:.2}", self.altitude));
        push(&mut s, &self.fuel_ticks.to_string());
        push(&mut s, &self.energy_fe.to_string());
        push(&mut s, &self.energy_cap_fe.to_string());
        push(&mut s, if self.can_fly { "1" } else { "0" });
        push(&mut s, &self.message);
        push(&mut s, &format!("{:.3}", self.vertical_twr));
        push(&mut s, &format!("{:.3}", self.atmo_density));
        push(&mut s, if self.cabin_sealed { "1" } else { "0" });
        push(&mut s, &self.gyro_count.to_string());
        push(&mut s, &self.capacitor_count.to_string());
        push(&mut s, &self.max_thruster_tier.to_string());
        push(&mut s, &encode_signal_links(&self.signal_links));
        push(&mut s, &self.ramp_rate_pct_per_sec.clamp(1, 100).to_string());
        push(&mut s, &format!("{:.3}", self.thrust_output.clamp(0.0, 1.0)));
        PayloadBytes(s.into_bytes())
    }

    pub fn from_payload(bytes: &[u8]) -> Option<Self> {
        let s = std::str::from_utf8(bytes).ok()?;
        let fields = decode_len_fields(s)?;
        if fields.len() < 16 {
            return None;
        }
        let mut hp = fields[1].split(',');
        let helm_pos = [
            hp.next()?.parse().ok()?,
            hp.next()?.parse().ok()?,
            hp.next()?.parse().ok()?,
        ];
        let altitude: f64 = fields[10].parse().ok()?;
        let vertical_twr = fields
            .get(16)
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        let atmo_density = fields
            .get(17)
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(|| crate::sim::vessel::atmosphere_density(altitude));
        let cabin_sealed = fields.get(18).is_some_and(|v| *v == "1");
        let gyro_count = fields.get(19).and_then(|v| v.parse().ok()).unwrap_or(0);
        let capacitor_count = fields.get(20).and_then(|v| v.parse().ok()).unwrap_or(0);
        let max_thruster_tier = fields.get(21).and_then(|v| v.parse().ok()).unwrap_or(0);
        let signal_links = fields
            .get(22)
            .map(|raw| decode_signal_links(raw))
            .unwrap_or_default();
        let ramp_rate_pct_per_sec = fields
            .get(23)
            .and_then(|v| v.parse::<u8>().ok())
            .map(|v| v.clamp(1, 100))
            .unwrap_or(100);
        let thrust_output = fields
            .get(24)
            .and_then(|v| v.parse::<f64>().ok())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(0.0);
        Some(Self {
            ship_id: fields[0].to_owned(),
            helm_pos,
            flying: fields[2] == "1",
            piloting: fields[3] == "1",
            hover_lock: fields[4] == "1",
            block_count: fields[5].parse().ok()?,
            mass: fields[6].parse().ok()?,
            lift_capacity: fields[7].parse().ok()?,
            forward_thrust: fields[8].parse().ok()?,
            speed: fields[9].parse().ok()?,
            altitude,
            fuel_ticks: fields[11].parse().ok()?,
            energy_fe: fields[12].parse().ok()?,
            energy_cap_fe: fields[13].parse().ok()?,
            can_fly: fields[14] == "1",
            message: fields[15].to_owned(),
            vertical_twr,
            atmo_density,
            cabin_sealed,
            gyro_count,
            capacitor_count,
            max_thruster_tier,
            signal_links,
            ramp_rate_pct_per_sec,
            thrust_output,
        })
    }
}

fn encode_signal_links(links: &[SignalLinkEntry]) -> String {
    let mut out = String::new();
    for (idx, l) in links.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let clean_label = l.label.replace(['|', '\n'], " ");
        let clean_bid = l.block_id.replace(['|', '\n'], "");
        let clean_key = l.key.replace(['|', '\n'], "");
        let local = l
            .local_pos
            .map_or_else(String::new, |p| format!("{},{},{}", p[0], p[1], p[2]));
        out.push_str(&format!(
            "{}|{},{},{}|{},{},{}|{}|{}|{}|{}|{}|{}",
            l.slot,
            l.target_world[0],
            l.target_world[1],
            l.target_world[2],
            l.target_face[0],
            l.target_face[1],
            l.target_face[2],
            local,
            clean_bid,
            clean_label,
            clean_key,
            l.mode.as_u8(),
            u8::from(l.active),
        ));
    }
    out
}

fn decode_signal_links(raw: &str) -> Vec<SignalLinkEntry> {
    let mut out = Vec::new();
    for line in raw.lines() {
        if line.is_empty() {
            continue;
        }
        let p: Vec<&str> = line.split('|').collect();
        if p.len() < 9 {
            continue;
        }
        let Ok(slot) = p[0].parse::<u8>() else {
            continue;
        };
        let Some(target_world) = parse_i3_csv(p[1]) else {
            continue;
        };
        let target_face = parse_i3_csv(p[2]).unwrap_or([0, 1, 0]);
        let local_pos = if p[3].is_empty() {
            None
        } else {
            parse_i3_csv(p[3])
        };
        let block_id = p[4].to_owned();
        let label = p[5].to_owned();
        let key = p[6].to_owned();
        let mode = SignalMode::from_u8(p[7].parse().unwrap_or(0));
        let active = p[8] == "1";
        out.push(SignalLinkEntry {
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
    out
}

fn parse_i3_csv(s: &str) -> Option<[i32; 3]> {
    let mut p = s.split(',');
    Some([
        p.next()?.parse().ok()?,
        p.next()?.parse().ok()?,
        p.next()?.parse().ok()?,
    ])
}

/// Actions sent from the custom Helm Dashboard, pilot triggers, or mid-flight raycast to the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HelmAction {
    Launch {
        helm_pos: [i32; 3],
    },
    TogglePilot {
        ship_id: String,
    },
    ToggleHover {
        ship_id: String,
    },
    SnapDock {
        ship_id: String,
    },
    Refresh {
        helm_pos: [i32; 3],
        ship_id: String,
    },
    InteractOnboard {
        ship_id: String,
        local_pos: [i32; 3],
    },
    InsertLink {
        helm_pos: [i32; 3],
        ship_id: String,
        slot: u8,
    },
    RemoveLink {
        helm_pos: [i32; 3],
        ship_id: String,
        slot: u8,
    },
    BindLinkKey {
        helm_pos: [i32; 3],
        ship_id: String,
        slot: u8,
        key: String,
    },
    ToggleLinkMode {
        helm_pos: [i32; 3],
        ship_id: String,
        slot: u8,
    },
    TriggerLink {
        helm_pos: [i32; 3],
        ship_id: String,
        slot: u8,
    },
    SetRampRate {
        helm_pos: [i32; 3],
        ship_id: String,
        pct_per_sec: u8,
    },
}

impl HelmAction {
    pub fn to_payload(&self) -> PayloadBytes {
        let s = match self {
            Self::Launch { helm_pos } => format!("L,{},{},{}", helm_pos[0], helm_pos[1], helm_pos[2]),
            Self::TogglePilot { ship_id } => format!("P,{ship_id}"),
            Self::ToggleHover { ship_id } => format!("H,{ship_id}"),
            Self::SnapDock { ship_id } => format!("D,{ship_id}"),
            Self::Refresh { helm_pos, ship_id } => {
                format!("R,{},{},{},{}", helm_pos[0], helm_pos[1], helm_pos[2], ship_id)
            }
            Self::InteractOnboard { ship_id, local_pos } => {
                format!("I,{ship_id},{},{},{}", local_pos[0], local_pos[1], local_pos[2])
            }
            Self::InsertLink { helm_pos, ship_id, slot } => {
                format!("S,{},{},{},{slot},{ship_id}", helm_pos[0], helm_pos[1], helm_pos[2])
            }
            Self::RemoveLink { helm_pos, ship_id, slot } => {
                format!("U,{},{},{},{slot},{ship_id}", helm_pos[0], helm_pos[1], helm_pos[2])
            }
            Self::BindLinkKey { helm_pos, ship_id, slot, key } => {
                format!(
                    "K,{},{},{},{slot},{},{}",
                    helm_pos[0],
                    helm_pos[1],
                    helm_pos[2],
                    key.replace(',', ""),
                    ship_id
                )
            }
            Self::ToggleLinkMode { helm_pos, ship_id, slot } => {
                format!("M,{},{},{},{slot},{ship_id}", helm_pos[0], helm_pos[1], helm_pos[2])
            }
            Self::TriggerLink { helm_pos, ship_id, slot } => {
                format!("T,{},{},{},{slot},{ship_id}", helm_pos[0], helm_pos[1], helm_pos[2])
            }
            Self::SetRampRate { helm_pos, ship_id, pct_per_sec } => {
                format!(
                    "A,{},{},{},{},{ship_id}",
                    helm_pos[0],
                    helm_pos[1],
                    helm_pos[2],
                    (*pct_per_sec).clamp(1, 100)
                )
            }
        };
        PayloadBytes(s.into_bytes())
    }

    pub fn from_payload(bytes: &[u8]) -> Option<Self> {
        let s = std::str::from_utf8(bytes).ok()?;
        let mut p = s.splitn(7, ',');
        match p.next()? {
            "L" => Some(Self::Launch {
                helm_pos: [p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?],
            }),
            "P" => Some(Self::TogglePilot { ship_id: p.next()?.to_owned() }),
            "H" => Some(Self::ToggleHover { ship_id: p.next()?.to_owned() }),
            "D" => Some(Self::SnapDock { ship_id: p.next()?.to_owned() }),
            "R" => Some(Self::Refresh {
                helm_pos: [p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?],
                ship_id: p.next().unwrap_or("").to_owned(),
            }),
            "I" => Some(Self::InteractOnboard {
                ship_id: p.next()?.to_owned(),
                local_pos: [p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?],
            }),
            "S" => Some(Self::InsertLink {
                helm_pos: [p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?],
                slot: p.next()?.parse().ok()?,
                ship_id: p.next().unwrap_or("").to_owned(),
            }),
            "U" => Some(Self::RemoveLink {
                helm_pos: [p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?],
                slot: p.next()?.parse().ok()?,
                ship_id: p.next().unwrap_or("").to_owned(),
            }),
            "K" => Some(Self::BindLinkKey {
                helm_pos: [p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?],
                slot: p.next()?.parse().ok()?,
                key: p.next()?.to_owned(),
                ship_id: p.next().unwrap_or("").to_owned(),
            }),
            "M" => Some(Self::ToggleLinkMode {
                helm_pos: [p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?],
                slot: p.next()?.parse().ok()?,
                ship_id: p.next().unwrap_or("").to_owned(),
            }),
            "T" => Some(Self::TriggerLink {
                helm_pos: [p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?],
                slot: p.next()?.parse().ok()?,
                ship_id: p.next().unwrap_or("").to_owned(),
            }),
            "A" => Some(Self::SetRampRate {
                helm_pos: [p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?],
                pct_per_sec: p.next()?.parse::<u8>().ok()?.clamp(1, 100),
                ship_id: p.next().unwrap_or("").to_owned(),
            }),
            _ => None,
        }
    }
}

pub fn encode_pilot_input(ship_id: &str, input: PilotInput) -> PayloadBytes {
    PayloadBytes(
        format!(
            "{},{},{},{},{}",
            ship_id,
            input.throttle,
            input.yaw,
            input.climb,
            u8::from(input.hover_lock)
        )
        .into_bytes(),
    )
}

pub fn decode_pilot_input(bytes: &[u8]) -> Option<(String, PilotInput)> {
    let s = std::str::from_utf8(bytes).ok()?;
    let mut p = s.split(',');
    let ship_id = p.next()?.to_owned();
    let throttle: i8 = p.next()?.parse().ok()?;
    let yaw: i8 = p.next()?.parse().ok()?;
    let climb: i8 = p.next()?.parse().ok()?;
    let hover_lock = p.next()? == "1";
    Some((
        ship_id,
        PilotInput {
            throttle,
            yaw,
            climb,
            hover_lock,
        }
        .clamped(),
    ))
}

/// Compact client→server ship-deck grounding notification (prevents server fall-kicks).
pub fn encode_client_motion(on_ship: bool, pos: [f64; 3]) -> PayloadBytes {
    PayloadBytes(
        format!(
            "{},{:.4},{:.4},{:.4}",
            u8::from(on_ship),
            pos[0],
            pos[1],
            pos[2]
        )
        .into_bytes(),
    )
}

pub fn decode_client_motion(bytes: &[u8]) -> Option<(bool, [f64; 3])> {
    let s = std::str::from_utf8(bytes).ok()?;
    let mut p = s.split(',');
    let on_ship = p.next()? == "1";
    let pos = [p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?];
    Some((on_ship, pos))
}

/// Compact block-property parser for Horizon state strings like `skycraft:ship_helm[facing=north]`.
pub fn parse_state_string(raw: &str) -> (String, BTreeMap<String, String>) {
    let mut props = BTreeMap::new();
    if let Some((base, rest)) = raw.split_once('[') {
        let inner = rest.trim_end_matches(']');
        for pair in inner.split(',') {
            if let Some((k, v)) = pair.split_once('=')
                && !k.is_empty()
            {
                props.insert(k.to_owned(), v.to_owned());
            }
        }
        (base.to_owned(), props)
    } else {
        (raw.to_owned(), props)
    }
}

fn decode_len_fields(mut s: &str) -> Option<Vec<&str>> {
    let mut out = Vec::new();
    while !s.is_empty() {
        let colon = s.find(':')?;
        let len: usize = s[..colon].parse().ok()?;
        let rest = &s[colon + 1..];
        if rest.len() < len + 1 {
            return None;
        }
        out.push(&rest[..len]);
        if !rest[len..].starts_with(';') {
            return None;
        }
        s = &rest[len + 1..];
    }
    Some(out)
}
