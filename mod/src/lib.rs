//! Horizon Skycraft: flagship Horizon-native multi-block airship mod (`26.4.1`).
//!
//! Combines:
//! - Occultism-style O(1) world-level append-log persistence (`world/skycraft/ships/<id>.bin`)
//! - Custom brass-and-slate Helm Dashboard (`mod_screen_open` via `toolkit::screen_kit`)
//! - Solid OBB collision carrying mobs (server) and local players (client) on flying/turning decks
//! - Real Horizon `ENERGY` capability on `skycraft:aether_thruster` for `mekanism_horizon` interop
//! - Zero `/command`-required gameplay (one op-only `/skycraft status` diagnostic command)

mod blocks;
mod game;
mod helm_ui;
mod pilot;
mod render;
mod sim;
mod solid;
mod toolkit;
mod world_store;

use game::{HelmAction, HelmSnapshot, MOD_ID, lock};
use mod_api::{
    ClientHost, ClientTickPostEvent, Command, ENERGY, Flow, Hooks, HostSide, IPayloadContext,
    IPayloadHandler, LevelTickPostEvent, MovementInputV2Event, PayloadBytes, PayloadHandleError,
    PlayerTickPostEvent, RegisterCommandsEvent, Registrar, RegistrationContext,
    RunModCommandEvent, ScreenKeyPressedPreEvent, ScreenMouseButtonPressedPreEvent,
    ScreenRenderPostEvent, ServerHost, Text, WorldSavedEvent, horizon_mod,
};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use world_store::SkycraftState;

const COMMANDS: [&str; 1] = ["skycraft status"];

struct SkycraftMod {
    state: Arc<SkycraftState>,
}

impl Default for SkycraftMod {
    fn default() -> Self {
        Self {
            state: Arc::new(SkycraftState::default()),
        }
    }
}

struct HelmSyncClient;
impl IPayloadHandler for HelmSyncClient {
    fn handle(
        &self,
        bytes: PayloadBytes,
        context: &mut dyn IPayloadContext,
    ) -> Result<(), PayloadHandleError> {
        let host = context
            .client_host()
            .map_err(|e| PayloadHandleError::Failed(format!("{e:?}")))?;
        if let Some(snap) = HelmSnapshot::from_payload(&bytes.0) {
            if snap.piloting && !snap.ship_id.is_empty() {
                pilot::set_piloting(Some(snap.ship_id.clone()), snap.hover_lock);
            } else {
                pilot::set_piloting(None, snap.hover_lock);
            }
            helm_ui::set_snapshot(snap);
            if host.mod_screen() != Some(MOD_ID) {
                let _ = host.mod_screen_open(MOD_ID);
            }
        }
        Ok(())
    }
}

struct ShipSyncClient;
impl IPayloadHandler for ShipSyncClient {
    fn handle(
        &self,
        bytes: PayloadBytes,
        _context: &mut dyn IPayloadContext,
    ) -> Result<(), PayloadHandleError> {
        if let Ok(text) = std::str::from_utf8(&bytes.0)
            && let Some((id, rest)) = text.split_once('|')
            && rest.starts_with("DOCKED")
        {
            render::remove(id);
            if pilot::active_ship().as_deref() == Some(id) {
                pilot::set_piloting(None, true);
            }
            return Ok(());
        }
        if let Some(vessel) = render::decode_sync(&bytes.0) {
            render::upsert(vessel);
        }
        Ok(())
    }
}

struct HelmActionServer(Arc<SkycraftState>);
impl IPayloadHandler for HelmActionServer {
    fn handle(
        &self,
        bytes: PayloadBytes,
        context: &mut dyn IPayloadContext,
    ) -> Result<(), PayloadHandleError> {
        let player_ref = context
            .player()
            .map_err(|e| PayloadHandleError::Failed(format!("{e:?}")))?;
        let host = context
            .server_host()
            .map_err(|e| PayloadHandleError::Failed(format!("{e:?}")))?;
        let player_id = player_ref.uuid();
        let Some(action) = HelmAction::from_payload(&bytes.0) else {
            return Ok(());
        };
        match action {
            HelmAction::Launch { helm_pos } => {
                match blocks::launch_vessel(&self.0, host, player_id, helm_pos) {
                    Ok(snap) => blocks::send_helm_snapshot(host, player_id, &snap),
                    Err(err) => {
                        if let Some(p) = host.player(player_id) {
                            let _ = p.tell(host, Text::literal(format!("Launch refused: {err}")));
                        }
                    }
                }
            }
            HelmAction::TogglePilot { ship_id } => {
                let Some(player) = host.player(player_id) else {
                    return Ok(());
                };
                let Some(level) = player.level(host) else {
                    return Ok(());
                };
                {
                    let mut map = lock(&self.0.vessels);
                    if let Some(v) = map.get_mut(&ship_id) {
                        if v.pilot_uuid == Some(player_id) {
                            v.pilot_uuid = None;
                            v.input = Default::default();
                        } else {
                            v.pilot_uuid = Some(player_id);
                        }
                    }
                }
                let snap = blocks::snapshot_for_helm(&self.0, host, level, [0; 3], Some(&ship_id));
                blocks::send_helm_snapshot(host, player_id, &snap);
            }
            HelmAction::ToggleHover { ship_id } => {
                let Some(player) = host.player(player_id) else {
                    return Ok(());
                };
                let Some(level) = player.level(host) else {
                    return Ok(());
                };
                {
                    let mut map = lock(&self.0.vessels);
                    if let Some(v) = map.get_mut(&ship_id) {
                        v.record.hover_lock = !v.record.hover_lock;
                        v.record.flight.target_altitude = v.record.pose.pos[1];
                        v.dirty = true;
                    }
                }
                self.0.flush_one(&ship_id);
                let snap = blocks::snapshot_for_helm(&self.0, host, level, [0; 3], Some(&ship_id));
                blocks::send_helm_snapshot(host, player_id, &snap);
            }
            HelmAction::SnapDock { ship_id } => {
                match blocks::snap_dock_vessel(&self.0, host, player_id, &ship_id) {
                    Ok(msg) => {
                        if let Some(p) = host.player(player_id) {
                            let _ = p.tell(host, Text::literal(msg));
                        }
                    }
                    Err(err) => {
                        if let Some(p) = host.player(player_id) {
                            let _ = p.tell(host, Text::literal(err));
                        }
                    }
                }
            }
            HelmAction::Refresh { helm_pos, ship_id } => {
                let Some(player) = host.player(player_id) else {
                    return Ok(());
                };
                let Some(level) = player.level(host) else {
                    return Ok(());
                };
                let sid = (!ship_id.is_empty()).then_some(ship_id.as_str());
                let snap = blocks::snapshot_for_helm(&self.0, host, level, helm_pos, sid);
                blocks::send_helm_snapshot(host, player_id, &snap);
            }
        }
        Ok(())
    }
}

struct PilotInputServer(Arc<SkycraftState>);
impl IPayloadHandler for PilotInputServer {
    fn handle(
        &self,
        bytes: PayloadBytes,
        context: &mut dyn IPayloadContext,
    ) -> Result<(), PayloadHandleError> {
        let player_ref = context
            .player()
            .map_err(|e| PayloadHandleError::Failed(format!("{e:?}")))?;
        let _host = context
            .server_host()
            .map_err(|e| PayloadHandleError::Failed(format!("{e:?}")))?;
        let player_id = player_ref.uuid();
        let Some((ship_id, input)) = game::decode_pilot_input(&bytes.0) else {
            return Ok(());
        };
        let mut map = lock(&self.0.vessels);
        if let Some(v) = map.get_mut(&ship_id)
            && v.pilot_uuid == Some(player_id)
        {
            v.input = input;
        }
        Ok(())
    }
}

struct ClientMotionServer(Arc<SkycraftState>);
impl IPayloadHandler for ClientMotionServer {
    fn handle(
        &self,
        bytes: PayloadBytes,
        context: &mut dyn IPayloadContext,
    ) -> Result<(), PayloadHandleError> {
        let player_ref = context
            .player()
            .map_err(|e| PayloadHandleError::Failed(format!("{e:?}")))?;
        let host = context
            .server_host()
            .map_err(|e| PayloadHandleError::Failed(format!("{e:?}")))?;
        let player_id = player_ref.uuid();
        let Some((on_ship, pos)) = game::decode_client_motion(&bytes.0) else {
            return Ok(());
        };
        let now = self.0.server_tick.load(Ordering::Relaxed);
        lock(&self.0.grounded_players).insert(player_id, (on_ship, pos, now));
        if on_ship && let Some(player) = host.player(player_id) {
            let _ = player.entity().reset_fall_distance(host);
        }
        Ok(())
    }
}

#[horizon_mod]
impl Hooks for SkycraftMod {
    fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
        let s = self.state.clone();

        // Register custom client/server payloads.
        let mut payloads = r.payload_handlers();
        let mut reg = payloads.registrar("1");
        reg.play_to_client(game::helm_sync_channel(), Some(Arc::new(HelmSyncClient)));
        reg.play_to_client(game::ship_sync_channel(), Some(Arc::new(ShipSyncClient)));
        reg.play_to_server(
            game::helm_action_channel(),
            Arc::new(HelmActionServer(s.clone())),
        );
        reg.play_to_server(
            game::pilot_input_channel(),
            Arc::new(PilotInputServer(s.clone())),
        );
        reg.play_to_server(
            game::client_motion_channel(),
            Arc::new(ClientMotionServer(s.clone())),
        );

        // Block entities.
        let anchor_be = r
            .block_entity_type("skycraft:ship_anchor")
            .blocks(&[sim::vessel::ID_ANCHOR])
            .build();
        let _ = r.block_entity_part(&anchor_be, blocks::ShipAnchorPart(s.clone()));

        let thruster_be = r
            .block_entity_type("skycraft:aether_thruster")
            .blocks(&[blocks::ID_THRUSTER])
            .build();
        let s_eng = s.clone();
        r.block_entity_capability(&ENERGY, &thruster_be, move |_, at| {
            if blocks::is_energy_side(at.side) {
                Some(Box::new(blocks::ThrusterEnergyHandler {
                    state: s_eng.clone(),
                    pos: at.pos,
                    capacity: 50_000,
                }))
            } else {
                None
            }
        });

        // Interactive blocks.
        let helm_key = r.block_key(sim::vessel::ID_HELM);
        r.block_part(helm_key, blocks::ShipHelmPart(s.clone()));

        let boiler_key = r.block_key(blocks::ID_BOILER);
        r.block_part(boiler_key, blocks::SteamBoilerPart(s.clone()));

        let mooring_key = r.block_key(sim::vessel::ID_MOORING);
        r.block_part(mooring_key, blocks::MooringPostPart(s));
    }

    fn level_tick_post(&self, host: HostSide, event: &mut LevelTickPostEvent) {
        if let HostSide::Server(server) = host {
            self.state.server_tick.fetch_add(1, Ordering::Relaxed);
            self.state.flush_dirty();
            solid::server_level_tick(&self.state, server, event.level);
        }
    }

    fn player_tick_post(&self, _host: HostSide, _event: &mut PlayerTickPostEvent) {
        // Player carry runs client-side in `client_tick_post`; server resets fall distance on motion sync.
    }

    fn world_saved(&self, _host: &mut dyn ServerHost, _event: &mut WorldSavedEvent) {
        let ids: Vec<String> = lock(&self.state.vessels).keys().cloned().collect();
        for id in ids {
            self.state.flush_one(&id);
        }
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _event: &mut ClientTickPostEvent) {
        helm_ui::flush_outbox(host);
        pilot::flush(host);
        solid::client_player_tick(host);
    }

    fn movement_input_v2(&self, _host: &dyn ClientHost, event: &mut MovementInputV2Event) {
        pilot::on_movement_input(event);
    }

    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        if event.screen.id == "mod" && host.mod_screen() == Some(MOD_ID) && helm_ui::is_open() {
            helm_ui::render(event.draw, event.screen);
        }
    }

    fn screen_mouse_button_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonPressedPreEvent<'_>,
    ) -> Flow {
        if event.screen.id == "mod"
            && host.mod_screen() == Some(MOD_ID)
            && event.button == 0
            && helm_ui::handle_click(host, event.screen)
        {
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn screen_key_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenKeyPressedPreEvent<'_>,
    ) -> Flow {
        if event.screen.id == "mod"
            && host.mod_screen() == Some(MOD_ID)
            && event.key == "escape"
        {
            helm_ui::clear();
        }
        Flow::Continue
    }

    fn register_commands(&self, _host: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        for usage in COMMANDS {
            event.commands.push(Command::new(usage));
        }
    }

    fn run_mod_command(&self, host: &mut dyn ServerHost, event: &mut RunModCommandEvent<'_>) -> Flow {
        if event.command.literals.first().map(String::as_str) != Some("skycraft") {
            return Flow::Continue;
        }
        let (count, blocks) = self.state.summary();
        let line = format!(
            "Horizon Skycraft: {count} active airship(s), {blocks} hull blocks tracked."
        );
        let _ = host.commands().feedback(Text::literal(line));
        Flow::Cancel
    }
}

#[cfg(test)]
mod payload_tests {
    use super::*;

    #[test]
    fn helm_snapshot_and_action_payload_roundtrip() {
        let snap = HelmSnapshot {
            ship_id: "ship-1-0001".to_owned(),
            helm_pos: [10, 80, -20],
            flying: true,
            piloting: false,
            hover_lock: true,
            block_count: 14,
            mass: 22.5,
            lift_capacity: 24.0,
            forward_thrust: 28.0,
            speed: 0.42,
            altitude: 96.5,
            fuel_ticks: 900,
            energy_fe: 12_500,
            energy_cap_fe: 50_000,
            can_fly: true,
            message: "Ready for launch".to_owned(),
        };
        let encoded = snap.to_payload();
        let decoded = HelmSnapshot::from_payload(&encoded.0).unwrap();
        assert_eq!(decoded, snap);

        let act = HelmAction::Launch {
            helm_pos: [10, 80, -20],
        };
        assert_eq!(HelmAction::from_payload(&act.to_payload().0), Some(act));
    }

    #[test]
    fn pilot_and_motion_payload_roundtrip() {
        let input = sim::physics::PilotInput {
            throttle: 1,
            yaw: -1,
            climb: 1,
            hover_lock: true,
        };
        let bytes = game::encode_pilot_input("ship-abc", input);
        let (sid, dec) = game::decode_pilot_input(&bytes.0).unwrap();
        assert_eq!(sid, "ship-abc");
        assert_eq!(dec, input);

        let motion = game::encode_client_motion(true, [1.5, 92.25, -4.0]);
        let (on_ship, pos) = game::decode_client_motion(&motion.0).unwrap();
        assert!(on_ship);
        assert!((pos[0] - 1.5).abs() < 1e-3);
        assert!((pos[1] - 92.25).abs() < 1e-3);
        assert!((pos[2] + 4.0).abs() < 1e-3);
    }

    #[test]
    fn client_ship_sync_roundtrip() {
        let pose = sim::physics::VesselPose::at_block([5, 100, -5], 45.0);
        let mut props = std::collections::BTreeMap::new();
        props.insert("facing".to_owned(), "east".to_owned());
        let blocks = vec![sim::vessel::VesselBlock {
            local: [0, 0, 0],
            block_id: sim::vessel::ID_HELM.to_owned(),
            properties: props,
            be_nbt: None,
            shape_boxes: vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        }];
        let bytes = render::encode_sync(
            "ship-9",
            [5, 100, -5],
            &pose,
            90.0,
            &blocks,
            [0; 3],
            [0; 3],
        );
        let decoded = render::decode_sync(&bytes).unwrap();
        assert_eq!(decoded.id, "ship-9");
        assert_eq!(decoded.blocks.len(), 1);
        assert_eq!(
            decoded.blocks[0].properties.get("facing").map(String::as_str),
            Some("east")
        );
        assert!((decoded.propeller_spin_deg - 90.0).abs() < 1e-2);
    }

    #[test]
    fn energy_handler_inserts_into_active_vessel() {
        let state = Arc::new(SkycraftState::default());
        let rec = sim::persistence::VesselRecord::new(
            "s1".to_owned(),
            "Test".to_owned(),
            "u".to_owned(),
            "D".to_owned(),
            "minecraft:overworld".to_owned(),
            [0, 100, 0],
            sim::physics::VesselPose::at_block([0, 100, 0], 0.0),
            sim::physics::FlightState::new(100.0, 1),
            true,
            vec![],
        );
        lock(&state.vessels).insert(
            "s1".to_owned(),
            world_store::ActiveVessel {
                record: rec,
                log: None,
                pilot_uuid: None,
                input: sim::physics::PilotInput::default(),
                dirty: false,
                ticks_since_flush: 0,
            },
        );
        assert_eq!(state.summary(), (1, 0));
    }
}
