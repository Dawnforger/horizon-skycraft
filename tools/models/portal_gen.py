#!/usr/bin/env python3
"""3D Dimensional Portal Generator block model for `skycraft:portal_generator`.

Visual DNA matching Skycraft's industrial sci-fi Fleet aesthetic + Cosmic Rift entity:
- Heavy dark titanium/gunmetal base pedestal with riveted warm copper/bronze corner clamps
  and a rear/side FE power conduit socket.
- Twin curved armored focusing pylons rising on left & right with glowing electric-violet
  and cyan plasma induction coils curving over the emitter well.
- Suspended floating dimensional singularity core (nested 45°-rotated luminous violet/cyan
  containment crystal hovering in the focal field).
- Compact front dimension-lock status readout facing North (`-Z`).
"""

from __future__ import annotations

import math
from typing import Any

from model_kit import ModelBuilder

RGBA = tuple[int, int, int, int]

METAL_VOID: RGBA = (18, 22, 30, 255)
METAL_DEEP: RGBA = (32, 38, 52, 255)
METAL_MID: RGBA = (58, 68, 88, 255)
METAL_HI: RGBA = (108, 124, 152, 255)

BRONZE_DARK: RGBA = (108, 68, 34, 255)
BRONZE_MID: RGBA = (174, 114, 54, 255)
BRONZE_HI: RGBA = (224, 166, 94, 255)

VIOLET_DEEP: RGBA = (68, 28, 148, 255)
VIOLET_MID: RGBA = (146, 68, 255, 255)
VIOLET_BRIGHT: RGBA = (214, 164, 255, 255)

CYAN_MID: RGBA = (54, 210, 244, 255)
CYAN_BRIGHT: RGBA = (182, 248, 255, 255)
WHITE_CORE: RGBA = (242, 248, 255, 255)


def _clamp8(v: float) -> int:
    return max(0, min(255, int(round(v))))


def _lerp(a: RGBA, b: RGBA, t: float) -> RGBA:
    t = max(0.0, min(1.0, t))
    return (
        _clamp8(a[0] + (b[0] - a[0]) * t),
        _clamp8(a[1] + (b[1] - a[1]) * t),
        _clamp8(a[2] + (b[2] - a[2]) * t),
        _clamp8(a[3] + (b[3] - a[3]) * t),
    )


def _shade(c: RGBA, f: float) -> RGBA:
    return (_clamp8(c[0] * f), _clamp8(c[1] * f), _clamp8(c[2] * f), c[3])


def _hash(x: int, y: int, seed: int = 0) -> float:
    n = (x * 374761393 + y * 668265263 + seed * 1442695041) & 0xFFFFFFFF
    n = ((n ^ (n >> 13)) * 1274126177) & 0xFFFFFFFF
    return ((n ^ (n >> 16)) & 0xFFFF) / 65535.0


def _grid(size: int, fn) -> list[RGBA]:
    return [fn(x, y) for y in range(size) for x in range(size)]


def make_portal_gen_chassis_tex(size: int = 32) -> list[RGBA]:
    """Armored dark gunmetal reactor chassis with bronze clamps and glowing conduit vents."""

    def fn(x: int, y: int) -> RGBA:
        if x in (0, size - 1) or y in (0, size - 1):
            return METAL_VOID
        if x in (1, size - 2) or y in (1, size - 2):
            return METAL_HI if (x == 1 or y == 1) else METAL_DEEP
        # Corner bronze rivets
        if (x in (3, 4, 27, 28)) and (y in (3, 4, 27, 28)):
            return BRONZE_HI if (x in (3, 27) and y in (3, 27)) else BRONZE_MID
        # Recessed horizontal bronze reinforcement rail
        if y in (14, 15, 16, 17) and 4 <= x <= 27:
            if y in (14, 17):
                return BRONZE_DARK
            return BRONZE_HI if x % 6 < 3 else BRONZE_MID
        # Subtle glowing violet/cyan status slit
        if y in (8, 9) and 8 <= x <= 23:
            if x in (8, 23):
                return METAL_VOID
            return CYAN_BRIGHT if x % 4 in (1, 2) else VIOLET_MID
        n = (_hash(x, y, 17) - 0.5) * 0.10
        return _shade(METAL_MID, 1.0 + n)

    return _grid(size, fn)


def make_portal_gen_front_tex(size: int = 32) -> list[RGBA]:
    """Front dimension-lock interface panel with glowing violet/cyan rift dial and FE bars."""

    def fn(x: int, y: int) -> RGBA:
        if x in (0, size - 1) or y in (0, size - 1):
            return METAL_VOID
        if x in (1, size - 2) or y in (1, size - 2):
            return BRONZE_MID if y < 8 else METAL_HI
        # Central illuminated circular dimension-lock ring (center 15.5, 15.5)
        r = math.hypot(x - 15.5, y - 15.5)
        if 7.0 <= r <= 9.2:
            return METAL_VOID if r > 8.4 else CYAN_BRIGHT
        if 4.2 <= r < 7.0:
            return VIOLET_BRIGHT if (x + y) % 3 == 0 else VIOLET_MID
        if r < 4.2:
            return WHITE_CORE if r < 1.8 else VIOLET_DEEP
        # Side FE bar LEDs
        if x in (4, 5, 26, 27) and 6 <= y <= 25:
            if y % 3 == 0:
                return METAL_VOID
            return CYAN_MID if y >= 14 else VIOLET_BRIGHT
        n = (_hash(x, y, 29) - 0.5) * 0.08
        return _shade(METAL_DEEP, 1.0 + n)

    return _grid(size, fn)


def make_portal_gen_coil_tex(size: int = 32) -> list[RGBA]:
    """Focusing pylon armor with inlaid electric-violet & cyan induction coil stripes."""

    def fn(x: int, y: int) -> RGBA:
        if x in (0, size - 1) or y in (0, size - 1):
            return METAL_VOID
        if x in (1, size - 2):
            return BRONZE_MID if y % 4 < 2 else BRONZE_DARK
        # Glowing plasma induction coil ribs every 5px
        if 5 <= x <= 26 and y % 5 in (2, 3):
            if y % 5 == 2:
                return CYAN_BRIGHT if 9 <= x <= 22 else CYAN_MID
            return VIOLET_BRIGHT if 9 <= x <= 22 else VIOLET_MID
        if 4 <= x <= 27 and y % 5 == 1:
            return METAL_VOID
        n = (_hash(x, y, 43) - 0.5) * 0.10
        return _shade(METAL_MID, 1.0 + n)

    return _grid(size, fn)


def make_portal_gen_core_tex(size: int = 32) -> list[RGBA]:
    """Suspended glowing cosmic singularity crystal texture (luminous violet/cyan/white core)."""

    def fn(x: int, y: int) -> RGBA:
        cx, cy = (x - 15.5) / 15.5, (y - 15.5) / 15.5
        r = math.hypot(cx, cy)
        theta = math.atan2(cy, cx)
        swirl = 0.5 + 0.5 * math.sin(theta * 3.0 + r * 6.5)
        if r < 0.34:
            return _lerp(WHITE_CORE, CYAN_BRIGHT, r / 0.34)
        if r < 0.72:
            c = _lerp(CYAN_MID, VIOLET_BRIGHT, swirl)
            return _lerp(CYAN_BRIGHT, c, (r - 0.34) / 0.38)
        return _lerp(VIOLET_MID, VIOLET_DEEP, min(1.0, (r - 0.72) / 0.35))

    return _grid(size, fn)


def make_portal_gen_field_tex(size: int = 32) -> list[RGBA]:
    """Translucent electric-violet/cyan containment aura surrounding the singularity crystal."""

    def fn(x: int, y: int) -> RGBA:
        if x in (0, 1, size - 2, size - 1) or y in (0, 1, size - 2, size - 1):
            return (160, 236, 255, 195)
        cx, cy = (x - 15.5) / 15.5, (y - 15.5) / 15.5
        r = math.hypot(cx, cy)
        glow = max(0.0, 1.0 - r * 0.85)
        if abs(cx) < 0.14 or abs(cy) < 0.14:
            return (195, 150, 255, 165)
        return (138, 76, 255, _clamp8(55 + 115 * glow))

    return _grid(size, fn)


def generate_portal_gen_textures() -> dict[str, tuple[int, list[RGBA]]]:
    return {
        "block/portal_gen_chassis": (32, make_portal_gen_chassis_tex(32)),
        "block/portal_gen_front": (32, make_portal_gen_front_tex(32)),
        "block/portal_gen_coil": (32, make_portal_gen_coil_tex(32)),
        "block/portal_gen_core": (32, make_portal_gen_core_tex(32)),
        "block/portal_gen_field": (32, make_portal_gen_field_tex(32)),
    }


def build_portal_generator_model() -> dict[str, Any]:
    """Build the multi-element 3D Dimensional Portal Generator block (`facing=north`)."""
    m = ModelBuilder(
        {
            "particle": "skycraft:block/portal_gen_chassis",
            "chassis": "skycraft:block/portal_gen_chassis",
            "front": "skycraft:block/portal_gen_front",
            "coil": "skycraft:block/portal_gen_coil",
            "core": "skycraft:block/portal_gen_core",
            "field": "skycraft:block/portal_gen_field",
        },
        render_type="translucent",
        display={
            "gui": {"rotation": [28, 225, 0], "translation": [0, 0, 0], "scale": [0.62, 0.62, 0.62]},
            "ground": {"rotation": [0, 0, 0], "translation": [0, 2.5, 0], "scale": [0.35, 0.35, 0.35]},
            "fixed": {"rotation": [0, 180, 0], "translation": [0, 0, 0], "scale": [0.55, 0.55, 0.55]},
            "thirdperson_righthand": {"rotation": [65, 45, 0], "translation": [0, 2.0, 0], "scale": [0.38, 0.38, 0.38]},
            "firstperson_righthand": {"rotation": [0, 135, 0], "translation": [0, 0.5, 0], "scale": [0.40, 0.40, 0.40]},
        },
    )

    # 1. Heavy armored pedestal deck base (Y = 0.0..3.2)
    m.box(
        "base_plinth",
        0.5,
        0.0,
        0.5,
        15.5,
        3.0,
        15.5,
        {
            "north": ("front", [0.0, 10.0, 16.0, 16.0]),
            "south": ("chassis", [0.0, 0.0, 16.0, 16.0]),
            "east": ("chassis", [0.0, 0.0, 16.0, 16.0]),
            "west": ("chassis", [0.0, 0.0, 16.0, 16.0]),
            "up": ("chassis", [0.0, 0.0, 16.0, 16.0]),
            "down": ("chassis", [0.0, 0.0, 16.0, 16.0]),
        },
    )
    # Four corner bronze anchor clamps
    for name, x0, z0 in [
        ("clamp_nw", 0.0, 0.0),
        ("clamp_ne", 13.0, 0.0),
        ("clamp_sw", 0.0, 13.0),
        ("clamp_se", 13.0, 13.0),
    ]:
        m.box(name, x0, 0.0, z0, x0 + 3.0, 4.2, z0 + 3.0, "chassis")

    # 2. Central Emitter Well & Front Dimension-Lock Control Module
    m.box(
        "emitter_well",
        3.8,
        3.0,
        3.8,
        12.2,
        5.0,
        12.2,
        {
            "up": ("core", [0.0, 0.0, 16.0, 16.0]),
            "down": ("chassis", [0.0, 0.0, 16.0, 16.0]),
            "north": ("front", [0.0, 0.0, 16.0, 16.0]),
            "south": ("chassis", [0.0, 0.0, 16.0, 16.0]),
            "east": ("chassis", [0.0, 0.0, 16.0, 16.0]),
            "west": ("chassis", [0.0, 0.0, 16.0, 16.0]),
        },
    )
    # Angled front readout panel facing North (-Z)
    m.box(
        "front_control_bezel",
        4.6,
        2.8,
        0.6,
        11.4,
        6.2,
        3.6,
        {
            "north": ("front", [0.0, 0.0, 16.0, 16.0]),
            "up": ("front", [0.0, 0.0, 16.0, 16.0]),
            "down": ("chassis", [0.0, 0.0, 16.0, 16.0]),
            "south": ("chassis", [0.0, 0.0, 16.0, 16.0]),
            "east": ("chassis", [0.0, 0.0, 16.0, 16.0]),
            "west": ("chassis", [0.0, 0.0, 16.0, 16.0]),
        },
        rot_axis="x",
        rot_angle=22.5,
        rot_origin=(8.0, 3.0, 2.2),
    )
    # Rear vertical FE bus heatsink column
    m.box("rear_power_spine", 5.2, 3.0, 12.2, 10.8, 12.8, 15.2, "chassis")

    # 3. Twin Curved Armored Focusing Pylons (Left & Right) cradling the singularity field!
    m.box("pylon_lower_left", 0.8, 3.0, 5.2, 3.6, 10.8, 10.8, "coil")
    m.box("pylon_lower_right", 12.4, 3.0, 5.2, 15.2, 10.8, 10.8, "coil")

    # Inward-curving upper arc collector arms (`±22.5°` around Z)
    m.box(
        "pylon_upper_left",
        1.1,
        10.2,
        5.6,
        3.6,
        15.6,
        10.4,
        "coil",
        rot_axis="z",
        rot_angle=-22.5,
        rot_origin=(2.4, 10.4, 8.0),
    )
    m.box(
        "pylon_upper_right",
        12.4,
        10.2,
        5.6,
        14.9,
        15.6,
        10.4,
        "coil",
        rot_axis="z",
        rot_angle=22.5,
        rot_origin=(13.6, 10.4, 8.0),
    )
    # Overhead focusing bridge crown
    m.box("collector_crown", 3.6, 14.0, 6.2, 12.4, 15.8, 9.8, "coil")

    # 4. Suspended Glowing Dimensional Singularity Core (centered at 8, 9.6, 8)
    m.box(
        "singularity_inner",
        6.1,
        7.7,
        6.1,
        9.9,
        11.5,
        9.9,
        "core",
        rot_axis="y",
        rot_angle=45.0,
        rot_origin=(8.0, 9.6, 8.0),
        shade=False,
    )
    m.box(
        "singularity_field",
        5.3,
        6.9,
        5.3,
        10.7,
        12.3,
        10.7,
        "field",
        rot_axis="x",
        rot_angle=45.0,
        rot_origin=(8.0, 9.6, 8.0),
        shade=False,
    )

    return m.to_dict()
