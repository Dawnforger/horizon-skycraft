# Horizon Skycraft

**Horizon-native multi-block airships & spaceships for Horizon `26.4.1`** (`66610a2`+, portable across Nightlies).

Built from scratch on the Occultism gold-standard architecture — no fragmented 10-mod Java stack, no chunk-bloating NBT, no `/command`-required gameplay, and 100% original pixel art.

## What Ships in `0.1.0-alpha.14`

- **15 Blocks + 2 Tools** (all survival-craftable with vanilla ingredients):
  - `skycraft:ship_helm` — 3D holographic bridge console; right-click to open the custom brass-and-slate **Helm Dashboard** (`mod_screen_open`) with **Flight** and **Controls** tabs; right-click with the Shipwright Wrench for a dry-run hull scan.
  - `skycraft:pilot_seat` — 3D Starfleet-style Captain's Command Chair with smooth zero-stutter seated flight for captains & multi-crew passengers (right-click to sit on docked or flying ships; taking the Helm automatically seats you in the nearest Pilot Seat or behind the Helm).
  - `skycraft:portal_generator` — 3D Dimensional Portal Generator (`250,000 FE`, `ENERGY` capability): configure target dimension (Overworld, Nether, End, or modded dimensions), arrival coordinates, and auto-fit passage size; trigger via **Redstone**, **Signal Link**, or UI to tear open a ship-sized cosmic rift ahead of your bow and fly your entire ship + crew safely into verified open airspace!
  - `skycraft:balloon_envelope` — stitched canvas lift blocks (`+12` lift each in atmosphere; fades to `0` at the Karman line).
  - `skycraft:ship_propeller` — timber/brass atmospheric propulsion (full thrust with steam boiler fuel, `40%` emergency cruise without).
  - `skycraft:aether_thruster` (T1, `50,000 FE`), `skycraft:ion_thruster` (T2, `250,000 FE`, high efficiency), `skycraft:plasma_thruster` (T3, `1,000,000 FE`, capital class) — tiered FE thrusters exposing Horizon's **`ENERGY`** capability (works in atmosphere and space; downward-facing thrusters provide rocket VTOL lift).
  - `skycraft:aether_capacitor` — `250,000 FE` onboard energy bank exposing Horizon's **`ENERGY`** capability.
  - `skycraft:rcs_gyro` — attitude & yaw authority in atmosphere and space.
  - `skycraft:steam_boiler` — right-click with coal/charcoal/blaze rod/logs to stoke steam pressure (`lit=true`).
  - `skycraft:ballast_tank` — improves climb/descent authority and altitude damping.
  - `skycraft:mooring_post` — right-click to register a docking beacon (ships within 6 blocks snap neatly above it).
  - `skycraft:ship_anchor` / `skycraft:signal_pulse` — internal anchor & wireless redstone pulse blocks.
  - `skycraft:shipwright_wrench` — dry-run hull diagnostics on the Helm, plus Right-Click rotation (`Shift+Right-Click` reverse / rotate Helm) for all directional ship blocks.
  - `skycraft:signal_link` — Shift+Right-Click any block to bind a redstone trigger, then slot it into the Helm **Controls** tab (up to 6 keybound `PULSE`/`TOG` triggers).
- **Flight, Ramp Control & Pressurization:**
  - Deterministic BFS hull assembly (2,048 block cap, terrain/bedrock protection, mass/lift/TWR/cabin-seal flood-fill).
  - Per-ship thruster ramp rate tuning (`1%/s` smooth spool to `100%` instant full-on) in the Helm Dashboard.
  - Rebindable pilot controls (`WASD`, `Space`/`Shift`, `H` hover lock) + translucent top-left in-flight Pilot HUD.
  - Solid OBB collision carrying mobs/items (server) and local players (client) on moving & turning decks, plus mid-flight ray-vs-OBB interaction.
  - O(1) CRC32-checksummed world-level append-log persistence (`world/skycraft/ships/<id>.bin`).
  - One op-only diagnostic command (`/skycraft status`) — zero commands needed to play.

## Install for Playtesting (Horizon Launcher)

Install directly from GitHub (`main` tracks latest playtest commits):

```bash
horizon-launcher mods add-github https://github.com/Dawnforger/horizon-skycraft/tree/main \
  --instance skybound-playtest --trust-native-code
horizon-launcher native-build --instance skybound-playtest --trust-native-code
```

Pull the latest commits anytime:

```bash
horizon-launcher mods update-github --instance skybound-playtest --trust-native-code
horizon-launcher native-build --instance skybound-playtest --trust-native-code
```

## Build & Verify Locally

```bash
./build.sh
```

Runs:
1. `python3 tools/build_content.py` (22 original textures, models, MC `26.4.1` `items/*.json`, atlas, lang, recipes, loot, tags, Horizon declarations)
2. Pure-Rust logic, security & 2,048-block scale tests (`tests/logic/`, 59 tests)
3. Mod crate unit tests (`mod/`, 7 tests)
4. `cargo clippy --all-targets -- -D warnings`
5. `cargo horizon-mod build` + `cargo horizon-mod check`

## License

MIT — see [LICENSE](LICENSE).
