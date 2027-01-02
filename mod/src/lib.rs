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
mod keybinds;
mod pilot;
mod portal;
mod portal_ui;
mod render;
mod seats;
mod signal;
mod sim;
mod solid;
mod toolkit;
mod world_store;

use game::{HelmAction, HelmSnapshot, MOD_ID, lock};
use mod_api::{
    CameraDistanceEvent, CameraPoseEvent, ClientHost, ClientTickPostEvent, Command,
    CommandArgumentValue, ENERGY, EntityMountEvent, Flow, GeneralEntityCategory, GeneralSavePolicy,
    Hand, Hooks, HostSide, IPayloadContext, IPayloadHandler, InputKeyEvent, InteractionAttempt,
    InteractionKey, InteractionKeyMappingTriggeredEvent, InteractionResult, ItemTooltipEvent,
    LevelTickPostEvent, LocalPlayerMovedEvent, MovementInputV2Event, PayloadBytes,
    PayloadHandleError, PlayerTickPostEvent, PlayerTickPreEvent, RegisterCommandsEvent, RegisterEntityRenderersEvent,
    Registrar, RegistrationContext, RenderGuiPostEvent, RightClickBlockEvent, RunModCommandEvent,
    ScreenKeyPressedPreEvent, ScreenMouseButtonPressedPreEvent, ScreenRenderPostEvent, ServerHost,
    Text, TriState, WorldSavedEvent, horizon_mod,
};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use world_store::SkycraftState;

const COMMANDS: [&str; 4] = [
    "skycraft status",
    "skycraft portal",
    "skycraft portal <radius:integer>",
    "skycraft portal <mode:word> [radius:integer]",
];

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
            let link_keys: Vec<(u8, String)> = snap
                .signal_links
                .iter()
                .map(|l| (l.slot, keybinds::normalize_key_name(&l.key)))
                .collect();
            pilot::set_link_keys(link_keys);
            let was_piloting = pilot::active_ship().is_some();
            if snap.piloting && !snap.ship_id.is_empty() {
                pilot::set_piloting(Some(snap.ship_id.clone()), snap.hover_lock);
            } else {
                pilot::set_piloting(None, snap.hover_lock);
            }
            pilot::apply_camera_transition(host);
            let just_took_helm = !was_piloting && snap.piloting;
            portal_ui::clear();
            helm_ui::set_snapshot(snap);
            if just_took_helm {
                if host.mod_screen() == Some(MOD_ID) {
                    let _ = host.mod_screen_close(MOD_ID);
                }
            } else if host.mod_screen() != Some(MOD_ID) {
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

struct RiftSyncClient;
impl IPayloadHandler for RiftSyncClient {
    fn handle(
        &self,
        bytes: PayloadBytes,
        _context: &mut dyn IPayloadContext,
    ) -> Result<(), PayloadHandleError> {
        portal::apply_client_sync(&bytes.0);
        Ok(())
    }
}

struct PortalUiSyncClient;
impl IPayloadHandler for PortalUiSyncClient {
    fn handle(
        &self,
        bytes: PayloadBytes,
        context: &mut dyn IPayloadContext,
    ) -> Result<(), PayloadHandleError> {
        let host = context
            .client_host()
            .map_err(|e| PayloadHandleError::Failed(format!("{e:?}")))?;
        if let Some(snap) = game::PortalSnapshot::from_payload(&bytes.0) {
            helm_ui::clear();
            portal_ui::set_snapshot(snap);
            if host.mod_screen() != Some(MOD_ID) {
                let _ = host.mod_screen_open(MOD_ID);
            }
        }
        Ok(())
    }
}

struct PortalUiActionServer(Arc<SkycraftState>);
impl IPayloadHandler for PortalUiActionServer {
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
        if let Some(act) = game::PortalAction::from_payload(&bytes.0) {
            portal::handle_portal_action(&self.0, host, player_ref.uuid(), act);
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
                let now_piloting = {
                    let mut map = lock(&self.0.vessels);
                    if let Some(v) = map.get_mut(&ship_id) {
                        if v.pilot_uuid == Some(player_id) {
                            v.pilot_uuid = None;
                            v.input = Default::default();
                            false
                        } else {
                            v.pilot_uuid = Some(player_id);
                            true
                        }
                    } else {
                        false
                    }
                };
                if now_piloting {
                    let _ = seats::seat_pilot_on_vessel(&self.0, host, player_id, &ship_id);
                } else {
                    seats::unseat_player(&self.0, host, player_id);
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
            HelmAction::InteractOnboard { ship_id, local_pos } => {
                blocks::interact_onboard_block(&self.0, host, player_id, &ship_id, local_pos);
            }
            HelmAction::InsertLink { helm_pos, ship_id, slot } => {
                signal::insert_link(&self.0, host, player_id, helm_pos, &ship_id, slot);
            }
            HelmAction::RemoveLink { helm_pos, ship_id, slot } => {
                signal::remove_link(&self.0, host, player_id, helm_pos, &ship_id, slot);
            }
            HelmAction::BindLinkKey { helm_pos, ship_id, slot, key } => {
                signal::bind_link_key(&self.0, host, player_id, helm_pos, &ship_id, slot, &key);
            }
            HelmAction::ToggleLinkMode { helm_pos, ship_id, slot } => {
                signal::toggle_link_mode(&self.0, host, player_id, helm_pos, &ship_id, slot);
            }
            HelmAction::TriggerLink { helm_pos, ship_id, slot } => {
                signal::trigger_link(&self.0, host, player_id, helm_pos, &ship_id, slot);
            }
            HelmAction::SetRampRate { helm_pos, ship_id, pct_per_sec } => {
                let clamped = pct_per_sec.clamp(1, 100);
                if !ship_id.is_empty() {
                    if let Some(v) = lock(&self.0.vessels).get_mut(&ship_id) {
                        v.record.flight.ramp_rate_pct_per_sec = clamped;
                        v.dirty = true;
                    }
                    self.0.flush_one(&ship_id);
                } else {
                    self.0.set_docked_ramp(helm_pos, clamped);
                    self.0.save_docked_state();
                }
                if let Some(player) = host.player(player_id)
                    && let Some(level) = player.level(host)
                {
                    let sid = (!ship_id.is_empty()).then_some(ship_id.as_str());
                    let snap = blocks::snapshot_for_helm(&self.0, host, level, helm_pos, sid);
                    blocks::send_helm_snapshot(host, player_id, &snap);
                }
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
            let _ = player.hold_up(host);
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
        reg.play_to_client(game::rift_sync_channel(), Some(Arc::new(RiftSyncClient)));
        reg.play_to_client(
            game::portal_ui_sync_channel(),
            Some(Arc::new(PortalUiSyncClient)),
        );
        reg.play_to_server(
            game::helm_action_channel(),
            Arc::new(HelmActionServer(s.clone())),
        );
        reg.play_to_server(
            game::portal_ui_action_channel(),
            Arc::new(PortalUiActionServer(s.clone())),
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
                    capacity: sim::vessel::THRUSTER_FE as u32,
                }))
            } else {
                None
            }
        });

        let ion_be = r
            .block_entity_type("skycraft:ion_thruster")
            .blocks(&[sim::vessel::ID_ION_THRUSTER])
            .build();
        let s_ion = s.clone();
        r.block_entity_capability(&ENERGY, &ion_be, move |_, at| {
            if blocks::is_energy_side(at.side) {
                Some(Box::new(blocks::ThrusterEnergyHandler {
                    state: s_ion.clone(),
                    pos: at.pos,
                    capacity: sim::vessel::SPEC_ION_THRUSTER.capacity_fe as u32,
                }))
            } else {
                None
            }
        });

        let plasma_be = r
            .block_entity_type("skycraft:plasma_thruster")
            .blocks(&[sim::vessel::ID_PLASMA_THRUSTER])
            .build();
        let s_plasma = s.clone();
        r.block_entity_capability(&ENERGY, &plasma_be, move |_, at| {
            if blocks::is_energy_side(at.side) {
                Some(Box::new(blocks::ThrusterEnergyHandler {
                    state: s_plasma.clone(),
                    pos: at.pos,
                    capacity: sim::vessel::SPEC_PLASMA_THRUSTER.capacity_fe as u32,
                }))
            } else {
                None
            }
        });

        let capacitor_be = r
            .block_entity_type("skycraft:aether_capacitor")
            .blocks(&[sim::vessel::ID_CAPACITOR])
            .build();
        let s_cap = s.clone();
        r.block_entity_capability(&ENERGY, &capacitor_be, move |_, at| {
            if blocks::is_energy_side(at.side) {
                Some(Box::new(blocks::ThrusterEnergyHandler {
                    state: s_cap.clone(),
                    pos: at.pos,
                    capacity: sim::vessel::CAPACITOR_FE as u32,
                }))
            } else {
                None
            }
        });

        let portal_be = r
            .block_entity_type("skycraft:portal_generator")
            .blocks(&[sim::vessel::ID_PORTAL_GEN])
            .build();
        let _ = r.block_entity_part(&portal_be, blocks::PortalGeneratorPart(s.clone()));
        let s_pgen = s.clone();
        r.block_entity_capability(&ENERGY, &portal_be, move |_, at| {
            if blocks::is_energy_side(at.side) {
                Some(Box::new(blocks::ThrusterEnergyHandler {
                    state: s_pgen.clone(),
                    pos: at.pos,
                    capacity: sim::vessel::PORTAL_GEN_FE as u32,
                }))
            } else {
                None
            }
        });

        // Invisible smooth-interpolated seat entity for Pilot Seats & flying ships.
        // - Must use the owned namespaced ID `"skycraft:seat"` explicitly.
        // - Must use `GeneralSavePolicy::Save` because Horizon's `Entity.startRiding`
        //   (`native_riding_preconditions`) refuses non-serializable (`NoSave`) vehicles!
        //   Orphan/empty `skycraft:seat` entities are automatically discarded by `seats.rs`.
        let _ = r.declare_general_entity(
            sim::vessel::ENTITY_SEAT,
            GeneralEntityCategory::Misc,
            0.25,
            0.1,
            GeneralSavePolicy::Save,
            false,
            16,
            1,
            0,
            &[],
        );

        // Volumetric cosmic dimensional rift portal entity (`skycraft:rift_portal`).
        let _ = r.declare_general_entity(
            portal::ENTITY_RIFT_PORTAL,
            GeneralEntityCategory::Misc,
            12.0,
            12.0,
            GeneralSavePolicy::NoSave,
            false,
            16,
            2,
            0,
            &[],
        );

        // Interactive & directional blocks.
        let helm_key = r.block_key(sim::vessel::ID_HELM);
        r.block_part(helm_key, blocks::ShipHelmPart(s.clone()));

        let seat_key = r.block_key(sim::vessel::ID_PILOT_SEAT);
        r.block_part(seat_key, blocks::PilotSeatPart(s.clone()));

        let propeller_key = r.block_key(sim::vessel::ID_PROPELLER);
        r.block_part(propeller_key, blocks::ShipPropellerPart);

        let boiler_key = r.block_key(blocks::ID_BOILER);
        r.block_part(boiler_key, blocks::SteamBoilerPart(s.clone()));

        let thruster_key = r.block_key(blocks::ID_THRUSTER);
        r.block_part(
            thruster_key,
            blocks::AetherPowerPart {
                state: s.clone(),
                capacity: sim::vessel::THRUSTER_FE,
                label: "Aether Thruster",
                directional_6way: true,
            },
        );

        let ion_key = r.block_key(sim::vessel::ID_ION_THRUSTER);
        r.block_part(
            ion_key,
            blocks::AetherPowerPart {
                state: s.clone(),
                capacity: sim::vessel::SPEC_ION_THRUSTER.capacity_fe,
                label: "Ion Thruster",
                directional_6way: true,
            },
        );

        let plasma_key = r.block_key(sim::vessel::ID_PLASMA_THRUSTER);
        r.block_part(
            plasma_key,
            blocks::AetherPowerPart {
                state: s.clone(),
                capacity: sim::vessel::SPEC_PLASMA_THRUSTER.capacity_fe,
                label: "Plasma Thruster",
                directional_6way: true,
            },
        );

        let capacitor_key = r.block_key(sim::vessel::ID_CAPACITOR);
        r.block_part(
            capacitor_key,
            blocks::AetherPowerPart {
                state: s.clone(),
                capacity: sim::vessel::CAPACITOR_FE,
                label: "Aether Capacitor",
                directional_6way: false,
            },
        );

        let pulse_key = r.block_key(sim::vessel::ID_SIGNAL_PULSE);
        r.block_part(pulse_key, signal::SignalPulseBlockPart);

        let wrench_item = r.item_key(blocks::ITEM_WRENCH);
        r.item_part(wrench_item, blocks::ShipwrightWrenchItemPart);

        let link_item = r.item_key(sim::vessel::ITEM_SIGNAL_LINK);
        r.item_part(link_item, signal::SignalLinkItemPart);

        let mooring_key = r.block_key(sim::vessel::ID_MOORING);
        r.block_part(mooring_key, blocks::MooringPostPart(s));
    }

    fn register_entity_renderers(
        &self,
        _cx: &RegistrationContext,
        event: &mut RegisterEntityRenderersEvent<'_>,
    ) {
        event.renderers.register(
            portal::ENTITY_RIFT_PORTAL.to_owned(),
            Arc::new(portal::RiftPortalRenderer),
        );
    }

    fn level_tick_post(&self, host: HostSide, event: &mut LevelTickPostEvent) {
        if let HostSide::Server(server) = host {
            let tick = self.state.server_tick.fetch_add(1, Ordering::Relaxed) + 1;
            if tick.is_multiple_of(20) {
                blocks::reconcile_ship_anchors(&self.state, server);
            }
            self.state.flush_dirty();
            self.state.save_docked_state();
            seats::cleanup_empty_seats(&self.state, server, event.level, tick.is_multiple_of(100));
            portal::tick_rift_portals(&self.state, server);
            portal::tick_pending_arrivals(&self.state, server, event.level);
            signal::tick_active_pulses(&self.state, server, event.level);
            solid::server_level_tick(&self.state, server, event.level);
        }
    }

    fn entity_mount(
        &self,
        host: &mut dyn ServerHost,
        event: &mut EntityMountEvent<'_>,
    ) -> Flow {
        seats::on_entity_mount(&self.state, host, event)
    }

    fn right_click_block(&self, host: HostSide, event: &mut RightClickBlockEvent<'_>) -> Flow {
        let HostSide::Server(server) = host else {
            return Flow::Continue;
        };
        if event.click.hand != Hand::Main {
            return Flow::Continue;
        }
        let Some(stack) = event.click.stack else {
            return Flow::Continue;
        };
        let held_id = stack.item().id(server);
        if held_id == sim::vessel::ITEM_SIGNAL_LINK {
            let Some(player) = server.player(event.click.player) else {
                return Flow::Continue;
            };
            if player.entity().is_shift_key_down(server) != Some(true) {
                return Flow::Continue;
            }
            let face = event.click.hit.face;
            if signal::bind_held_link(server, event.click.player, event.click.pos, face) {
                *event.use_block = TriState::False;
                *event.use_item = TriState::False;
                *event.cancellation_result = InteractionResult::Success;
                return Flow::Cancel;
            }
            return Flow::Continue;
        }
        if held_id == blocks::ITEM_WRENCH
            && blocks::try_wrench_click(server, event.click.player, event.click.pos)
        {
            *event.use_block = TriState::False;
            *event.use_item = TriState::False;
            *event.cancellation_result = InteractionResult::Success;
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn input_key(&self, host: &mut dyn ClientHost, event: &mut InputKeyEvent<'_>) {
        pilot::on_input_key(host, event);
    }

    fn player_tick_pre(&self, _host: HostSide, _event: &mut PlayerTickPreEvent) {
        // Local player ship riding & solid OBB collision now runs in `local_player_moved`
        // (after vanilla gravity/walking, before `LocalPlayer.sendChanges`).
    }

    fn local_player_moved(&self, host: &mut dyn ClientHost, _event: &mut LocalPlayerMovedEvent) {
        solid::client_local_player_moved(host);
    }

    fn camera_distance(&self, _host: &dyn ClientHost, event: &mut CameraDistanceEvent<'_>) {
        if let Some(dist) = pilot::desired_camera_distance() {
            event.distance = dist;
        }
    }

    fn camera_pose(&self, host: &dyn ClientHost, event: &mut CameraPoseEvent<'_>) {
        pilot::apply_smooth_camera_turn(host, event);
    }

    fn player_tick_post(&self, _host: HostSide, _event: &mut PlayerTickPostEvent) {
        // Local player riding runs in `player_tick_pre` before vanilla player motion.
    }

    fn world_saved(&self, _host: &mut dyn ServerHost, _event: &mut WorldSavedEvent) {
        let ids: Vec<String> = lock(&self.state.vessels).keys().cloned().collect();
        for id in ids {
            self.state.flush_one(&id);
        }
        self.state.save_docked_state();
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _event: &mut ClientTickPostEvent) {
        render::advance_client_tick_if_needed();
        helm_ui::flush_outbox(host);
        portal_ui::flush_outbox(host);
        pilot::flush(host);
    }

    fn interaction_key_mapping_triggered(
        &self,
        host: &mut dyn ClientHost,
        event: &mut InteractionKeyMappingTriggeredEvent,
    ) -> Flow {
        if event.key != InteractionKey::Use
            || event.attempt != InteractionAttempt::Press
            || event.hand != Hand::Main
            || host.mod_screen().is_some()
        {
            return Flow::Continue;
        }
        let vessels = render::all();
        if vessels.is_empty() {
            return Flow::Continue;
        }
        let Some(player) = host.local_player() else {
            return Flow::Continue;
        };
        let (Some(eye), Some(look)) = (
            player.entity().eye_position(host),
            player.entity().view_vector(host),
        ) else {
            return Flow::Continue;
        };

        let mut best: Option<(f64, String, [i32; 3], String)> = None;
        for v in &vessels {
            if let Some(hit) = sim::obb::raycast_vessel(eye, look, 6.5, &v.pose, &v.blocks)
                && best.as_ref().is_none_or(|b| hit.distance < b.0)
            {
                best = Some((hit.distance, v.id.clone(), hit.local_pos, hit.block_id));
            }
        }
        let Some((_, ship_id, local_pos, block_id)) = best else {
            // While piloting in zoomed-out camera, right-clicking lets the captain reopen the
            // Helm Dashboard cleanly even if the cursor isn't aimed right at the Helm block.
            if let Some(active_id) = pilot::active_ship() {
                let act = HelmAction::Refresh {
                    helm_pos: [0; 3],
                    ship_id: active_id,
                };
                let _ = host.send_payload_to_server(&game::helm_action_channel(), act.to_payload());
                event.swing_hand = true;
                return Flow::Cancel;
            }
            return Flow::Continue;
        };
        if matches!(
            block_id.as_str(),
            sim::vessel::ID_HELM
                | sim::vessel::ID_PILOT_SEAT
                | sim::vessel::ID_PORTAL_GEN
                | sim::vessel::ID_BOILER
                | sim::vessel::ID_CAPACITOR
                | sim::vessel::ID_THRUSTER
                | sim::vessel::ID_ION_THRUSTER
                | sim::vessel::ID_PLASMA_THRUSTER
        ) {
            let act = HelmAction::InteractOnboard { ship_id, local_pos };
            let _ = host.send_payload_to_server(&game::helm_action_channel(), act.to_payload());
            event.swing_hand = true;
            return Flow::Cancel;
        } else if pilot::active_ship().as_deref() == Some(ship_id.as_str()) {
            let act = HelmAction::Refresh {
                helm_pos: [0; 3],
                ship_id,
            };
            let _ = host.send_payload_to_server(&game::helm_action_channel(), act.to_payload());
            event.swing_hand = true;
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn render_gui_post(&self, _host: &dyn ClientHost, event: &mut RenderGuiPostEvent<'_>) {
        helm_ui::render_flight_hud(event.draw, event.corners);
    }

    fn item_tooltip(&self, host: &dyn ClientHost, event: &mut ItemTooltipEvent<'_>) {
        let item_id = event.stack.item().id(host);
        let Some((role, detail)) = skycraft_item_tooltip(&item_id) else {
            return;
        };
        // Packed ABGR (`rgba(r, g, b, a)`): cyan headline + muted silver-blue detail.
        const COL_ROLE: u32 = (0xFF << 24) | (0xEB << 16) | (0xDC << 8) | 0x56;
        const COL_DETAIL: u32 = (0xFF << 24) | (0xC6 << 16) | (0xB6 << 8) | 0xA4;
        let insert_at = if event.lines.is_empty() { 0 } else { 1 };
        event.lines.insert(insert_at, (Text::literal(role), COL_ROLE));
        event
            .lines
            .insert(insert_at + 1, (Text::literal(detail), COL_DETAIL));
    }

    fn movement_input_v2(&self, _host: &dyn ClientHost, event: &mut MovementInputV2Event) {
        pilot::on_movement_input(event);
    }

    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        if event.screen.id == "mod" && host.mod_screen() == Some(MOD_ID) {
            if portal_ui::is_open() {
                portal_ui::render(event.draw, event.screen);
            } else if helm_ui::is_open() {
                helm_ui::render(event.draw, event.screen);
            }
        }
    }

    fn screen_mouse_button_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonPressedPreEvent<'_>,
    ) -> Flow {
        if event.screen.id == "mod" && host.mod_screen() == Some(MOD_ID) && event.button == 0 {
            if portal_ui::is_open() && portal_ui::handle_click(host, event.screen) {
                return Flow::Cancel;
            }
            if helm_ui::is_open() && helm_ui::handle_click(host, event.screen) {
                return Flow::Cancel;
            }
        }
        Flow::Continue
    }

    fn screen_key_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenKeyPressedPreEvent<'_>,
    ) -> Flow {
        if event.screen.id == "mod" && host.mod_screen() == Some(MOD_ID) {
            if portal_ui::is_open() && portal_ui::handle_key(host, event.key) {
                return Flow::Cancel;
            }
            if helm_ui::is_open() && helm_ui::handle_key(host, event.key) {
                return Flow::Cancel;
            }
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
        let sub = event.command.literals.get(1).map(String::as_str);
        if sub == Some("portal") {
            let mut mode: Option<String> = None;
            let mut radius_opt: Option<f32> = None;
            for arg in &event.command.arguments {
                match (&arg.name[..], &arg.value) {
                    ("mode", CommandArgumentValue::String(s)) => mode = Some(s.clone()),
                    ("radius", CommandArgumentValue::Integer(n)) => {
                        radius_opt = Some((*n as f32).clamp(3.0, 24.0));
                    }
                    _ => {}
                }
            }
            if mode.as_deref() == Some("clear") {
                let closed = portal::close_all_rifts(&self.state);
                let _ = host.commands().feedback(Text::literal(format!(
                    "Collapsing {closed} dimensional rift portal(s)."
                )));
                return Flow::Cancel;
            }
            let theme = mode
                .as_deref()
                .map(portal::PortalTheme::from_name)
                .unwrap_or_default();
            let radius = radius_opt.unwrap_or(7.0);
            let dim = event
                .command
                .dimension
                .id(host)
                .unwrap_or_else(|| "minecraft:overworld".to_owned());
            let Some(level) = host.level(&dim).or_else(|| host.level("minecraft:overworld")) else {
                return Flow::Cancel;
            };
            let yaw = event.command.rotation[0];
            let yaw_rad = f64::from(yaw).to_radians();
            let dist = f64::from(radius) * 2.2 + 8.0;
            let center = [
                event.command.position[0] - yaw_rad.sin() * dist,
                event.command.position[1] + f64::from(radius) * 0.45 + 2.0,
                event.command.position[2] + yaw_rad.cos() * dist,
            ];
            let face_player_yaw = (yaw + 180.0).rem_euclid(360.0);
            let msg = match portal::spawn_rift_portal(
                &self.state,
                host,
                level,
                &dim,
                center,
                face_player_yaw,
                radius,
                theme,
                "minecraft:the_nether".to_owned(),
                20 * 120,
            ) {
                Some(_) => format!(
                    "Opened {} dimensional rift (radius {:.0}b, diameter {:.0}b) ahead. Use `/skycraft portal clear` to close.",
                    theme.code(),
                    radius,
                    radius * 2.0
                ),
                None => "Could not spawn dimensional rift at this position.".to_owned(),
            };
            let _ = host.commands().feedback(Text::literal(msg));
            return Flow::Cancel;
        }
        let (count, blocks) = self.state.summary();
        let line = format!(
            "Horizon Skycraft: {count} active airship(s), {blocks} hull blocks tracked."
        );
        let _ = host.commands().feedback(Text::literal(line));
        Flow::Cancel
    }
}

fn skycraft_item_tooltip(item_id: &str) -> Option<(&'static str, &'static str)> {
    match item_id {
        "skycraft:ship_helm" => Some((
            "Bridge flight computer & ship assembly core",
            "Right-click to assemble, pilot, or open Ship Control.",
        )),
        "skycraft:pilot_seat" => Some((
            "Command chair for smooth zero-stutter seated flight",
            "Auto-seats the pilot at the Helm; crew can right-click to sit.",
        )),
        "skycraft:portal_generator" => Some((
            "Opens ship-sized dimensional rifts ahead of your bow",
            "250k FE buffer (50k FE/rift); right-click to set target, trigger via Redstone/Signal Link.",
        )),
        "skycraft:balloon_envelope" => Some((
            "Passive atmospheric lift envelope (+12 lift)",
            "Keeps airships buoyant in atmosphere without burning fuel or FE.",
        )),
        "skycraft:ship_propeller" => Some((
            "Atmospheric cruise engine (no FE required)",
            "Boosted by Steam Boilers; produces zero thrust in space.",
        )),
        "skycraft:aether_thruster" => Some((
            "Tier 1 rocket thruster (50k FE, 6-way mount)",
            "Face downward for VTOL lift or rearward for forward thrust.",
        )),
        "skycraft:ion_thruster" => Some((
            "Tier 2 high-efficiency deep-space thruster (250k FE)",
            "Best FE economy for long-range orbital & space flight.",
        )),
        "skycraft:plasma_thruster" => Some((
            "Tier 3 heavy capital thruster (1,000k FE)",
            "Maximum lift and thrust for large hulls in air or space.",
        )),
        "skycraft:aether_capacitor" => Some((
            "High-capacity ship energy bank (+1,000k FE)",
            "Powers thrusters, gyros, and dimensional portal jumps.",
        )),
        "skycraft:rcs_gyro" => Some((
            "Attitude stabilizer & yaw turn authority",
            "Keeps hull level and increases turning speed in air & space.",
        )),
        "skycraft:steam_boiler" => Some((
            "Solid-fuel thermal boiler (coal / wood)",
            "Feeds Ship Propellers for full atmospheric cruise thrust.",
        )),
        "skycraft:ballast_tank" => Some((
            "Buoyancy & altitude trim tank",
            "Improves vertical climb and descent control on airships.",
        )),
        "skycraft:mooring_post" => Some((
            "Precision hover-docking pad for your ships",
            "Right-click to dock or release your ship hovering 1 block above.",
        )),
        "skycraft:shipwright_wrench" => Some((
            "Block rotation & hull diagnostic wrench",
            "Right-click blocks to rotate (Shift reverses) or scan a Helm.",
        )),
        "skycraft:signal_link" => Some((
            "Wireless onboard redstone & portal hotkey linker",
            "Shift+right-click redstone or Portal Generator to link to your cockpit.",
        )),
        _ => None,
    }
}

#[cfg(test)]
mod payload_tests {
    use super::*;

    #[test]
    fn helm_snapshot_and_action_payload_roundtrip() {
        let link = sim::vessel::SignalLinkEntry {
            slot: 0,
            target_world: [12, 82, -18],
            target_face: [0, 1, 0],
            local_pos: Some([2, 2, 2]),
            block_id: "lumenlance:emitter".to_owned(),
            label: "Emitter".to_owned(),
            key: "key.keyboard.r".to_owned(),
            mode: sim::vessel::SignalMode::Toggle,
            active: true,
        };
        let snap = HelmSnapshot {
            ship_id: "ship-1-0001".to_owned(),
            helm_pos: [10, 80, -20],
            flying: true,
            piloting: false,
            hover_lock: true,
            block_count: 14,
            mass: 22.5,
            lift_capacity: 24.0,
            forward_thrust: 40.0,
            speed: 0.42,
            altitude: 96.5,
            fuel_ticks: 900,
            energy_fe: 125_000,
            energy_cap_fe: 500_000,
            can_fly: true,
            message: "Spaceship Ready (TWR 1.24, Cabin SEALED)".to_owned(),
            vertical_twr: 1.244,
            atmo_density: 1.0,
            cabin_sealed: true,
            gyro_count: 2,
            capacitor_count: 1,
            max_thruster_tier: 2,
            signal_links: vec![link],
            ramp_rate_pct_per_sec: 25,
            thrust_output: 0.625,
        };
        let encoded = snap.to_payload();
        let decoded = HelmSnapshot::from_payload(&encoded.0).unwrap();
        assert_eq!(decoded, snap);

        for act in [
            HelmAction::Launch { helm_pos: [10, 80, -20] },
            HelmAction::InteractOnboard { ship_id: "ship-1-0001".to_owned(), local_pos: [1, 0, -2] },
            HelmAction::InsertLink { helm_pos: [1, 2, 3], ship_id: "ship-1".to_owned(), slot: 2 },
            HelmAction::RemoveLink { helm_pos: [1, 2, 3], ship_id: String::new(), slot: 2 },
            HelmAction::BindLinkKey {
                helm_pos: [1, 2, 3],
                ship_id: "ship-1".to_owned(),
                slot: 0,
                key: "key.keyboard.r".to_owned(),
            },
            HelmAction::ToggleLinkMode { helm_pos: [1, 2, 3], ship_id: String::new(), slot: 1 },
            HelmAction::TriggerLink { helm_pos: [1, 2, 3], ship_id: "ship-1".to_owned(), slot: 0 },
            HelmAction::SetRampRate { helm_pos: [1, 2, 3], ship_id: "ship-1".to_owned(), pct_per_sec: 25 },
        ] {
            assert_eq!(HelmAction::from_payload(&act.to_payload().0), Some(act));
        }
    }

    #[test]
    fn keybinds_encode_decode_and_normalize() {
        assert_eq!(keybinds::normalize_key_name("W"), "key.keyboard.w");
        assert_eq!(keybinds::normalize_key_name("left shift"), "key.keyboard.left.shift");
        assert_eq!(keybinds::short_key_label("key.keyboard.left.shift"), "LSHF");
        assert_eq!(keybinds::short_key_label("key.keyboard.space"), "SPC");
        let mut b = keybinds::KeyBindings::default();
        b.set(keybinds::FlightControl::Forward, "I".to_owned());
        b.set(keybinds::FlightControl::HoverToggle, "G".to_owned());
        let decoded = keybinds::KeyBindings::decode(&b.encode());
        assert_eq!(decoded, b);
    }

    #[test]
    fn docked_state_v2_preserves_signal_links() {
        let mut energy = std::collections::BTreeMap::new();
        energy.insert([10, 80, -4], 250_000u64);
        let mut fuel = std::collections::BTreeMap::new();
        fuel.insert([9, 80, -4], 1600u64);
        let mut links = std::collections::BTreeMap::new();
        links.insert(
            [10, 81, -4],
            vec![sim::vessel::SignalLinkEntry {
                slot: 0,
                target_world: [12, 82, -4],
                target_face: [0, 1, 0],
                local_pos: None,
                block_id: "lumenlance:emitter".to_owned(),
                label: "Emitter".to_owned(),
                key: "key.keyboard.f".to_owned(),
                mode: sim::vessel::SignalMode::Pulse,
                active: false,
            }],
        );
        let bytes = world_store::encode_docked_state_v2(&energy, &fuel, &links);
        let (de, df, dl) = world_store::decode_docked_state_v2(&bytes).unwrap();
        assert_eq!(de, energy);
        assert_eq!(df, fuel);
        assert_eq!(dl, links);

        let mut ramps = std::collections::BTreeMap::new();
        ramps.insert([10, 81, -4], 15u8);
        let v3 = world_store::encode_docked_state_v3(&energy, &fuel, &links, &ramps);
        let (de3, df3, dl3, dr3) = world_store::decode_docked_state_v3(&v3).unwrap();
        assert_eq!(de3, energy);
        assert_eq!(df3, fuel);
        assert_eq!(dl3, links);
        assert_eq!(dr3, ramps);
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
        let pose = sim::physics::VesselPose::at_block([5, 295, -5], 45.0);
        let mut props = std::collections::BTreeMap::new();
        props.insert("facing".to_owned(), "east".to_owned());
        let blocks = vec![sim::vessel::VesselBlock {
            local: [0, 0, 0],
            block_id: sim::vessel::ID_HELM.to_owned(),
            properties: props,
            be_nbt: None,
            shape_boxes: vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        }];
        let mut stats = sim::vessel::compute_stats(&blocks);
        stats.cabin_sealed = true;
        stats.vertical_twr = 1.5;
        let mut flight = sim::physics::FlightState::new(295.0, 2);
        flight.energy_fe = 45_000;
        flight.energy_capacity_fe = 300_000;
        flight.fuel_ticks = 800;
        flight.propeller_spin_deg = 90.0;
        flight.vel = [0.3, 0.0, 0.4];

        let bytes = render::encode_sync(
            "ship-9",
            [5, 295, -5],
            &pose,
            &flight,
            true,
            &stats,
            &blocks,
            [0; 3],
            [0; 3],
            0,
        );
        let decoded = render::decode_sync(&bytes).unwrap();
        assert_eq!(decoded.id, "ship-9");
        assert_eq!(decoded.blocks.len(), 1);
        assert_eq!(
            decoded.blocks[0].properties.get("facing").map(String::as_str),
            Some("east")
        );
        assert!((decoded.propeller_spin_deg - 90.0).abs() < 1e-2);
        assert!((decoded.speed - 0.5).abs() < 1e-2);
        assert_eq!(decoded.energy_fe, 45_000);
        assert_eq!(decoded.energy_cap_fe, 300_000);
        assert_eq!(decoded.fuel_ticks, 800);
        assert!(decoded.hover_lock);
        assert!(decoded.cabin_sealed);
        assert!((decoded.vertical_twr - 1.5).abs() < 1e-2);
    }

    #[test]
    fn docked_state_codec_roundtrip() {
        let mut energy = std::collections::BTreeMap::new();
        energy.insert([10, 80, -4], 215_000u64);
        energy.insert([11, 80, -4], 42_500u64);
        let mut fuel = std::collections::BTreeMap::new();
        fuel.insert([9, 80, -4], 3200u64);
        let bytes = world_store::encode_docked_state(&energy, &fuel);
        let (de, df) = world_store::decode_docked_state(&bytes).unwrap();
        assert_eq!(de, energy);
        assert_eq!(df, fuel);
        assert!(world_store::decode_docked_state(b"BAD!").is_none());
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
