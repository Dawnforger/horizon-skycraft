#!/usr/bin/env python3
"""32x32 industrial dieselpunk/sci-fi thruster textures & 3D MC voxel models.

Reference DNA:
- Dark gunmetal / brushed titanium stepped turbine housing with machined cooling grooves
- Crenellated / cogged industrial cooling collar ring right behind the exhaust bell
- Riveted outer shroud brackets & warm copper/bronze inner heat-shield collar
- Deep hollow recessed exhaust chamber revealing glowing turbine blades & incandescent core
"""

from __future__ import annotations

import math
from typing import Any

from model_kit import ModelBuilder

RGBA = tuple[int, int, int, int]


def _clamp8(v: float) -> int:
    return max(0, min(255, int(round(v))))


def _lerp_rgb(a: RGBA, b: RGBA, t: float) -> RGBA:
    t = max(0.0, min(1.0, t))
    return (
        _clamp8(a[0] + (b[0] - a[0]) * t),
        _clamp8(a[1] + (b[1] - a[1]) * t),
        _clamp8(a[2] + (b[2] - a[2]) * t),
        255,
    )


def _shade(c: RGBA, factor: float) -> RGBA:
    return (
        _clamp8(c[0] * factor),
        _clamp8(c[1] * factor),
        _clamp8(c[2] * factor),
        c[3],
    )


def _hash(x: int, y: int, seed: int = 0) -> float:
    n = (x * 374761393 + y * 668265263 + seed * 1442695041) & 0xFFFFFFFF
    n = ((n ^ (n >> 13)) * 1274126177) & 0xFFFFFFFF
    return ((n ^ (n >> 16)) & 0xFFFF) / 65535.0


def _grid(size: int, fn) -> list[RGBA]:
    return [fn(x, y) for y in range(size) for x in range(size)]


# Industrial palettes per tier
PALETTES: dict[str, dict[str, RGBA]] = {
    "aether": {
        "metal_deep": (30, 38, 48, 255),
        "metal_mid": (58, 72, 88, 255),
        "metal_hi": (112, 134, 156, 255),
        "collar_dark": (114, 70, 38, 255),
        "collar_mid": (176, 114, 58, 255),
        "collar_hi": (228, 168, 96, 255),
        "gear_dark": (36, 30, 28, 255),
        "gear_mid": (74, 56, 46, 255),
        "gear_hi": (132, 96, 68, 255),
        "glow_outer": (22, 128, 188, 255),
        "glow_mid": (74, 212, 248, 255),
        "glow_core": (218, 252, 255, 255),
    },
    "ion": {
        "metal_deep": (24, 34, 52, 255),
        "metal_mid": (52, 74, 108, 255),
        "metal_hi": (122, 162, 206, 255),
        "collar_dark": (138, 94, 32, 255),
        "collar_mid": (204, 148, 52, 255),
        "collar_hi": (246, 206, 108, 255),
        "gear_dark": (28, 36, 48, 255),
        "gear_mid": (62, 82, 110, 255),
        "gear_hi": (118, 152, 192, 255),
        "glow_outer": (48, 112, 245, 255),
        "glow_mid": (116, 216, 255, 255),
        "glow_core": (242, 252, 255, 255),
    },
    "plasma": {
        "metal_deep": (24, 22, 28, 255),
        "metal_mid": (50, 48, 58, 255),
        "metal_hi": (98, 96, 112, 255),
        "collar_dark": (124, 52, 24, 255),
        "collar_mid": (196, 94, 38, 255),
        "collar_hi": (246, 152, 72, 255),
        "gear_dark": (28, 20, 22, 255),
        "gear_mid": (68, 42, 34, 255),
        "gear_hi": (138, 76, 48, 255),
        "glow_outer": (222, 68, 18, 255),
        "glow_mid": (255, 168, 48, 255),
        "glow_core": (255, 248, 204, 255),
    },
}


def make_barrel_tex(tier: str, size: int = 32) -> list[RGBA]:
    """Brushed dark steel barrel with machined horizontal cooling grooves & specular highlight."""
    p = PALETTES[tier]

    def fn(x: int, y: int) -> RGBA:
        # Cylindrical horizontal specular wrap + subtle brushed metal grain
        u = x / (size - 1)
        cyl = 0.5 + 0.5 * math.sin((u * 1.15 - 0.1) * math.pi)
        base = _lerp_rgb(p["metal_deep"], p["metal_mid"], cyl * 0.85)
        if cyl > 0.78:
            base = _lerp_rgb(base, p["metal_hi"], (cyl - 0.78) / 0.22 * 0.75)

        # Machined horizontal lathe grooves (matching Ref 1 barrel ribs)
        if y % 4 == 0:
            base = _shade(base, 0.58)
        elif y % 4 == 1:
            base = _shade(base, 1.16)

        # Vertical panel seams + rivets along top/bottom flanges
        if x in (0, size - 1) or y in (0, size - 1):
            base = _shade(p["metal_deep"], 0.8)
        elif (y in (2, size - 3)) and (x % 6 == 3):
            base = p["metal_hi"]
        elif (y in (3, size - 2)) and (x % 6 == 3):
            base = p["metal_deep"]

        # Subtle weathered grain
        n = (_hash(x, y, 11) - 0.5) * 0.10
        return _shade(base, 1.0 + n)

    return _grid(size, fn)


def make_shroud_tex(tier: str, size: int = 32) -> list[RGBA]:
    """Heavy riveted steel outer shroud with bolted plates & copper-bronze accent seams (Ref 2)."""
    p = PALETTES[tier]

    def fn(x: int, y: int) -> RGBA:
        u = x / (size - 1)
        cyl = 0.45 + 0.55 * math.sin(u * math.pi)
        base = _lerp_rgb(p["metal_deep"], p["metal_mid"], cyl)
        if cyl > 0.82:
            base = _lerp_rgb(base, p["metal_hi"], 0.45)

        # Recessed dark plate borders
        if y in (0, 1, size - 2, size - 1) or x in (0, size - 1):
            return _shade(p["metal_deep"], 0.78)
        # Copper-bronze expansion seam band
        if y in (6, 7):
            return _lerp_rgb(p["collar_dark"], p["collar_mid"], cyl)
        if y == 8:
            return _shade(p["metal_deep"], 0.7)
        # Rivet studs along shroud plates
        if y in (3, size - 4) and x % 5 == 2:
            return p["metal_hi"]
        if y in (4, size - 3) and x % 5 == 2:
            return p["metal_deep"]
        # Subtle worn scratches
        n = (_hash(x, y, 23) - 0.5) * 0.14
        return _shade(base, 1.0 + n)

    return _grid(size, fn)


def make_collar_tex(tier: str, size: int = 32) -> list[RGBA]:
    """Warm weathered copper/bronze heat-shield ring & nozzle lip."""
    p = PALETTES[tier]

    def fn(x: int, y: int) -> RGBA:
        u = x / (size - 1)
        v = y / (size - 1)
        grad = 0.5 + 0.5 * math.sin((u * 0.9 + 0.05) * math.pi)
        base = _lerp_rgb(p["collar_dark"], p["collar_mid"], grad)
        if grad > 0.72:
            base = _lerp_rgb(base, p["collar_hi"], (grad - 0.72) / 0.28 * 0.85)
        if y in (0, size - 1) or x in (0, size - 1):
            return _shade(p["collar_dark"], 0.72)
        if y % 6 == 3:
            base = _shade(base, 0.78)
        if y in (2, size - 3) and x % 8 == 4:
            return p["collar_hi"]
        n = (_hash(x, y, 37) - 0.5) * 0.12
        return _shade(base, 1.0 + n - 0.08 * abs(v - 0.5))

    return _grid(size, fn)


def make_gear_tex(tier: str, size: int = 32) -> list[RGBA]:
    """Dark machined bronze-steel cogged cooling ring (Ref 1 crenellated gear rim)."""
    p = PALETTES[tier]

    def fn(x: int, y: int) -> RGBA:
        if x in (0, size - 1) or y in (0, size - 1):
            return p["gear_dark"]
        if x in (1, size - 2) or y in (1, size - 2):
            return p["gear_hi"]
        if (y % 4 == 0) or (x % 8 == 0):
            return _shade(p["gear_mid"], 0.74)
        n = (_hash(x, y, 53) - 0.5) * 0.12
        return _shade(p["gear_mid"], 1.0 + n)

    return _grid(size, fn)


def make_turbine_core_tex(tier: str, size: int = 32) -> list[RGBA]:
    """Deep radial turbine fan vanes glowing incandescent from center outward (Ref 2 hero face!)."""
    p = PALETTES[tier]
    cx = (size - 1) * 0.5
    cy = (size - 1) * 0.5
    max_r = size * 0.48

    def fn(x: int, y: int) -> RGBA:
        dx = x - cx
        dy = y - cy
        r = math.hypot(dx, dy) / max_r
        ang = math.atan2(dy, dx)

        if r > 1.02:
            return p["collar_dark"]
        if r > 0.90:
            # Outer heat-ring inner wall
            return _lerp_rgb(p["collar_mid"], p["glow_outer"], 0.35)

        # 16 radial turbine impeller blades (high-contrast Ref 2 fan vanes!)
        blade = 0.5 + 0.5 * math.cos(ang * 16.0 + r * 2.0)
        if r < 0.22:
            # Concentrated white-hot center injector core
            t = r / 0.22
            return _lerp_rgb(p["glow_core"], p["glow_mid"], t * 0.35)
        if r < 0.54:
            t = (r - 0.22) / 0.32
            glow = _lerp_rgb(p["glow_core"], p["glow_mid"], 0.25 + t * 0.75)
            vane = _lerp_rgb(p["metal_mid"], p["glow_outer"], 0.55)
            return _lerp_rgb(vane, glow, 0.35 + 0.65 * (blade ** 1.6))
        # Outer turbine vanes with crisp dark steel spokes & vivid glowing channels
        t = (r - 0.54) / 0.36
        glow = _lerp_rgb(p["glow_mid"], p["glow_outer"], t)
        vane_metal = _lerp_rgb(p["metal_deep"], p["glow_outer"], 0.28)
        return _lerp_rgb(vane_metal, glow, 0.18 + 0.82 * (blade ** 1.8))

    return _grid(size, fn)


def make_vent_glow_tex(tier: str, size: int = 32) -> list[RGBA]:
    """Glowing energy conduit / side plasma vent strip."""
    p = PALETTES[tier]

    def fn(x: int, y: int) -> RGBA:
        if x in (0, size - 1) or y in (0, size - 1):
            return p["metal_deep"]
        if x in (1, size - 2):
            return p["metal_hi"]
        # Bright glowing center band with segmented cooling ribs
        dist = abs((x - size * 0.5) / (size * 0.5))
        if y % 6 == 0:
            return p["metal_deep"]
        if dist < 0.35:
            return p["glow_core"]
        if dist < 0.65:
            return p["glow_mid"]
        return p["glow_outer"]

    return _grid(size, fn)


def make_plume_tex(tier: str, size: int = 32) -> list[RGBA]:
    """Tapered translucent glowing exhaust jet with white-hot core & ember sparks (Ref 1 & 2)."""
    p = PALETTES[tier]

    def fn(x: int, y: int) -> RGBA:
        # v=0 is nozzle root (bottom of sprite), v=1 is tail tip (top of sprite)
        u = abs((x + 0.5) / size - 0.5) * 2.0  # 0 at centerline, 1 at edge
        v = 1.0 - (y + 0.5) / size  # 0 at nozzle exit, 1 at tip
        # Wavy supersonic shock-diamond taper (matches Ref 1 wavy plasma ribbon!)
        wave = 0.08 * math.sin(v * 14.0)
        width = max(0.06, (1.0 - v * 0.82) * (0.88 + wave))
        radial = u / width
        if radial > 1.05:
            # Scattered glowing ember sparks outside the core plume
            h = _hash(x, y, 91 if tier == "plasma" else 73)
            if h > 0.965 and v > 0.12 and radial < 1.85:
                a = _clamp8((1.0 - v) * 220.0)
                return (p["glow_mid"][0], p["glow_mid"][1], p["glow_mid"][2], a)
            return (0, 0, 0, 0)

        fade_tip = max(0.0, 1.0 - v ** 1.35)
        fade_edge = max(0.0, 1.0 - radial ** 1.8)
        alpha = _clamp8(255.0 * fade_tip * (fade_edge ** 0.75))
        if alpha < 12:
            return (0, 0, 0, 0)

        # Mach shock diamond bright nodes along centerline
        diamond = 0.5 + 0.5 * math.cos(v * 18.0)
        core_t = max(0.0, 1.0 - radial * 1.35) * (0.72 + 0.28 * diamond) * (1.0 - v * 0.55)
        if core_t > 0.55:
            rgb = _lerp_rgb(p["glow_mid"], p["glow_core"], (core_t - 0.55) / 0.45)
        else:
            rgb = _lerp_rgb(p["glow_outer"], p["glow_mid"], core_t / 0.55)
        return (rgb[0], rgb[1], rgb[2], alpha)

    return _grid(size, fn)


def generate_thruster_textures() -> dict[str, tuple[int, list[RGBA]]]:
    """Returns `{rel_path: (size, pixels)}` for all 3 tiered 32x32 industrial thrusters."""
    out: dict[str, tuple[int, list[RGBA]]] = {}
    for tier in ("aether", "ion", "plasma"):
        prefix = f"block/{tier}_thruster"
        out[f"{prefix}_barrel"] = (32, make_barrel_tex(tier, 32))
        out[f"{prefix}_shroud"] = (32, make_shroud_tex(tier, 32))
        out[f"{prefix}_collar"] = (32, make_collar_tex(tier, 32))
        out[f"{prefix}_gear"] = (32, make_gear_tex(tier, 32))
        out[f"{prefix}_core"] = (32, make_turbine_core_tex(tier, 32))
        out[f"{prefix}_vent"] = (32, make_vent_glow_tex(tier, 32))
        out[f"{prefix}_plume"] = (32, make_plume_tex(tier, 32))
    return out


def _add_rear_fe_port(m: ModelBuilder, radius: float) -> None:
    """Adds a clean armored rear bulkhead plate with a proud glowing central FE power intake socket."""
    m.box("rear_plate", 8.0 - radius, 0.22, 8.0 - radius, 8.0 + radius, 0.55, 8.0 + radius, "shroud")
    m.box("rear_fe_frame", 5.5, 0.10, 5.5, 10.5, 0.55, 10.5, "collar")
    m.box("rear_fe_socket", 6.5, 0.0, 6.5, 9.5, 0.55, 9.5, "vent", shade=False)


def build_aether_thruster_model() -> dict[str, Any]:
    """Tier 1 Aether Thruster: compact stepped gunmetal turbine + cogged collar + cyan bell."""
    m = ModelBuilder(
        {
            "particle": "skycraft:block/aether_thruster_barrel",
            "barrel": "skycraft:block/aether_thruster_barrel",
            "shroud": "skycraft:block/aether_thruster_shroud",
            "collar": "skycraft:block/aether_thruster_collar",
            "gear": "skycraft:block/aether_thruster_gear",
            "core": "skycraft:block/aether_thruster_core",
            "vent": "skycraft:block/aether_thruster_vent",
        }
    )
    # 1. Rear hull mounting flange + FE intake port (Y=0..2.2)
    m.octa_drum("mount_flange", 0.25, 2.2, 6.4, "shroud", "barrel", down_tex="shroud")
    _add_rear_fe_port(m, 4.4)
    # 2. Stepped machined mid-barrel with lathe grooves (Y=2.2..8.6)
    m.octa_drum("mid_barrel", 2.2, 8.6, 5.2, "barrel", "barrel")
    # 3. Four external power conduit ribs along the barrel (Y=1.8..9.0)
    m.radial_struts("conduit_ribs", 1.8, 9.0, 4.9, 6.0, 1.4, "shroud")
    # 4. Glowing cyan side indicator vents recessed into the struts
    m.radial_struts("side_vents", 3.4, 7.2, 5.1, 5.85, 0.9, "vent", diagonal=True, shade=False)
    # 5. Iconic 8-tooth cogged industrial cooling collar (Ref 1 signature silhouette! Y=8.4..11.4)
    m.octa_drum("collar_hub", 8.4, 11.4, 5.9, "gear", "collar")
    m.gear_collar("cooling_gear", 8.5, 11.3, 5.6, 7.5, 1.75, "gear", "collar", count=8)
    # 6. Copper/bronze inner heat-shield transition collar (Y=11.2..13.0)
    m.octa_ring("heat_collar", 11.2, 13.0, 4.6, 6.3, "collar", "collar", "collar")
    # 7. Deep hollow outer nozzle shroud bell (Y=12.4..15.6) + stepped bronze exit lip (15.2..16.0)
    m.octa_ring("nozzle_bell", 12.4, 15.6, 4.6, 6.65, "shroud", "collar", "collar")
    m.octa_ring("exit_lip", 15.2, 16.0, 4.4, 5.7, "collar", "collar", "collar")
    # 8. Recessed glowing cyan turbine fan core deep inside the bell (Y=12.0..13.0)
    m.octa_drum("turbine_core", 12.0, 12.95, 4.65, "core", "core", shade=False)
    # 9. Inner incandescent core hub protruding slightly inside the chamber (Y=12.95..13.6)
    m.octa_drum("core_hub", 12.95, 13.6, 2.0, "core", "core", shade=False)
    return m.to_dict()


def build_ion_thruster_model() -> dict[str, Any]:
    """Tier 2 Ion Thruster: sleek elongated titanium accelerator + twin focus rings + sapphire core."""
    m = ModelBuilder(
        {
            "particle": "skycraft:block/ion_thruster_barrel",
            "barrel": "skycraft:block/ion_thruster_barrel",
            "shroud": "skycraft:block/ion_thruster_shroud",
            "collar": "skycraft:block/ion_thruster_collar",
            "gear": "skycraft:block/ion_thruster_gear",
            "core": "skycraft:block/ion_thruster_core",
            "vent": "skycraft:block/ion_thruster_vent",
        }
    )
    # 1. Precision armored mounting plate + FE port (Y=0..2.0)
    m.octa_drum("mount_base", 0.25, 2.0, 6.8, "shroud", "barrel", down_tex="shroud")
    _add_rear_fe_port(m, 4.6)
    # 2. Stepped magnetic accelerator core barrel (Y=2.0..10.0)
    m.octa_drum("accel_barrel", 2.0, 10.0, 4.8, "barrel", "barrel")
    # 3. Twin electromagnetic focus rings with glowing plasma coil channels between them
    m.octa_drum("coil_glow_1", 3.6, 4.6, 5.35, "vent", "vent", shade=False)
    m.octa_drum("focus_ring_1", 4.6, 6.0, 6.1, "shroud", "collar")
    m.octa_drum("coil_glow_2", 6.0, 7.0, 5.35, "vent", "vent", shade=False)
    m.octa_drum("focus_ring_2", 7.0, 8.4, 6.3, "shroud", "collar")
    # 4. External longitudinal stabilizer rails
    m.radial_struts("stab_rails", 1.5, 11.4, 5.4, 6.8, 1.2, "barrel", diagonal=True)
    # 5. Precision 8-lug geared radiator collar (Y=8.8..11.4)
    m.gear_collar("ion_gear", 8.8, 11.4, 5.4, 7.65, 1.55, "gear", "collar", count=8)
    # 6. Gold-bronze accelerator aperture collar (Y=11.4..13.2)
    m.octa_ring("gold_collar", 11.4, 13.2, 4.7, 6.5, "collar", "collar", "collar")
    # 7. Deep hollow sculpted magnetic nozzle bell + stepped inner throat lip (Y=12.6..16.0)
    m.octa_ring("ion_bell", 12.6, 15.5, 4.8, 7.05, "shroud", "collar", "collar")
    m.octa_ring("ion_lip", 15.1, 16.0, 4.5, 5.9, "collar", "collar", "collar")
    # 8. Deep glowing sapphire-white turbine core + inner ion emitter spike
    m.octa_drum("turbine_core", 11.8, 12.85, 4.95, "core", "core", shade=False)
    m.octa_drum("ion_emitter", 12.85, 14.1, 1.75, "core", "core", shade=False)
    return m.to_dict()


def build_plasma_thruster_model() -> dict[str, Any]:
    """Tier 3 Plasma Thruster: heavy capital-class riveted double-shroud + stepped solar-amber bell."""
    m = ModelBuilder(
        {
            "particle": "skycraft:block/plasma_thruster_shroud",
            "barrel": "skycraft:block/plasma_thruster_barrel",
            "shroud": "skycraft:block/plasma_thruster_shroud",
            "collar": "skycraft:block/plasma_thruster_collar",
            "gear": "skycraft:block/plasma_thruster_gear",
            "core": "skycraft:block/plasma_thruster_core",
            "vent": "skycraft:block/plasma_thruster_vent",
        }
    )
    # 1. Heavy capital-class bulkhead flange + FE port (Y=0..2.6)
    m.octa_drum("bulkhead_mount", 0.25, 2.6, 7.3, "shroud", "barrel", down_tex="shroud")
    _add_rear_fe_port(m, 5.0)
    # 2. Thick reinforced containment barrel (Y=2.6..8.2)
    m.octa_drum("containment_drum", 2.6, 8.2, 5.8, "barrel", "barrel")
    # 3. Four heavy bolted external pressure brackets + glowing amber plasma vents between them
    m.radial_struts("heavy_brackets", 1.8, 13.6, 5.7, 7.1, 1.65, "shroud")
    m.radial_struts("plasma_vents", 3.2, 7.6, 5.5, 6.4, 1.3, "vent", diagonal=True, shade=False)
    # 4. Prominent 8-lug cogged heat-sink collar popping past the shroud (Ref 1 + Ref 2 fusion)
    m.octa_drum("collar_core", 7.8, 11.2, 6.2, "gear", "collar")
    m.gear_collar("capital_gear", 8.0, 11.0, 5.9, 7.95, 1.9, "gear", "collar", count=8)
    # 5. Heavy riveted outer shroud ring (Ref 2 wide double-shroud silhouette! Y=11.4..14.8)
    m.octa_ring("outer_shroud", 11.4, 14.8, 5.2, 7.25, "shroud", "collar", "collar")
    # 6. Stepped copper-bronze inner thermal nozzle bell protruding cleanly forward (Y=14.0..16.0)
    m.octa_ring("thermal_bell", 14.0, 16.0, 4.75, 6.15, "collar", "collar", "collar")
    # 7. Deep recessed molten solar-amber plasma turbine chamber (Y=11.6..13.0)
    m.octa_drum("plasma_chamber", 11.6, 12.95, 5.3, "core", "core", shade=False)
    # 8. Incandescent white-hot plasma injector core (Y=12.95..14.0)
    m.octa_drum("plasma_core", 12.95, 14.0, 2.3, "core", "core", shade=False)
    return m.to_dict()


THRUSTER_BUILDERS = {
    "aether_thruster": build_aether_thruster_model,
    "ion_thruster": build_ion_thruster_model,
    "plasma_thruster": build_plasma_thruster_model,
}
