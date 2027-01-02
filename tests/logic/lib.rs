//! Pure-Rust logic, security, and scale tests for Horizon Skycraft (zero Horizon dependency).

#[path = "../../mod/src/toolkit/append_store.rs"]
pub mod append_store;
#[path = "../../mod/src/toolkit/screen_kit.rs"]
pub mod screen_kit;

#[path = "../../mod/src/sim/mod.rs"]
pub mod sim;

#[cfg(test)]
mod tests {
    use super::append_store::{self, AppendLog};
    use super::screen_kit::{self, Button, GaugeBar, Palette, Rect};
    use super::sim::obb;
    use super::sim::persistence::VesselRecord;
    use super::sim::physics::{self, FlightState, PilotInput, VesselPose};
    use super::sim::vessel::{self, AssemblyError, BlockRole, SampledBlock, VesselBlock};
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(label: &str) -> PathBuf {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("skycraft_test_{label}_{}_{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn blk(id: &str) -> SampledBlock {
        SampledBlock {
            block_id: id.to_owned(),
            properties: BTreeMap::new(),
            be_nbt: None,
            shape_boxes: vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        }
    }

    fn blk_facing(id: &str, facing: &str) -> SampledBlock {
        let mut p = BTreeMap::new();
        p.insert("facing".to_owned(), facing.to_owned());
        SampledBlock {
            block_id: id.to_owned(),
            properties: p,
            be_nbt: None,
            shape_boxes: vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        }
    }

    fn mini_ship_blocks() -> Vec<VesselBlock> {
        let mut world = BTreeMap::new();
        world.insert([0, 0, 0], blk_facing(vessel::ID_HELM, "north"));
        world.insert([0, -1, 0], blk("minecraft:oak_planks"));
        world.insert([1, -1, 0], blk("minecraft:oak_planks"));
        world.insert([-1, -1, 0], blk("minecraft:oak_planks"));
        world.insert([0, -1, 1], blk("minecraft:oak_planks"));
        world.insert([0, -1, -1], blk("minecraft:oak_planks"));
        world.insert([0, 1, 0], blk(vessel::ID_BALLOON));
        world.insert([0, 2, 0], blk(vessel::ID_BALLOON));
        world.insert([0, -1, 2], blk_facing(vessel::ID_PROPELLER, "south"));
        world.insert([1, 0, 0], blk_facing(vessel::ID_THRUSTER, "south"));
        world.insert([-1, 0, 0], blk_facing(vessel::ID_BOILER, "west"));
        world.insert([0, 0, 1], blk(vessel::ID_BALLAST));
        vessel::assemble_hull([0, 0, 0], vessel::MAX_HULL_BLOCKS, |p| world.get(&p).cloned())
            .unwrap()
            .blocks
    }

    // ---- append_store tests ----

    #[test]
    fn valid_id_accepts_safe_slugs() {
        assert!(append_store::valid_id("ship_01"));
        assert!(append_store::valid_id("a-b-c-123"));
        assert!(append_store::valid_id("0123456789abcdef0123456789abcdef"));
    }

    #[test]
    fn valid_id_rejects_traversal_and_bad_chars() {
        for bad in [
            "",
            "..",
            ".",
            "../evil",
            "a/b",
            "a\\b",
            "ship\0x",
            "UPPER",
            "has space",
            "a.bin",
            "0123456789abcdef0123456789abcdef0",
        ] {
            assert!(!append_store::valid_id(bad), "should reject {bad:?}");
        }
    }

    #[test]
    fn safe_store_path_blocks_traversal() {
        let root = PathBuf::from("/tmp/ships");
        assert!(append_store::safe_store_path(&root, "../escape", "bin").is_none());
        assert!(append_store::safe_store_path(&root, "ok_id", "bin").is_some());
    }

    #[test]
    fn crc32_known_vector() {
        assert_eq!(append_store::crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn append_log_roundtrip_and_order() {
        let dir = temp_dir("append_rt");
        let path = append_store::safe_store_path(&dir, "s1", "bin").unwrap();
        let (mut log, frames) = AppendLog::open_and_read(path.clone()).unwrap();
        assert!(frames.is_empty());
        log.append_snapshot(b"first").unwrap();
        log.append_snapshot(b"second").unwrap();
        log.append_snapshot(b"third").unwrap();

        let (_log2, loaded) = AppendLog::open_and_read(path).unwrap();
        assert_eq!(loaded, vec![b"first".to_vec(), b"second".to_vec(), b"third".to_vec()]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn append_log_recovers_from_torn_tail_and_bad_crc() {
        let dir = temp_dir("append_torn");
        let path = dir.join("torn.bin");
        let (mut log, _) = AppendLog::open_and_read(path.clone()).unwrap();
        log.append_snapshot(b"good-1").unwrap();
        log.append_snapshot(b"good-2").unwrap();
        let clean_len = log.log_bytes();

        // Append garbage bytes simulating crash mid-write.
        let mut raw = fs::read(&path).unwrap();
        raw.extend_from_slice(b"HSK1\x05\x00\x00\x00\xDE\xAD\xBE\xEFhi");
        fs::write(&path, &raw).unwrap();

        let (log2, frames) = AppendLog::open_and_read(path.clone()).unwrap();
        assert_eq!(frames, vec![b"good-1".to_vec(), b"good-2".to_vec()]);
        assert_eq!(log2.log_bytes(), clean_len);
        assert!(log2.recovered_tail_bytes() > 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn append_log_auto_compacts_when_bloated() {
        let dir = temp_dir("append_compact");
        let path = dir.join("c.bin");
        let (mut log, _) = AppendLog::open_and_read(path.clone()).unwrap();
        let payload = vec![0x42u8; 512];
        let mut compacted = false;
        for _ in 0..20 {
            if log.append_snapshot(&payload).unwrap() {
                compacted = true;
            }
        }
        assert!(compacted, "expected automatic compaction");
        let (_log2, frames) = AppendLog::open_and_read(path).unwrap();
        assert!(!frames.is_empty());
        assert_eq!(frames.last().unwrap(), &payload);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_store_ids_sorted_and_filtered() {
        let dir = temp_dir("list_ids");
        fs::write(dir.join("beta.bin"), b"x").unwrap();
        fs::write(dir.join("alpha.bin"), b"x").unwrap();
        fs::write(dir.join("BAD.bin"), b"x").unwrap();
        fs::write(dir.join("other.txt"), b"x").unwrap();
        assert_eq!(
            append_store::list_store_ids(&dir, "bin").unwrap(),
            vec!["alpha".to_owned(), "beta".to_owned()]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    // ---- screen_kit tests ----

    #[test]
    fn rect_contains_and_inset() {
        let r = Rect::new(10.0, 20.0, 100.0, 40.0);
        assert!(r.contains(10.0, 20.0));
        assert!(!r.contains(110.0, 20.0));
        assert_eq!(r.bounds(), [10.0, 20.0, 100.0, 40.0]);
        assert_eq!(r.inset(2.0), Rect::new(12.0, 22.0, 96.0, 36.0));
    }

    #[test]
    fn button_hit_testing_skips_disabled() {
        let p = Palette::default();
        let btns = vec![
            Button::new(Rect::new(0.0, 0.0, 50.0, 20.0), "Off", false, false, 1u8),
            Button::new(Rect::new(60.0, 0.0, 50.0, 20.0), "On", true, true, 2u8),
        ];
        assert_eq!(screen_kit::hit_test_buttons(&btns, 10.0, 10.0), None);
        assert_eq!(screen_kit::hit_test_buttons(&btns, 70.0, 10.0), Some(2));
        assert_eq!(btns[0].fill_color(&p, true), p.button_disabled);
        assert_eq!(btns[1].fill_color(&p, false), p.button_active);
    }

    #[test]
    fn gauge_bar_clamps_fraction() {
        let g = GaugeBar::new(Rect::new(0.0, 0.0, 102.0, 10.0), "Lift", 150.0, 100.0, "kg");
        assert!((g.fraction() - 1.0).abs() < 1e-6);
        assert!((g.fill_rect().w - 100.0).abs() < 1e-6);
        let z = GaugeBar::new(Rect::new(0.0, 0.0, 102.0, 10.0), "Empty", 5.0, 0.0, "FE");
        assert_eq!(z.fraction(), 0.0);
    }

    // ---- vessel assembly tests ----

    #[test]
    fn assemble_stops_at_terrain_and_bedrock() {
        let mut world = BTreeMap::new();
        world.insert([0, 0, 0], blk(vessel::ID_HELM));
        world.insert([0, -1, 0], blk("minecraft:oak_planks"));
        world.insert([0, -2, 0], blk("minecraft:grass_block"));
        world.insert([0, -3, 0], blk("minecraft:stone"));
        world.insert([1, 0, 0], blk("minecraft:bedrock"));
        world.insert([0, 1, 0], blk(vessel::ID_BALLOON));

        let res = vessel::assemble_hull([0, 0, 0], 100, |p| world.get(&p).cloned()).unwrap();
        assert_eq!(res.stats.block_count, 3);
        assert_eq!(res.stats.balloon_count, 1);
        assert!(res.stats.can_fly());
    }

    #[test]
    fn assemble_rejects_missing_or_multiple_helms() {
        let empty = BTreeMap::<[i32; 3], SampledBlock>::new();
        assert_eq!(
            vessel::assemble_hull([0, 0, 0], 100, |p| empty.get(&p).cloned()),
            Err(AssemblyError::MissingHelm)
        );

        let mut two = BTreeMap::new();
        two.insert([0, 0, 0], blk(vessel::ID_HELM));
        two.insert([1, 0, 0], blk(vessel::ID_HELM));
        assert_eq!(
            vessel::assemble_hull([0, 0, 0], 100, |p| two.get(&p).cloned()),
            Err(AssemblyError::MultipleHelms(2))
        );
    }

    #[test]
    fn assemble_enforces_block_cap() {
        let mut world = BTreeMap::new();
        world.insert([0, 0, 0], blk(vessel::ID_HELM));
        for x in 1..20 {
            world.insert([x, 0, 0], blk("minecraft:oak_planks"));
        }
        assert_eq!(
            vessel::assemble_hull([0, 0, 0], 10, |p| world.get(&p).cloned()),
            Err(AssemblyError::TooLarge { max: 10 })
        );
    }

    #[test]
    fn assemble_2048_block_scale_and_determinism() {
        let mut world = BTreeMap::new();
        world.insert([0, 0, 0], blk(vessel::ID_HELM));
        // 16 * 16 * 8 = 2048 blocks total.
        for y in 0..8 {
            for z in 0..16 {
                for x in 0..16 {
                    world.entry([x, y, z]).or_insert_with(|| blk("minecraft:oak_planks"));
                }
            }
        }
        let r1 = vessel::assemble_hull([0, 0, 0], vessel::MAX_HULL_BLOCKS, |p| world.get(&p).cloned()).unwrap();
        let r2 = vessel::assemble_hull([0, 0, 0], vessel::MAX_HULL_BLOCKS, |p| world.get(&p).cloned()).unwrap();
        assert_eq!(r1.stats.block_count, 2048);
        assert_eq!(r1.blocks, r2.blocks);
        assert!(!r1.stats.can_fly());
        assert!(r1.stats.balloons_needed() > 0);
    }

    #[test]
    fn readiness_summary_messages_are_clear() {
        let heavy = vec![
            VesselBlock {
                local: [0, 0, 0],
                block_id: vessel::ID_HELM.to_owned(),
                properties: BTreeMap::new(),
                be_nbt: None,
                shape_boxes: vec![],
            },
            VesselBlock {
                local: [1, 0, 0],
                block_id: "minecraft:iron_block".to_owned(),
                properties: BTreeMap::new(),
                be_nbt: None,
                shape_boxes: vec![],
            },
        ];
        let st = vessel::compute_stats(&heavy);
        assert!(st.readiness_summary().contains("Balloon"));
        assert_eq!(BlockRole::classify(vessel::ID_THRUSTER), BlockRole::Thruster);
    }

    // ---- physics tests ----

    #[test]
    fn flight_accelerates_forward_with_fuel_and_energy() {
        let blocks = mini_ship_blocks();
        let stats = vessel::compute_stats(&blocks);
        let mut pose = VesselPose::at_block([0, 100, 0], 0.0); // yaw 0 -> +Z
        let mut flight = FlightState::new(100.0, stats.thruster_count);
        flight.fuel_ticks = 200;
        flight.energy_fe = 5000;

        let input = PilotInput {
            throttle: 1,
            yaw: 0,
            climb: 0,
            hover_lock: true,
        };
        for _ in 0..20 {
            physics::step_flight(&mut pose, &mut flight, &stats, input, |_, _| false);
        }
        assert!(pose.pos[2] > 0.5, "expected +Z movement, got {:?}", pose.pos);
        assert!(flight.fuel_ticks < 200);
        assert!(flight.energy_fe < 5000);
    }

    #[test]
    fn flight_stops_on_world_collision_without_tunneling() {
        let blocks = mini_ship_blocks();
        let stats = vessel::compute_stats(&blocks);
        let mut pose = VesselPose::at_block([0, 100, 0], 0.0);
        let mut flight = FlightState::new(100.0, stats.thruster_count);
        flight.fuel_ticks = 200;

        let input = PilotInput { throttle: 1, yaw: 0, climb: 0, hover_lock: true };
        let mut hit = false;
        for _ in 0..40 {
            let rep = physics::step_flight(&mut pose, &mut flight, &stats, input, |p, _| p[2] >= 2.0);
            if rep.collided_world {
                hit = true;
            }
        }
        assert!(hit);
        assert!(pose.pos[2] < 2.0);
    }

    #[test]
    fn hover_lock_holds_altitude_near_target() {
        let blocks = mini_ship_blocks();
        let stats = vessel::compute_stats(&blocks);
        let mut pose = VesselPose::at_block([0, 100, 0], 0.0);
        let mut flight = FlightState::new(102.0, stats.thruster_count);
        let input = PilotInput { throttle: 0, yaw: 0, climb: 0, hover_lock: true };
        for _ in 0..60 {
            physics::step_flight(&mut pose, &mut flight, &stats, input, |_, _| false);
        }
        assert!((pose.pos[1] - 102.0).abs() < 0.8, "y={}", pose.pos[1]);
    }

    #[test]
    fn yaw_and_dock_snap_rotates_facing_correctly() {
        let blocks = mini_ship_blocks();
        let pose = VesselPose::at_block([10, 80, 20], 92.0);
        let (qt, origin, placements) = physics::compute_dock_placements(&pose, &blocks);
        assert_eq!(qt, 1);
        assert_eq!(origin, [10, 80, 20]);
        let helm = placements.iter().find(|p| p.block_id == vessel::ID_HELM).unwrap();
        assert_eq!(helm.properties.get("facing").map(String::as_str), Some("east"));
        assert_eq!(physics::rotate_facing_prop("west", 1), "north");
        assert_eq!(physics::shortest_angle_delta_deg(350.0, 10.0), 20.0);
    }

    // ---- OBB collision & raycast tests ----

    #[test]
    fn obb_transform_roundtrip() {
        let origin = [12.5, 90.0, -34.25];
        let p = [15.2, 91.5, -31.7];
        for yaw in [0.0f32, 37.5, 90.0, 180.0, 275.0] {
            let local = obb::world_to_local(p, origin, yaw);
            let back = obb::local_to_world(local, origin, yaw);
            for i in 0..3 {
                assert!((back[i] - p[i]).abs() < 1e-6, "yaw={yaw} axis={i}");
            }
        }
    }

    #[test]
    fn obb_carries_standing_player_forward_and_around_yaw() {
        let deck = vec![VesselBlock {
            local: [0, 0, 0],
            block_id: "minecraft:oak_planks".to_owned(),
            properties: BTreeMap::new(),
            be_nbt: None,
            shape_boxes: vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        }, VesselBlock {
            local: [2, 0, 0],
            block_id: "minecraft:oak_planks".to_owned(),
            properties: BTreeMap::new(),
            be_nbt: None,
            shape_boxes: vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        }];
        let prev_origin = [0.0, 100.0, 0.0];
        let now_origin = [1.0, 100.0, 2.0];
        let pose = VesselPose {
            pos: now_origin,
            prev_pos: prev_origin,
            yaw_deg: 90.0,
            prev_yaw_deg: 0.0,
            pitch_deg: 0.0,
            prev_pitch_deg: 0.0,
        };
        // Player standing on block (2, 0, 0) center -> (2.5, 101.0, 0.5)
        let res = obb::collide_entity_with_vessel(
            [2.5, 101.0, 0.5],
            [0.0, -0.08, 0.0],
            0.3,
            1.8,
            0.6,
            &pose,
            &deck,
        );
        assert!(res.on_ship_ground);
        assert!(res.touched);
        // After rotating +90 deg around (0.5, _, 0.5), local (2.5, 1, 0.5) maps to rel (0, 1, 2) -> world (1.5, 101, 4.5)
        let expected = obb::local_to_world([2.5, 1.0, 0.5], now_origin, 90.0);
        for i in 0..3 {
            assert!((res.position[i] - expected[i]).abs() < 1e-5, "axis {i}: got {:?} exp {:?}", res.position, expected);
        }
    }

    #[test]
    fn obb_resolves_vertical_floor_and_step_up() {
        let blocks = vec![VesselBlock {
            local: [0, 0, 0],
            block_id: "minecraft:oak_slab".to_owned(),
            properties: BTreeMap::new(),
            be_nbt: None,
            shape_boxes: vec![[0.0, 0.0, 0.0, 1.0, 0.5, 1.0]],
        }];
        let pose = VesselPose::at_block([0, 100, 0], 0.0);
        let res = obb::collide_entity_with_vessel([0.5, 100.2, 0.5], [0.0, -0.1, 0.0], 0.3, 1.8, 0.6, &pose, &blocks);
        assert!(res.on_ship_ground);
        assert!((res.position[1] - 100.5).abs() < 1e-6);
        assert!(res.velocity[1] >= 0.0);
    }

    #[test]
    fn raycast_vessel_hits_rotated_helm() {
        let blocks = vec![VesselBlock {
            local: [2, 0, 0],
            block_id: vessel::ID_HELM.to_owned(),
            properties: BTreeMap::new(),
            be_nbt: None,
            shape_boxes: vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        }];
        let pose = VesselPose::at_block([10, 100, 10], 90.0);
        let helm_world = obb::local_to_world([2.5, 0.5, 0.5], pose.pos, 90.0);
        let eye = [helm_world[0], helm_world[1] + 2.5, helm_world[2]];
        let hit = obb::raycast_vessel(eye, [0.0, -1.0, 0.0], 6.0, &pose, &blocks).unwrap();
        assert_eq!(hit.block_id, vessel::ID_HELM);
        assert_eq!(hit.local_pos, [2, 0, 0]);
        assert!((hit.distance - 2.0).abs() < 1e-5);
    }

    // ---- persistence codec tests ----

    #[test]
    fn vessel_record_binary_codec_and_append_log_roundtrip() {
        let blocks = mini_ship_blocks();
        let pose = VesselPose::at_block([12, 110, -45], 135.0);
        let mut flight = FlightState::new(110.0, 1);
        flight.fuel_ticks = 1234;
        flight.energy_fe = 42_000;
        let rec = VesselRecord::new(
            "ship_alpha1".to_owned(),
            "HMS Horizon".to_owned(),
            "00000000-0000-0000-0000-000000000001".to_owned(),
            "Dawnforger".to_owned(),
            "minecraft:overworld".to_owned(),
            [12, 110, -45],
            pose,
            flight,
            true,
            blocks,
        );

        let encoded = rec.encode().unwrap();
        let decoded = VesselRecord::decode(&encoded).unwrap();
        assert_eq!(decoded, rec);

        // Full disk round-trip through AppendLog
        let dir = temp_dir("vessel_disk");
        let path = append_store::safe_store_path(&dir, &rec.id, "bin").unwrap();
        let (mut log, _) = AppendLog::open_and_read(path.clone()).unwrap();
        log.append_snapshot(&encoded).unwrap();

        let (_log2, frames) = AppendLog::open_and_read(path).unwrap();
        let disk_rec = VesselRecord::decode(frames.last().unwrap()).unwrap();
        assert_eq!(disk_rec.name, "HMS Horizon");
        assert_eq!(disk_rec.flight.energy_fe, 42_000);
        assert_eq!(disk_rec.blocks.len(), rec.blocks.len());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn vessel_record_rejects_corrupt_bytes() {
        assert!(VesselRecord::decode(b"BAD!").is_err());
        assert!(VesselRecord::decode(b"SHP1\x99\x00").is_err());
    }

    #[test]
    fn vessel_2048_block_codec_scale_roundtrip() {
        let blocks: Vec<VesselBlock> = (0..2048)
            .map(|i| VesselBlock {
                local: [i % 16, (i / 256) % 8, (i / 16) % 16],
                block_id: if i == 0 {
                    vessel::ID_HELM.to_owned()
                } else {
                    "minecraft:oak_planks".to_owned()
                },
                properties: BTreeMap::new(),
                be_nbt: None,
                shape_boxes: vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
            })
            .collect();
        let rec = VesselRecord::new(
            "bigship".to_owned(),
            "Leviathan".to_owned(),
            "u".to_owned(),
            "Dawn".to_owned(),
            "minecraft:overworld".to_owned(),
            [0, 100, 0],
            VesselPose::at_block([0, 100, 0], 0.0),
            FlightState::new(100.0, 0),
            true,
            blocks,
        );
        let enc = rec.encode().unwrap();
        // Verify palette compression keeps 2048 blocks well under 256 KB.
        assert!(enc.len() < 256_000, "encoded size {} too large", enc.len());
        let dec = VesselRecord::decode(&enc).unwrap();
        assert_eq!(dec.blocks.len(), 2048);
        assert_eq!(dec.stats.block_count, 2048);
    }

    // ---- expanded physics, OBB & dock edge-case tests ----

    #[test]
    fn overweight_ship_sinks_gently_without_crashing() {
        let blocks = vec![
            VesselBlock {
                local: [0, 0, 0],
                block_id: vessel::ID_HELM.to_owned(),
                properties: BTreeMap::new(),
                be_nbt: None,
                shape_boxes: vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
            },
            VesselBlock {
                local: [1, 0, 0],
                block_id: "minecraft:iron_block".to_owned(),
                properties: BTreeMap::new(),
                be_nbt: None,
                shape_boxes: vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
            },
        ];
        let stats = vessel::compute_stats(&blocks);
        let mut pose = VesselPose::at_block([0, 100, 0], 0.0);
        let mut flight = FlightState::new(100.0, 0);
        let input = PilotInput { throttle: 0, yaw: 0, climb: 0, hover_lock: true };
        for _ in 0..20 {
            physics::step_flight(&mut pose, &mut flight, &stats, input, |_, _| false);
        }
        assert!(pose.pos[1] < 100.0, "expected gentle sink, got y={}", pose.pos[1]);
        assert!(pose.pos[1] > 90.0, "sink should be gentle, got y={}", pose.pos[1]);
    }

    #[test]
    fn reverse_throttle_moves_negative_z() {
        let blocks = mini_ship_blocks();
        let stats = vessel::compute_stats(&blocks);
        let mut pose = VesselPose::at_block([0, 100, 0], 0.0);
        let mut flight = FlightState::new(100.0, stats.thruster_count);
        flight.fuel_ticks = 200;
        let input = PilotInput { throttle: -1, yaw: 0, climb: 0, hover_lock: true };
        for _ in 0..20 {
            physics::step_flight(&mut pose, &mut flight, &stats, input, |_, _| false);
        }
        assert!(pose.pos[2] < -0.2, "expected -Z reverse movement, got {:?}", pose.pos);
    }

    #[test]
    fn unpowered_propeller_uses_40pct_cruise_while_thruster_needs_fe() {
        let blocks = mini_ship_blocks();
        let stats = vessel::compute_stats(&blocks);
        let input = PilotInput { throttle: 1, yaw: 0, climb: 0, hover_lock: true };

        let mut p_dry = VesselPose::at_block([0, 100, 0], 0.0);
        let mut f_dry = FlightState::new(100.0, stats.thruster_count);
        physics::step_flight(&mut p_dry, &mut f_dry, &stats, input, |_, _| false);

        let mut p_wet = VesselPose::at_block([0, 100, 0], 0.0);
        let mut f_wet = FlightState::new(100.0, stats.thruster_count);
        f_wet.fuel_ticks = 100;
        f_wet.energy_fe = 5000;
        physics::step_flight(&mut p_wet, &mut f_wet, &stats, input, |_, _| false);

        assert!(p_dry.pos[2] > 0.0, "propeller should still offer emergency cruise");
        assert!(p_wet.pos[2] > p_dry.pos[2] * 3.0, "powered thrust must greatly exceed unpowered cruise");
    }

    #[test]
    fn pose_lerp_wraps_shortest_yaw_across_zero() {
        let pose = VesselPose {
            pos: [0.0, 100.0, 0.0],
            prev_pos: [0.0, 100.0, 0.0],
            yaw_deg: 10.0,
            prev_yaw_deg: 350.0,
            pitch_deg: 2.0,
            prev_pitch_deg: 0.0,
        };
        let (_p, yaw, pitch) = pose.lerp(0.5);
        assert!((yaw - 360.0).abs() < 1e-4 || yaw.abs() < 1e-4, "got yaw={yaw}");
        assert!((pitch - 1.0).abs() < 1e-4);
    }

    #[test]
    fn raycast_vessel_miss_returns_none() {
        let blocks = mini_ship_blocks();
        let pose = VesselPose::at_block([0, 100, 0], 0.0);
        assert!(obb::raycast_vessel([50.0, 120.0, 50.0], [0.0, 1.0, 0.0], 6.0, &pose, &blocks).is_none());
    }

    #[test]
    fn entity_off_deck_edge_falls_freely() {
        let deck = vec![VesselBlock {
            local: [0, 0, 0],
            block_id: "minecraft:oak_planks".to_owned(),
            properties: BTreeMap::new(),
            be_nbt: None,
            shape_boxes: vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        }];
        let pose = VesselPose::at_block([0, 100, 0], 0.0);
        let res = obb::collide_entity_with_vessel([5.0, 101.0, 5.0], [0.0, -0.2, 0.0], 0.3, 1.8, 0.6, &pose, &deck);
        assert!(!res.on_ship_ground);
        assert!(!res.touched);
        assert_eq!(res.velocity[1], -0.2);
    }

    #[test]
    fn horizontal_wall_push_prevents_cabin_clipping() {
        let wall = vec![VesselBlock {
            local: [1, 1, 0],
            block_id: "minecraft:oak_planks".to_owned(),
            properties: BTreeMap::new(),
            be_nbt: None,
            shape_boxes: vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        }];
        let pose = VesselPose::at_block([0, 100, 0], 0.0);
        // Player slightly penetrating into the -X face of wall at x=1.0
        let res = obb::collide_entity_with_vessel([0.85, 100.0, 0.5], [0.1, 0.0, 0.0], 0.3, 1.8, 0.6, &pose, &wall);
        assert!(res.touched);
        assert!(res.position[0] <= 0.701, "expected push out of wall, got x={}", res.position[0]);
    }

    #[test]
    fn obb_carries_standing_player_at_270_deg_yaw() {
        let deck = vec![VesselBlock {
            local: [0, 0, 2],
            block_id: "minecraft:oak_planks".to_owned(),
            properties: BTreeMap::new(),
            be_nbt: None,
            shape_boxes: vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        }];
        let pose = VesselPose {
            pos: [0.0, 100.0, 0.0],
            prev_pos: [0.0, 100.0, 0.0],
            yaw_deg: 270.0,
            prev_yaw_deg: 180.0,
            pitch_deg: 0.0,
            prev_pitch_deg: 0.0,
        };
        let start = obb::local_to_world([0.5, 1.0, 2.5], pose.prev_pos, 180.0);
        let expected = obb::local_to_world([0.5, 1.0, 2.5], pose.pos, 270.0);
        let res = obb::collide_entity_with_vessel(start, [0.0, -0.05, 0.0], 0.3, 1.8, 0.6, &pose, &deck);
        assert!(res.on_ship_ground);
        for i in 0..3 {
            assert!((res.position[i] - expected[i]).abs() < 1e-5, "axis {i}");
        }
    }

    #[test]
    fn dock_replaceability_rules_protect_solid_builds() {
        for repl in ["minecraft:air", "minecraft:short_grass", "minecraft:water", "minecraft:snow"] {
            assert!(vessel::is_replaceable_for_dock(repl), "expected replaceable: {repl}");
        }
        for solid in ["minecraft:stone", "minecraft:oak_planks", "minecraft:chest", "skycraft:ship_helm"] {
            assert!(!vessel::is_replaceable_for_dock(solid), "must protect: {solid}");
        }
    }

    #[test]
    fn dock_facing_rotates_all_four_quarter_turns() {
        assert_eq!(physics::rotate_facing_prop("south", 0), "south");
        assert_eq!(physics::rotate_facing_prop("south", 1), "west");
        assert_eq!(physics::rotate_facing_prop("south", 2), "north");
        assert_eq!(physics::rotate_facing_prop("south", 3), "east");
        assert_eq!(physics::rotate_local_xz([2, 3, 1], 4), [2, 3, 1]);
    }

    // --- Slice 2: Working Spaceship Formula tests ---

    fn vblk(local: [i32; 3], id: &str, facing: Option<&str>) -> VesselBlock {
        let mut properties = BTreeMap::new();
        if let Some(f) = facing {
            properties.insert("facing".to_owned(), f.to_owned());
        }
        VesselBlock {
            local,
            block_id: id.to_owned(),
            properties,
            be_nbt: None,
            shape_boxes: vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        }
    }

    /// Compact rocket/spaceship with ZERO balloons: downward thrusters + forward thruster + capacitor + gyro.
    fn rocket_ship_blocks() -> Vec<VesselBlock> {
        vec![
            vblk([0, 0, 0], vessel::ID_HELM, Some("north")),
            vblk([0, -1, 0], "minecraft:oak_planks", None),
            vblk([0, -1, -1], vessel::ID_THRUSTER, Some("down")),
            vblk([0, -1, 1], vessel::ID_THRUSTER, Some("down")),
            vblk([-1, 0, 0], vessel::ID_CAPACITOR, None),
            vblk([1, 0, 0], vessel::ID_GYRO, None),
            vblk([0, 0, -1], vessel::ID_THRUSTER, Some("south")),
        ]
    }

    /// Builds a hollow 3x3x3 enclosed cabin around the helm at `[0, 0, 0]` (interior air at `[0, 1, 0]`).
    fn enclosed_cabin_blocks(omit_roof: bool) -> Vec<VesselBlock> {
        let mut blocks = Vec::new();
        for x in -1..=1 {
            for y in 0..=2 {
                for z in -1..=1 {
                    let is_interior = x == 0 && y == 1 && z == 0;
                    if is_interior {
                        continue;
                    }
                    if omit_roof && x == 0 && y == 2 && z == 0 {
                        continue;
                    }
                    let id = if x == 0 && y == 0 && z == 0 {
                        vessel::ID_HELM
                    } else if y == 1 && x == 1 && z == 0 {
                        "minecraft:glass"
                    } else {
                        "minecraft:oak_planks"
                    };
                    blocks.push(vblk([x, y, z], id, None));
                }
            }
        }
        blocks
    }

    #[test]
    fn atmosphere_density_curve_and_regimes() {
        assert_eq!(vessel::atmosphere_density(64.0), 1.0);
        assert_eq!(vessel::atmosphere_density(vessel::ATMO_FULL_Y), 1.0);
        let mid = vessel::atmosphere_density(220.0);
        assert!((mid - 0.5).abs() < 1e-6, "expected 0.5 at Y=220, got {mid}");
        assert_eq!(vessel::atmosphere_density(vessel::KARMAN_Y), 0.0);
        assert_eq!(vessel::atmosphere_density(360.0), 0.0);

        assert_eq!(vessel::flight_regime(80.0), vessel::FlightRegime::Atmosphere);
        assert_eq!(vessel::flight_regime(220.0), vessel::FlightRegime::Stratosphere);
        assert_eq!(vessel::flight_regime(300.0), vessel::FlightRegime::Space);
    }

    #[test]
    fn zero_balloon_spaceship_passes_twr_and_reaches_space() {
        let blocks = rocket_ship_blocks();
        let stats = vessel::compute_stats(&blocks);
        assert_eq!(stats.balloon_count, 0);
        assert_eq!(stats.vertical_thruster_count, 2);
        assert_eq!(stats.capacitor_count, 1);
        assert_eq!(stats.gyro_count, 1);
        assert!(stats.vertical_twr > 1.0, "expected TWR > 1, got {}", stats.vertical_twr);
        assert!(stats.can_fly());
        assert!(stats.is_space_capable());
        assert_eq!(stats.balloons_needed(), 0);
        assert!(stats.readiness_summary().contains("Spaceship Ready"));
        assert_eq!(
            stats.energy_capacity_fe,
            3 * vessel::THRUSTER_FE + vessel::CAPACITOR_FE
        );

        let mut pose = VesselPose::at_block([0, 80, 0], 0.0);
        let mut flight = FlightState::from_stats(80.0, &stats);
        flight.energy_fe = flight.energy_capacity_fe;
        let climb_input = PilotInput {
            throttle: 0,
            yaw: 0,
            climb: 1,
            hover_lock: true,
        };
        let start_fe = flight.energy_fe;
        for _ in 0..600 {
            physics::step_flight(&mut pose, &mut flight, &stats, climb_input, |_, _| false);
        }
        assert!(pose.pos[1] > 290.0, "spaceship should climb past Karman line, got Y={}", pose.pos[1]);
        assert_eq!(vessel::flight_regime(pose.pos[1]), vessel::FlightRegime::Space);
        assert!(flight.energy_fe < start_fe, "rocket ascent must consume FE");
    }

    #[test]
    fn pure_balloon_airship_plateaus_below_space() {
        let blocks = mini_ship_blocks();
        let stats = vessel::compute_stats(&blocks);
        assert!(stats.lift_capacity >= stats.mass);
        assert_eq!(stats.vertical_thruster_count, 0);
        assert!(!stats.is_space_capable());

        let mut pose = VesselPose::at_block([0, 80, 0], 0.0);
        let mut flight = FlightState::from_stats(80.0, &stats);
        flight.fuel_ticks = 5000;
        let climb_input = PilotInput {
            throttle: 0,
            yaw: 0,
            climb: 1,
            hover_lock: true,
        };
        for _ in 0..1000 {
            physics::step_flight(&mut pose, &mut flight, &stats, climb_input, |_, _| false);
        }
        assert!(pose.pos[1] > 140.0, "balloon ship should climb through atmosphere, got Y={}", pose.pos[1]);
        assert!(pose.pos[1] < vessel::KARMAN_Y, "balloon ship must not reach space, got Y={}", pose.pos[1]);
    }

    #[test]
    fn propellers_produce_zero_thrust_in_space() {
        let blocks = vec![
            vblk([0, 0, 0], vessel::ID_HELM, Some("north")),
            vblk([0, 0, -1], vessel::ID_PROPELLER, Some("south")),
        ];
        let stats = vessel::compute_stats(&blocks);
        let mut pose = VesselPose::at_block([0, 300, 0], 0.0);
        let mut flight = FlightState::from_stats(300.0, &stats);
        flight.fuel_ticks = 1000;
        let input = PilotInput {
            throttle: 1,
            yaw: 0,
            climb: 0,
            hover_lock: true,
        };
        let rep = physics::step_flight(&mut pose, &mut flight, &stats, input, |_, _| false);
        assert_eq!(rep.fuel_consumed, 0);
        assert_eq!(flight.vel[2], 0.0);
        assert_eq!(pose.pos[2], 0.0);
    }

    #[test]
    fn thruster_and_gyro_work_at_full_authority_in_space() {
        let blocks = rocket_ship_blocks();
        let stats = vessel::compute_stats(&blocks);
        let mut pose = VesselPose::at_block([0, 300, 0], 0.0);
        let mut flight = FlightState::from_stats(300.0, &stats);
        flight.energy_fe = 100_000;
        let input = PilotInput {
            throttle: 1,
            yaw: 1,
            climb: 0,
            hover_lock: true,
        };
        for _ in 0..30 {
            physics::step_flight(&mut pose, &mut flight, &stats, input, |_, _| false);
        }
        assert!(flight.horizontal_speed() > 0.15, "thruster should accelerate in space");
        assert!(pose.yaw_deg > 10.0, "RCS gyro should turn spaceship in vacuum, got {}", pose.yaw_deg);
    }

    #[test]
    fn space_has_lower_drag_and_higher_glide_than_atmosphere() {
        let blocks = rocket_ship_blocks();
        let stats = vessel::compute_stats(&blocks);
        let coast = PilotInput {
            throttle: 0,
            yaw: 0,
            climb: 0,
            hover_lock: true,
        };

        let mut p_air = VesselPose::at_block([0, 80, 0], 0.0);
        let mut f_air = FlightState::from_stats(80.0, &stats);
        f_air.energy_fe = 100_000;
        f_air.vel = [0.0, 0.0, 0.6];

        let mut p_space = VesselPose::at_block([0, 310, 0], 0.0);
        let mut f_space = FlightState::from_stats(310.0, &stats);
        f_space.energy_fe = 100_000;
        f_space.vel = [0.0, 0.0, 0.6];

        for _ in 0..20 {
            physics::step_flight(&mut p_air, &mut f_air, &stats, coast, |_, _| false);
            physics::step_flight(&mut p_space, &mut f_space, &stats, coast, |_, _| false);
        }
        assert!(
            f_space.vel[2] > f_air.vel[2] * 3.0,
            "space should glide much farther than atmosphere (air={}, space={})",
            f_air.vel[2],
            f_space.vel[2]
        );
    }

    #[test]
    fn pressurized_cabin_flood_fill_detects_sealed_and_breached_hulls() {
        let sealed = enclosed_cabin_blocks(false);
        let s_stats = vessel::compute_stats(&sealed);
        assert!(s_stats.cabin_sealed, "fully enclosed cabin with glass window must be SEALED");

        let breached = enclosed_cabin_blocks(true);
        let b_stats = vessel::compute_stats(&breached);
        assert!(!b_stats.cabin_sealed, "cabin missing one roof block must be OPEN");

        let open_deck = rocket_ship_blocks();
        let o_stats = vessel::compute_stats(&open_deck);
        assert!(!o_stats.cabin_sealed, "open deck rocket must be OPEN");
    }

    #[test]
    fn vessel_record_preserves_be_nbt_and_spaceship_stats_roundtrip() {
        let mut blocks = rocket_ship_blocks();
        let mut chest = vblk([0, 1, 0], "minecraft:chest", Some("north"));
        chest.be_nbt = Some(b"{Items:[{Slot:0b,id:\"minecraft:diamond\",count:4}]}".to_vec());
        blocks.push(chest);

        let rec = VesselRecord::new(
            "star-01".to_owned(),
            "Dawnforger's Starship".to_owned(),
            "u".to_owned(),
            "Dawnforger".to_owned(),
            "minecraft:overworld".to_owned(),
            [0, 300, 0],
            VesselPose::at_block([0, 300, 0], 90.0),
            FlightState::new(300.0, 3),
            true,
            blocks,
        );
        let encoded = rec.encode().unwrap();
        let decoded = VesselRecord::decode(&encoded).unwrap();
        assert_eq!(decoded.stats.capacitor_count, 1);
        assert_eq!(decoded.stats.gyro_count, 1);
        assert_eq!(decoded.stats.vertical_thruster_count, 2);
        let chest_dec = decoded
            .blocks
            .iter()
            .find(|b| b.block_id == "minecraft:chest")
            .unwrap();
        assert_eq!(
            chest_dec.be_nbt.as_deref(),
            Some(&b"{Items:[{Slot:0b,id:\"minecraft:diamond\",count:4}]}"[..])
        );
    }

    #[test]
    fn mid_flight_raycast_hits_rotated_helm_and_capacitor() {
        let blocks = rocket_ship_blocks();
        let pose = VesselPose::at_block([20, 290, -10], 90.0);

        // Aim straight down onto the helm center (unobstructed from above).
        let helm_world = obb::local_to_world([0.5, 0.5, 0.5], pose.pos, pose.yaw_deg);
        let eye = [helm_world[0], helm_world[1] + 2.5, helm_world[2]];
        let hit = obb::raycast_vessel(eye, [0.0, -1.0, 0.0], 6.0, &pose, &blocks).unwrap();
        assert_eq!(hit.block_id, vessel::ID_HELM);
        assert_eq!(hit.local_pos, [0, 0, 0]);

        // Aim straight down onto the capacitor block `[-1, 0, 0]`.
        let cap_world = obb::local_to_world([-0.5, 0.5, 0.5], pose.pos, pose.yaw_deg);
        let eye_cap = [cap_world[0], cap_world[1] + 2.5, cap_world[2]];
        let hit_cap = obb::raycast_vessel(eye_cap, [0.0, -1.0, 0.0], 6.0, &pose, &blocks).unwrap();
        assert_eq!(hit_cap.block_id, vessel::ID_CAPACITOR);
        assert_eq!(hit_cap.local_pos, [-1, 0, 0]);
    }

    #[test]
    fn rocket_without_fe_sinks_gently_in_atmosphere() {
        let blocks = rocket_ship_blocks();
        let stats = vessel::compute_stats(&blocks);
        let mut pose = VesselPose::at_block([0, 100, 0], 0.0);
        let mut flight = FlightState::from_stats(100.0, &stats);
        flight.energy_fe = 0; // Empty battery!
        let hover = PilotInput {
            throttle: 0,
            yaw: 0,
            climb: 0,
            hover_lock: true,
        };
        for _ in 0..40 {
            physics::step_flight(&mut pose, &mut flight, &stats, hover, |_, _| false);
        }
        assert!(pose.pos[1] < 100.0, "dry rocket should sink in atmosphere");
        assert!(pose.pos[1] > 85.0, "sink should be gentle and survivable, got Y={}", pose.pos[1]);
    }

    #[test]
    fn capacitor_energy_cap_adds_to_thruster_buffer() {
        let blocks = vec![
            vblk([0, 0, 0], vessel::ID_HELM, Some("north")),
            vblk([1, 0, 0], vessel::ID_THRUSTER, Some("down")),
            vblk([2, 0, 0], vessel::ID_CAPACITOR, None),
            vblk([3, 0, 0], vessel::ID_CAPACITOR, None),
        ];
        let stats = vessel::compute_stats(&blocks);
        let flight = FlightState::from_stats(80.0, &stats);
        assert_eq!(
            flight.energy_capacity_fe,
            vessel::THRUSTER_FE + 2 * vessel::CAPACITOR_FE
        );
    }

    #[test]
    fn non_downward_thruster_does_not_provide_vtol_lift() {
        let blocks = vec![
            vblk([0, 0, 0], vessel::ID_HELM, Some("north")),
            vblk([0, 0, -1], vessel::ID_THRUSTER, Some("north")),
            vblk([0, 0, 1], vessel::ID_THRUSTER, Some("up")),
        ];
        let stats = vessel::compute_stats(&blocks);
        assert_eq!(stats.vertical_thruster_count, 0);
        assert_eq!(stats.vertical_thrust, 0.0);
        assert!(!stats.is_space_capable());
        assert!(!stats.can_fly());
    }

    #[test]
    fn buried_helm_is_not_reported_sealed() {
        let mut blocks = vec![vblk([0, 0, 0], vessel::ID_HELM, None)];
        for d in [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]] {
            blocks.push(vblk(d, "minecraft:oak_planks", None));
        }
        let stats = vessel::compute_stats(&blocks);
        assert!(!stats.cabin_sealed, "helm sealed inside solid blocks has no cabin air");
    }

    #[test]
    fn space_hover_lock_damps_vertical_velocity_to_zero() {
        let blocks = rocket_ship_blocks();
        let stats = vessel::compute_stats(&blocks);
        let mut pose = VesselPose::at_block([0, 310, 0], 0.0);
        let mut flight = FlightState::from_stats(310.0, &stats);
        flight.energy_fe = 100_000;
        flight.vel = [0.0, 0.4, 0.0];
        let hold = PilotInput {
            throttle: 0,
            yaw: 0,
            climb: 0,
            hover_lock: true,
        };
        for _ in 0..40 {
            physics::step_flight(&mut pose, &mut flight, &stats, hold, |_, _| false);
        }
        assert!(flight.vel[1].abs() < 0.01, "expected vertical damping in space, got {}", flight.vel[1]);
    }

    // --- Slice 3: Tiered FE Thrusters & Signal Links tests ---

    #[test]
    fn tiered_thrusters_scale_capacity_thrust_and_tier() {
        let t1 = vessel::compute_stats(&[
            vblk([0, 0, 0], vessel::ID_HELM, Some("north")),
            vblk([0, 0, -1], vessel::ID_THRUSTER, Some("south")),
        ]);
        let t2 = vessel::compute_stats(&[
            vblk([0, 0, 0], vessel::ID_HELM, Some("north")),
            vblk([0, 0, -1], vessel::ID_ION_THRUSTER, Some("south")),
        ]);
        let t3 = vessel::compute_stats(&[
            vblk([0, 0, 0], vessel::ID_HELM, Some("north")),
            vblk([0, 0, -1], vessel::ID_PLASMA_THRUSTER, Some("south")),
        ]);

        assert_eq!(t1.max_thruster_tier, 1);
        assert_eq!(t2.max_thruster_tier, 2);
        assert_eq!(t3.max_thruster_tier, 3);
        assert!(t1.energy_capacity_fe < t2.energy_capacity_fe);
        assert!(t2.energy_capacity_fe < t3.energy_capacity_fe);
        assert_eq!(t3.energy_capacity_fe, 1_000_000);
        assert!(t1.vacuum_thrust < t2.vacuum_thrust);
        assert!(t2.vacuum_thrust < t3.vacuum_thrust);
    }

    #[test]
    fn ion_thruster_is_more_fe_efficient_than_aether_thruster_in_space() {
        let aether = vec![
            vblk([0, 0, 0], vessel::ID_HELM, Some("north")),
            vblk([0, 0, -1], vessel::ID_THRUSTER, Some("south")),
        ];
        let ion = vec![
            vblk([0, 0, 0], vessel::ID_HELM, Some("north")),
            vblk([0, 0, -1], vessel::ID_ION_THRUSTER, Some("south")),
        ];
        let s_a = vessel::compute_stats(&aether);
        let s_i = vessel::compute_stats(&ion);

        let mut p_a = VesselPose::at_block([0, 310, 0], 0.0);
        let mut f_a = FlightState::from_stats(310.0, &s_a);
        f_a.energy_fe = 50_000;
        let mut p_i = VesselPose::at_block([0, 310, 0], 0.0);
        let mut f_i = FlightState::from_stats(310.0, &s_i);
        f_i.energy_fe = 50_000;

        let burn = PilotInput { throttle: 1, yaw: 0, climb: 0, hover_lock: true };
        for _ in 0..40 {
            physics::step_flight(&mut p_a, &mut f_a, &s_a, burn, |_, _| false);
            physics::step_flight(&mut p_i, &mut f_i, &s_i, burn, |_, _| false);
        }
        let fe_a = 50_000 - f_a.energy_fe;
        let fe_i = 50_000 - f_i.energy_fe;
        assert!(fe_i < fe_a, "ion should consume less FE/tick than tier 1 (ion={fe_i}, aether={fe_a})");
        assert!(p_i.pos[2] > p_a.pos[2], "ion should travel farther in space");
    }

    #[test]
    fn vessel_record_v2_roundtrips_signal_links() {
        let mut rec = VesselRecord::new(
            "link-ship".to_owned(),
            "Lumen Cruiser".to_owned(),
            "u".to_owned(),
            "Dawnforger".to_owned(),
            "minecraft:overworld".to_owned(),
            [0, 120, 0],
            VesselPose::at_block([0, 120, 0], 0.0),
            FlightState::new(120.0, 1),
            true,
            rocket_ship_blocks(),
        );
        rec.signal_links.push(vessel::SignalLinkEntry {
            slot: 2,
            target_world: [10, 122, -5],
            target_face: [0, 1, 0],
            local_pos: Some([1, 2, -1]),
            block_id: "lumenlance:emitter".to_owned(),
            label: "Emitter".to_owned(),
            key: "key.keyboard.r".to_owned(),
            mode: vessel::SignalMode::Toggle,
            active: true,
        });
        let encoded = rec.encode().unwrap();
        let decoded = VesselRecord::decode(&encoded).unwrap();
        assert_eq!(decoded.signal_links, rec.signal_links);
    }

    #[test]
    fn signal_pulse_block_is_uncapturable_and_replaceable_for_dock() {
        assert!(vessel::is_uncapturable(vessel::ID_SIGNAL_PULSE));
        assert!(vessel::is_replaceable_for_dock(vessel::ID_SIGNAL_PULSE));
    }

    // --- Thruster Ramp Control tests ---

    #[test]
    fn ramp_rate_1pct_spools_smoothly_over_one_second() {
        let blocks = rocket_ship_blocks();
        let stats = vessel::compute_stats(&blocks);
        let mut pose = VesselPose::at_block([0, 310, 0], 0.0);
        let mut flight = FlightState::from_stats(310.0, &stats);
        flight.energy_fe = 500_000;
        flight.set_ramp_rate(1); // 1%/sec -> 0.01 after 20 ticks!

        let burn = PilotInput { throttle: 1, yaw: 0, climb: 0, hover_lock: true };
        for _ in 0..20 {
            physics::step_flight(&mut pose, &mut flight, &stats, burn, |_, _| false);
        }
        assert!(
            (flight.thrust_output - 0.01).abs() < 1e-6,
            "expected 1% spool after 1s at 1%/s, got {}",
            flight.thrust_output
        );
    }

    #[test]
    fn ramp_rate_25pct_reaches_half_in_two_seconds_and_100_is_instant() {
        let blocks = rocket_ship_blocks();
        let stats = vessel::compute_stats(&blocks);
        let burn = PilotInput { throttle: 1, yaw: 0, climb: 0, hover_lock: true };

        let mut p_slow = VesselPose::at_block([0, 310, 0], 0.0);
        let mut f_slow = FlightState::from_stats(310.0, &stats);
        f_slow.energy_fe = 500_000;
        f_slow.set_ramp_rate(25);
        for _ in 0..40 {
            physics::step_flight(&mut p_slow, &mut f_slow, &stats, burn, |_, _| false);
        }
        assert!(
            (f_slow.thrust_output - 0.50).abs() < 1e-6,
            "expected 50% spool after 2s at 25%/s, got {}",
            f_slow.thrust_output
        );

        let mut p_full = VesselPose::at_block([0, 310, 0], 0.0);
        let mut f_full = FlightState::from_stats(310.0, &stats);
        f_full.energy_fe = 500_000;
        f_full.set_ramp_rate(100);
        physics::step_flight(&mut p_full, &mut f_full, &stats, burn, |_, _| false);
        assert_eq!(f_full.thrust_output, 1.0, "100% ramp setting must snap full on instantly");
    }

    #[test]
    fn slower_ramp_burns_less_fe_during_spool_up_and_fades_down_cleanly() {
        let blocks = rocket_ship_blocks();
        let stats = vessel::compute_stats(&blocks);
        let burn = PilotInput { throttle: 1, yaw: 0, climb: 0, hover_lock: true };
        let idle = PilotInput { throttle: 0, yaw: 0, climb: 0, hover_lock: true };

        let mut p_ramp = VesselPose::at_block([0, 310, 0], 0.0);
        let mut f_ramp = FlightState::from_stats(310.0, &stats);
        f_ramp.energy_fe = 50_000;
        f_ramp.set_ramp_rate(20);

        let mut p_inst = VesselPose::at_block([0, 310, 0], 0.0);
        let mut f_inst = FlightState::from_stats(310.0, &stats);
        f_inst.energy_fe = 50_000;
        f_inst.set_ramp_rate(100);

        for _ in 0..20 {
            physics::step_flight(&mut p_ramp, &mut f_ramp, &stats, burn, |_, _| false);
            physics::step_flight(&mut p_inst, &mut f_inst, &stats, burn, |_, _| false);
        }
        assert!(f_ramp.energy_fe > f_inst.energy_fe, "ramped start should burn less FE during spool-up");

        for _ in 0..20 {
            physics::step_flight(&mut p_ramp, &mut f_ramp, &stats, idle, |_, _| false);
        }
        assert_eq!(f_ramp.thrust_output, 0.0, "spool must decay cleanly to 0 when throttle released");
    }

    #[test]
    fn vessel_record_v3_roundtrips_ramp_and_spool_state() {
        let mut flight = FlightState::new(300.0, 2);
        flight.set_ramp_rate(12);
        flight.thrust_output = 0.42;
        flight.vertical_output = 0.78;
        let rec = VesselRecord::new(
            "ramp-01".to_owned(),
            "Spool Cruiser".to_owned(),
            "u".to_owned(),
            "Dawnforger".to_owned(),
            "minecraft:overworld".to_owned(),
            [0, 300, 0],
            VesselPose::at_block([0, 300, 0], 0.0),
            flight,
            true,
            rocket_ship_blocks(),
        );
        let encoded = rec.encode().unwrap();
        let decoded = VesselRecord::decode(&encoded).unwrap();
        assert_eq!(decoded.flight.ramp_rate_pct_per_sec, 12);
        assert!((decoded.flight.thrust_output - 0.42).abs() < 1e-9);
        assert!((decoded.flight.vertical_output - 0.78).abs() < 1e-9);
    }

    #[test]
    fn directional_block_classification_matches_blockstates() {
        use vessel::FacingKind;
        assert_eq!(vessel::directional_block_kind(vessel::ID_HELM), Some(FacingKind::Horizontal));
        assert_eq!(vessel::directional_block_kind(vessel::ID_BOILER), Some(FacingKind::Horizontal));
        assert_eq!(vessel::directional_block_kind(vessel::ID_PROPELLER), Some(FacingKind::SixWay));
        assert_eq!(vessel::directional_block_kind(vessel::ID_THRUSTER), Some(FacingKind::SixWay));
        assert_eq!(vessel::directional_block_kind(vessel::ID_ION_THRUSTER), Some(FacingKind::SixWay));
        assert_eq!(vessel::directional_block_kind(vessel::ID_PLASMA_THRUSTER), Some(FacingKind::SixWay));
        assert_eq!(vessel::directional_block_kind(vessel::ID_BALLOON), None);
        assert_eq!(vessel::directional_block_kind(vessel::ID_CAPACITOR), None);
        assert_eq!(vessel::directional_block_kind(vessel::ID_GYRO), None);
        assert_eq!(vessel::directional_block_kind("minecraft:oak_planks"), None);
    }

    #[test]
    fn placement_facing_detects_yaw_and_pitch_correctly() {
        // Horizontal: faces toward placing player (opposite of look direction).
        assert_eq!(vessel::horizontal_facing_from_yaw(0.0), "north");
        assert_eq!(vessel::horizontal_facing_from_yaw(90.0), "east");
        assert_eq!(vessel::horizontal_facing_from_yaw(180.0), "south");
        assert_eq!(vessel::horizontal_facing_from_yaw(-90.0), "west");
        assert_eq!(vessel::horizontal_facing_from_yaw(270.0), "west");
        assert_eq!(vessel::horizontal_facing_from_yaw(f32::NAN), "north");

        // 6-way look: steep down (+pitch) -> faces up; steep up (-pitch) -> faces down.
        assert_eq!(vessel::six_way_facing_from_look(0.0, 60.0), "up");
        assert_eq!(vessel::six_way_facing_from_look(90.0, -60.0), "down");
        assert_eq!(vessel::six_way_facing_from_look(180.0, 10.0), "south");
    }

    #[test]
    fn wrench_rotation_cycles_4way_and_6way_forward_and_reverse() {
        use vessel::FacingKind;
        let mut dir = "north";
        let mut seq4 = Vec::new();
        for _ in 0..4 {
            dir = vessel::next_wrench_facing(dir, FacingKind::Horizontal, false);
            seq4.push(dir);
        }
        assert_eq!(seq4, ["east", "south", "west", "north"]);
        assert_eq!(vessel::next_wrench_facing("north", FacingKind::Horizontal, true), "west");

        let mut dir6 = "north";
        let mut seq6 = Vec::new();
        for _ in 0..6 {
            dir6 = vessel::next_wrench_facing(dir6, FacingKind::SixWay, false);
            seq6.push(dir6);
        }
        assert_eq!(seq6, ["east", "south", "west", "up", "down", "north"]);
        assert_eq!(vessel::next_wrench_facing("north", FacingKind::SixWay, true), "down");
        assert_eq!(vessel::next_wrench_facing("down", FacingKind::SixWay, true), "up");
    }

    #[test]
    fn vtol_hover_lock_does_not_sink_on_launch_with_slow_ramp_rate() {
        let blocks = rocket_ship_blocks();
        let stats = vessel::compute_stats(&blocks);
        assert!(stats.is_space_capable());

        let mut pose = VesselPose::at_block([0, 64, 0], 0.0);
        let mut flight = FlightState::from_stats(64.0, &stats);
        flight.energy_fe = 500_000;
        flight.set_ramp_rate(10); // slow 10%/s ramp rate must NOT drop a hovering VTOL ship!

        let hover_idle = PilotInput { throttle: 0, yaw: 0, climb: 0, hover_lock: true };
        for _ in 0..40 {
            physics::step_flight(&mut pose, &mut flight, &stats, hover_idle, |_, _| false);
        }
        assert!(
            (pose.pos[1] - 64.0).abs() < 0.05,
            "VTOL ship with hover lock and 10%/s ramp rate should hold altitude, got y={}",
            pose.pos[1]
        );
    }

    #[test]
    fn ice_and_snow_layers_are_uncapturable_terrain() {
        for id in [
            "minecraft:ice",
            "minecraft:packed_ice",
            "minecraft:blue_ice",
            "minecraft:frosted_ice",
            "minecraft:snow",
            "minecraft:powder_snow",
        ] {
            assert!(vessel::is_uncapturable(id), "{id} should be uncapturable");
        }
    }

    #[test]
    fn mooring_dock_origin_leaves_one_air_block_below_lowest_hull_block() {
        // Post at Y=64 -> air gap at Y=65 -> lowest ship block lands at Y=66.
        let post = [10, 64, -5];
        for min_local_y in [-3, -1, 0, 2] {
            let origin = physics::mooring_dock_origin(post, min_local_y);
            assert_eq!(origin[0], post[0]);
            assert_eq!(origin[2], post[2]);
            let lowest_world_y = origin[1] + min_local_y;
            assert_eq!(
                lowest_world_y,
                post[1] + 2,
                "expected 1 air block gap between post Y={} and lowest ship block (min_local_y={min_local_y})",
                post[1]
            );
        }
    }

    #[test]
    fn obb_catches_player_after_gravity_tick_and_allows_jumping_off() {
        let blocks = mini_ship_blocks();
        let pose = VesselPose::at_block([0, 80, 0], 0.0);
        // Open deck plank at local (0, -1, -1) has top at Y = 80.0 and air at (0, 0, -1).
        let landed = obb::collide_entity_with_vessel(
            [0.5, 79.90, -0.5],
            [0.0, -0.08, 0.0],
            0.3,
            1.8,
            0.6,
            &pose,
            &blocks,
        );
        assert!(landed.on_ship_ground, "falling player must be caught solidly on deck");
        assert!(landed.position[1] >= 80.0 - 1e-6);
        assert!(landed.velocity[1] >= 0.0, "downward velocity must be arrested on deck");

        // Jumping upward (+0.42 b/t) off the open deck must NOT be snapped back down.
        let jumping = obb::collide_entity_with_vessel(
            [0.5, 80.25, -0.5],
            [0.0, 0.42, 0.0],
            0.3,
            1.8,
            0.6,
            &pose,
            &blocks,
        );
        assert!(!jumping.on_ship_ground, "active jump should lift freely off deck");
        assert!((jumping.position[1] - 80.25).abs() < 1e-6);
    }

    #[test]
    fn obb_render_and_dock_rotation_signs_agree_at_all_quarter_turns() {
        let origin = [10.0, 80.0, -20.0];
        let local_block = [3, 0, -2];
        let local_center = [
            f64::from(local_block[0]) + 0.5,
            f64::from(local_block[1]) + 0.5,
            f64::from(local_block[2]) + 0.5,
        ];
        for qt in 0..4 {
            let yaw = (qt * 90) as f32;
            // 1. OBB world center of the block.
            let obb_w = obb::local_to_world(local_center, origin, yaw);
            // 2. Snap-dock rotated block center.
            let dock_local = physics::rotate_local_xz(local_block, qt);
            let dock_w = [
                origin[0] + f64::from(dock_local[0]) + 0.5,
                origin[1] + f64::from(dock_local[1]) + 0.5,
                origin[2] + f64::from(dock_local[2]) + 0.5,
            ];
            // 3. Right-handed `draw.rotate_about([0,1,0], -yaw, [0.5,0.5,0.5])` transform.
            let theta = f64::from(-yaw).to_radians();
            let (s, c) = theta.sin_cos();
            let rx = f64::from(local_block[0]) * c + f64::from(local_block[2]) * s;
            let rz = -f64::from(local_block[0]) * s + f64::from(local_block[2]) * c;
            let render_w = [origin[0] + 0.5 + rx, origin[1] + 0.5, origin[2] + 0.5 + rz];

            for i in 0..3 {
                assert!(
                    (obb_w[i] - dock_w[i]).abs() < 1e-6,
                    "OBB vs dock mismatch at yaw={yaw} axis={i}: {obb_w:?} vs {dock_w:?}"
                );
                assert!(
                    (render_w[i] - obb_w[i]).abs() < 1e-6,
                    "render (-yaw) vs OBB mismatch at yaw={yaw} axis={i}: {render_w:?} vs {obb_w:?}"
                );
            }
        }
    }

    #[test]
    fn pilot_seat_placement_wrench_and_auto_seat_selection() {
        // Looking North (yaw=180) places Pilot Seat facing North into the Helm ahead.
        assert_eq!(vessel::facing_away_from_yaw(180.0), "north");
        assert_eq!(vessel::facing_away_from_yaw(0.0), "south");
        assert_eq!(vessel::facing_away_from_yaw(90.0), "west");
        assert_eq!(vessel::facing_away_from_yaw(270.0), "east");

        // Wrench rotates Pilot Seat 4-way horizontally.
        assert_eq!(
            vessel::directional_block_kind(vessel::ID_PILOT_SEAT),
            Some(vessel::FacingKind::Horizontal)
        );
        assert_eq!(
            vessel::next_wrench_facing("north", vessel::FacingKind::Horizontal, false),
            "east"
        );

        // When a ship has a physical Pilot Seat near the Helm, pilot seats right in that chair.
        let with_chair = vec![
            vblk([0, 0, 0], vessel::ID_HELM, Some("south")),
            vblk([0, 0, 1], vessel::ID_PILOT_SEAT, Some("north")),
            vblk([3, 0, 3], vessel::ID_PILOT_SEAT, Some("east")),
        ];
        let (pos, yaw) = vessel::find_pilot_seat_local(&with_chair);
        assert!((pos[0] - 0.5).abs() < 1e-6);
        assert!((pos[1] - vessel::PILOT_SEAT_LOCAL_Y).abs() < 1e-6);
        assert!((pos[2] - 1.5).abs() < 1e-6);
        assert_eq!(yaw, 180.0);

        // When a ship has no Pilot Seat block yet, auto-seat spawns right behind the Helm face.
        let no_chair = vec![vblk([0, 0, 0], vessel::ID_HELM, Some("south"))];
        let (auto_pos, auto_yaw) = vessel::find_pilot_seat_local(&no_chair);
        assert!((auto_pos[0] - 0.5).abs() < 1e-6);
        assert!((auto_pos[2] - 1.5).abs() < 1e-6);
        assert_eq!(auto_yaw, 180.0);
    }

    #[test]
    fn throttle_forward_matches_helm_bow_for_all_four_cardinal_builds() {
        // Ship Helm faces the captain; bow/forward is the opposite direction.
        // (helm_facing, expected_dx_sign, expected_dz_sign) when pressing W (throttle = +1)
        let cases = [
            ("south", 0.0f64, -1.0f64), // Captain looks North (-Z) -> W flies North (-Z)
            ("north", 0.0f64, 1.0f64),  // Captain looks South (+Z) -> W flies South (+Z)
            ("west", 1.0f64, 0.0f64),   // Captain looks East (+X)  -> W flies East (+X)
            ("east", -1.0f64, 0.0f64),  // Captain looks West (-X)  -> W flies West (-X)
        ];
        for (helm_facing, ex, ez) in cases {
            let blocks = vec![
                vblk([0, 0, 0], vessel::ID_HELM, Some(helm_facing)),
                vblk([0, -1, 0], vessel::ID_THRUSTER, Some("south")),
                vblk([0, -1, -1], vessel::ID_THRUSTER, Some("down")),
            ];
            let stats = vessel::compute_stats(&blocks);
            let mut pose = VesselPose::at_block([0, 100, 0], 0.0);
            let mut flight = FlightState::from_stats(100.0, &stats);
            flight.energy_fe = 50_000;
            let fwd = PilotInput {
                throttle: 1,
                yaw: 0,
                climb: 0,
                hover_lock: true,
            };
            for _ in 0..10 {
                physics::step_flight(&mut pose, &mut flight, &stats, fwd, |_, _| false);
            }
            if ex != 0.0 {
                assert!(
                    pose.pos[0] * ex > 0.1 && pose.pos[2].abs() < 1e-4,
                    "helm={helm_facing} expected X sign {ex}, got pos={:?}",
                    pose.pos
                );
            } else {
                assert!(
                    pose.pos[2] * ez > 0.1 && pose.pos[0].abs() < 1e-4,
                    "helm={helm_facing} expected Z sign {ez}, got pos={:?}",
                    pose.pos
                );
            }
        }
    }

    #[test]
    fn vertical_climb_and_descent_stay_perfectly_level() {
        let blocks = rocket_ship_blocks();
        let stats = vessel::compute_stats(&blocks);
        let mut pose = VesselPose::at_block([0, 100, 0], 0.0);
        let mut flight = FlightState::from_stats(100.0, &stats);
        flight.energy_fe = 50_000;
        for climb in [1i8, -1i8] {
            let inp = PilotInput {
                throttle: 0,
                yaw: 0,
                climb,
                hover_lock: true,
            };
            for _ in 0..15 {
                physics::step_flight(&mut pose, &mut flight, &stats, inp, |_, _| false);
                assert_eq!(pose.pitch_deg, 0.0, "ship must not lean during vertical flight");
            }
        }
    }

    #[test]
    fn portal_generator_sizing_bow_placement_scaling_and_safe_airspace_scan() {
        // 1. Auto-sizing fits hull span + generous clearance.
        let r_small = vessel::compute_portal_radius([-2, -1, -3], [2, 2, 3]);
        assert!((r_small - 6.5).abs() < 1e-4, "expected r=6.5 for 7-block hull, got {r_small}");
        let r_big = vessel::compute_portal_radius([-12, -4, -18], [12, 8, 18]);
        assert!((r_big - 21.5).abs() < 1e-4, "expected r=21.5 for 37-block hull, got {r_big}");

        // 2. Bow placement projects ahead along effective heading (`pose_yaw + bow_yaw`).
        //    North-facing bow (`bow_yaw = 180`, `pose_yaw = 0`) places portal along -Z facing +Z (yaw 0).
        let (center, face_yaw, rad) =
            vessel::compute_bow_portal_spawn([10.0, 90.0, 20.0], 0.0, 180.0, [-3, -1, -4], [3, 2, 4], 0);
        assert!((center[0] - 10.5).abs() < 1e-4);
        assert!(center[2] < 5.0, "expected portal well ahead along -Z, got {:?}", center);
        assert!((face_yaw - 0.0).abs() < 1e-3);
        assert!(rad >= 7.0);

        // 3. Vanilla Overworld <-> Nether 8:1 scaling and End island offset.
        assert_eq!(
            vessel::scaled_target_xz("minecraft:overworld", "minecraft:the_nether", [800.0, 100.0, -160.0]),
            [100, -20]
        );
        assert_eq!(
            vessel::scaled_target_xz("minecraft:the_nether", "minecraft:overworld", [100.0, 70.0, -20.0]),
            [800, -160]
        );
        assert_eq!(
            vessel::scaled_target_xz("minecraft:overworld", "minecraft:the_end", [4.0, 100.0, -8.0]),
            [88, 0]
        );

        // 4. Safe airspace scanner avoids a solid wall at hint_xz and finds the nearby open pocket!
        let found = vessel::find_safe_airspace(
            [0, 0],
            [-2, -1, -2],
            [2, 2, 2],
            44,
            112,
            76,
            2,
            |cell| !(cell[0] <= 4 && cell[2] <= 4 && cell[1] < 90),
        );
        let safe = found.expect("must find clear airspace above or beside wall");
        // Verify every cell inside padded hull around `safe` is clear!
        for dy in -3..=4 {
            for dx in -4..=4 {
                for dz in -4..=4 {
                    let c = [safe[0] + dx, safe[1] + dy, safe[2] + dz];
                    assert!(!(c[0] <= 4 && c[2] <= 4 && c[1] < 90), "unsafe cell {c:?}");
                }
            }
        }
    }
}
