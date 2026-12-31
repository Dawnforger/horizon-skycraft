# Horizon Skycraft

**Horizon-native multi-block airships for Horizon `26.4.1`** (`66610a2`).

Built from scratch on the Occultism gold-standard architecture — no fragmented 10-mod Java stack, no chunk-bloating NBT, no `/command`-required gameplay, and 100% original brass/oak/canvas/iron/aether pixel art.

## What Ships in `0.1.0-alpha.1`

- **8 Blocks + 1 Tool** (all survival-craftable with vanilla ingredients):
  - `skycraft:ship_helm` — right-click to open the custom brass-and-slate **Helm Dashboard** (`mod_screen_open`); right-click with the Shipwright Wrench for a dry-run hull scan.
  - `skycraft:balloon_envelope` — stitched canvas lift blocks (`+12` lift each).
  - `skycraft:ship_propeller` — timber/brass propulsion (full thrust with steam boiler fuel, `40%` emergency cruise without).
  - `skycraft:aether_thruster` — high-thrust electric drive exposing Horizon's **`ENERGY`** capability so `mekanism_horizon` cables & energy cubes can charge airships directly.
  - `skycraft:steam_boiler` — right-click with coal/charcoal/blaze rod/logs to stoke steam pressure (`lit=true`).
  - `skycraft:ballast_tank` — improves climb/descent authority and altitude damping.
  - `skycraft:mooring_post` — right-click to register a docking beacon (ships within 6 blocks snap neatly above it).
  - `skycraft:ship_anchor` — internal invisible anchor tracking the moving hull across cells.
  - `skycraft:shipwright_wrench` — dry-run hull diagnostics.
- **Reusable Horizon-Native Toolkit (`mod/src/toolkit/`):**
  - `append_store.rs` — O(1) CRC32-checksummed append-log world store with strict `valid_id` path-traversal rejection, torn-tail recovery, and atomic compaction (`world/skycraft/ships/<id>.bin`).
  - `screen_kit.rs` — reusable dark-brass/slate layout, hit-testing, button, and gauge helpers for future Dawnforger suites (`silentgear-port`, unified Sophisticated, Xycraft).
- **Deterministic Airship Simulation (`mod/src/sim/`):**
  - `vessel.rs` — deterministic BFS hull assembly (2,048 block cap, terrain/bedrock boundary protection, mass/lift/thrust/CoM).
  - `physics.rs` — 20 Hz thrust/drag/buoyancy/hover-lock, axis-separated world collision, nearest-90° safe snap-docking.
  - `obb.rs` — OBB transforms, entity carry & rotational displacement, slab step-up, and ship-local raycasting.
  - `persistence.rs` — compact palette-compressed binary vessel snapshot codec.
- **Solid Moving Decks & Custom UI:**
  - Server carries mobs/items via `level_tick_post` + `teleport_to`/`set_velocity`/`reset_fall_distance`.
  - Client carries the local player smoothly via `client_tick_post` + grounding sync.
  - `movement_input_v2` captures `WASD` + `Space`/`Shift` while holding the pilot steady at the helm.
  - One minimal diagnostic command (`/skycraft status`) — **zero** commands needed to play.

## Build & Verify

```bash
./build.sh
```

Runs:
1. `python3 tools/build_content.py` (14 original 16×16 RGBA textures, models, MC `26.4.1` `items/*.json`, atlas, lang, recipes, loot, tags, Horizon declarations)
2. Pure-Rust logic, security & 2,048-block scale tests (`tests/logic/`, 37 tests)
3. Mod crate unit tests (`mod/`)
4. `cargo clippy --all-targets -- -D warnings`
5. `cargo horizon-mod build` + `cargo horizon-mod check`

## License

MIT — see [LICENSE](LICENSE).
