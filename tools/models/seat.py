#!/usr/bin/env python3
"""3D Enterprise-D inspired Command Chair / Pilot Seat model for `skycraft:pilot_seat`.

Reference DNA (Starfleet Captain's Command Chair):
- Low-profile dark burgundy deck pad + angled obsidian pedestal stanchion + metallic taupe under-pan
- Sculpted olive-taupe leather wrap-around bucket shell with plush warm sandstone/tan seat cushion
- Reclined horizontally-ribbed leather backrest with signature dark recessed center spine channel
- Rounded top leather headrest rising cleanly behind the captain's shoulders
- Iconic swept dual metallic armrest command pods angling upward & forward with glowing LCARS
  white-cyan control panels on the top decks and angled front faces

Base orientation (`facing=north`, blockstate `y=0`):
- Front of chair (knees, front bolster, forward armrest pods) faces North (`-Z`).
- Backrest & headrest sit on the South (`+Z`) side, reclined gently toward `+Z`.
"""

from __future__ import annotations

import math
from typing import Any

from model_kit import ModelBuilder

RGBA = tuple[int, int, int, int]

# Cohesive Enterprise-D Command Chair palette (matches user's 2 reference photos!)
CARPET_DARK: RGBA = (72, 22, 28, 255)
CARPET_MID: RGBA = (104, 32, 40, 255)
CARPET_HI: RGBA = (128, 44, 52, 255)

OBSIDIAN_VOID: RGBA = (18, 20, 24, 255)
OBSIDIAN_MID: RGBA = (34, 38, 44, 255)
OBSIDIAN_HI: RGBA = (58, 62, 70, 255)

CHASSIS_DARK: RGBA = (98, 92, 84, 255)
CHASSIS_MID: RGBA = (138, 130, 118, 255)
CHASSIS_HI: RGBA = (172, 164, 150, 255)

LEATHER_DARK: RGBA = (94, 82, 60, 255)
LEATHER_MID: RGBA = (128, 112, 82, 255)
LEATHER_HI: RGBA = (158, 140, 106, 255)

TAN_SHADOW: RGBA = (164, 116, 68, 255)
TAN_MID: RGBA = (206, 154, 98, 255)
TAN_HI: RGBA = (232, 184, 126, 255)
TAN_BRIGHT: RGBA = (244, 204, 150, 255)

ARM_DARK: RGBA = (102, 96, 88, 255)
ARM_MID: RGBA = (146, 138, 126, 255)
ARM_HI: RGBA = (184, 176, 164, 255)

LCARS_FRAME: RGBA = (24, 28, 34, 255)
LCARS_CYAN: RGBA = (156, 232, 246, 255)
LCARS_WHITE: RGBA = (236, 248, 252, 255)
LCARS_AMBER: RGBA = (238, 176, 88, 255)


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


def make_carpet_base_tex(size: int = 32) -> list[RGBA]:
    """Deep Starfleet burgundy bridge carpet deck plate with subtle woven grain."""

    def fn(x: int, y: int) -> RGBA:
        if x in (0, size - 1) or y in (0, size - 1):
            return CARPET_DARK
        if x in (1, size - 2) or y in (1, size - 2):
            return _lerp(CARPET_DARK, CARPET_MID, 0.5)
        n = _hash(x, y, 11)
        weave = 0.08 if ((x + y) % 2 == 0) else -0.06
        c = _lerp(CARPET_DARK, CARPET_HI, 0.35 + 0.45 * n)
        return _shade(c, 1.0 + weave)

    return _grid(size, fn)


def make_pedestal_tex(size: int = 32) -> list[RGBA]:
    """Satin dark obsidian stanchion & metallic warm-taupe under-chassis pan."""

    def fn(x: int, y: int) -> RGBA:
        # Upper half: metallic taupe under-chassis pan; lower half: dark obsidian stanchion
        if y < 16:
            if x in (0, size - 1) or y in (0, 15):
                return CHASSIS_DARK
            u = x / (size - 1)
            grad = 0.35 + 0.65 * math.sin(u * math.pi)
            c = _lerp(CHASSIS_DARK, CHASSIS_HI, grad * 0.85)
            n = (_hash(x, y, 23) - 0.5) * 0.08
            return _shade(c, 1.0 + n)
        else:
            if x in (0, size - 1) or y in (16, size - 1):
                return OBSIDIAN_VOID
            u = x / (size - 1)
            grad = math.sin(u * math.pi)
            c = _lerp(OBSIDIAN_VOID, OBSIDIAN_HI, 0.25 + 0.55 * grad)
            n = (_hash(x, y, 29) - 0.5) * 0.08
            return _shade(c, 1.0 + n)

    return _grid(size, fn)


def make_leather_shell_tex(size: int = 32) -> list[RGBA]:
    """Sculpted olive-taupe leather outer shell & headrest with fine pebble grain & seams."""

    def fn(x: int, y: int) -> RGBA:
        if x in (0, size - 1) or y in (0, size - 1):
            return _shade(LEATHER_DARK, 0.82)
        if x in (1, size - 2) or y in (1, size - 2):
            return LEATHER_HI if (x == 1 or y == 1) else LEATHER_DARK
        # Soft pillowed vertical shading + organic leather pebble grain
        vy = math.sin((y / (size - 1)) * math.pi)
        vx = math.sin((x / (size - 1)) * math.pi)
        sheen = 0.35 + 0.45 * vy + 0.20 * vx
        pebble = (_hash(x, y, 41) - 0.5) * 0.14 + (_hash(x // 2, y // 2, 43) - 0.5) * 0.10
        base = _lerp(LEATHER_DARK, LEATHER_HI, sheen)
        return _shade(base, 1.0 + pebble)

    return _grid(size, fn)


def make_cushion_ribbed_tex(size: int = 32) -> list[RGBA]:
    """Warm camel/sandstone horizontally ribbed backrest with signature vertical center channel."""

    def fn(x: int, y: int) -> RGBA:
        # Outer stitched leather edge
        if x in (0, size - 1) or y in (0, size - 1):
            return LEATHER_DARK
        # Signature TNG vertical center recessed olive-leather spine channel (y in 4..26)
        if 14 <= x <= 17 and 4 <= y <= 27:
            if x in (14, 17) or y in (4, 27):
                return _shade(LEATHER_DARK, 0.78)
            n = (_hash(x, y, 53) - 0.5) * 0.10
            return _shade(LEATHER_MID, 0.92 + n)

        # Horizontal quilted pleats every 4 pixels (smooth rounded pillows!)
        rib_pos = (y % 4) / 3.0
        if y % 4 == 0:
            # Soft stitch crease between horizontal cushions
            c = _shade(TAN_SHADOW, 0.94)
        else:
            # Rounded highlight across middle of each rib (matches warm plush seat cushion!)
            puff = math.sin(rib_pos * math.pi)
            c = _lerp(TAN_MID, TAN_BRIGHT, 0.40 + 0.58 * puff)
        # Gentle side bolster darkening near left/right edges
        edge = min(x, size - 1 - x)
        if edge <= 2:
            c = _lerp(TAN_SHADOW, c, edge / 3.0)
        n = (_hash(x, y, 59) - 0.5) * 0.06
        return _shade(c, 1.0 + n)

    return _grid(size, fn)


def make_seat_pad_tex(size: int = 32) -> list[RGBA]:
    """Plush contoured sandstone/tan seat cushion with subtle sculpted thigh bolsters."""

    def fn(x: int, y: int) -> RGBA:
        if x in (0, size - 1) or y in (0, size - 1):
            return LEATHER_DARK
        if x in (1, size - 2) or y in (1, size - 2):
            return TAN_SHADOW
        # Subtle dual ergonomic thigh ridges along x = 9 and x = 22
        ridge_l = math.exp(-((x - 9.0) ** 2) / 18.0)
        ridge_r = math.exp(-((x - 22.0) ** 2) / 18.0)
        front_roll = math.sin((y / (size - 1)) * math.pi)
        lift = 0.28 + 0.42 * front_roll + 0.30 * max(ridge_l, ridge_r)
        c = _lerp(TAN_SHADOW, TAN_BRIGHT, lift)
        n = (_hash(x, y, 67) - 0.5) * 0.08
        return _shade(c, 1.0 + n)

    return _grid(size, fn)


def make_armrest_console_tex(size: int = 32) -> list[RGBA]:
    """Satin grey-taupe Starfleet armrest housing with glowing LCARS control inlay."""

    def fn(x: int, y: int) -> RGBA:
        # Left half (x 0..15): clean molded grey-taupe armrest shell
        if x < 16:
            if x in (0, 15) or y in (0, size - 1):
                return ARM_DARK
            u = x / 15.0
            grad = 0.35 + 0.65 * math.sin(u * math.pi)
            c = _lerp(ARM_DARK, ARM_HI, grad)
            n = (_hash(x, y, 71) - 0.5) * 0.08
            return _shade(c, 1.0 + n)

        # Right half (x 16..31): angled pod front / top recessed LCARS touch console!
        lx = x - 16  # 0..15
        if lx in (0, 15) or y in (0, size - 1):
            return ARM_DARK
        if lx in (1, 14) or y in (1, size - 2):
            return ARM_HI
        # Upper half (y 2..15): glowing vertical white-cyan front light strip (exact Picard chair detail!)
        if 2 <= y <= 15:
            if 4 <= lx <= 11 and 3 <= y <= 14:
                if lx in (4, 11) or y in (3, 14):
                    return LCARS_FRAME
                if 6 <= lx <= 9 and 5 <= y <= 12:
                    return LCARS_WHITE
                return LCARS_CYAN
            return ARM_MID
        # Lower half (y 16..30): top armrest LCARS touch keypad cluster
        if 3 <= lx <= 12 and 18 <= y <= 28:
            if lx in (3, 12) or y in (18, 28):
                return LCARS_FRAME
            if y in (20, 21) and 5 <= lx <= 10:
                return LCARS_AMBER
            if y in (23, 24) and 5 <= lx <= 10:
                return LCARS_CYAN if lx <= 8 else LCARS_WHITE
            if y == 26 and 5 <= lx <= 10:
                return LCARS_AMBER if lx % 2 == 0 else LCARS_CYAN
            return OBSIDIAN_MID
        return ARM_MID

    return _grid(size, fn)


def generate_pilot_seat_textures() -> dict[str, tuple[int, list[RGBA]]]:
    """Return all 32x32 procedural textures for `skycraft:pilot_seat`."""
    return {
        "block/pilot_seat_carpet": (32, make_carpet_base_tex(32)),
        "block/pilot_seat_pedestal": (32, make_pedestal_tex(32)),
        "block/pilot_seat_leather": (32, make_leather_shell_tex(32)),
        "block/pilot_seat_backrest": (32, make_cushion_ribbed_tex(32)),
        "block/pilot_seat_cushion": (32, make_seat_pad_tex(32)),
        "block/pilot_seat_armrest": (32, make_armrest_console_tex(32)),
    }


def build_pilot_seat_model() -> dict[str, Any]:
    """Build the multi-element 3D Enterprise-D Captain's Chair model (`facing=north`)."""
    m = ModelBuilder(
        {
            "particle": "skycraft:block/pilot_seat_leather",
            "carpet": "skycraft:block/pilot_seat_carpet",
            "pedestal": "skycraft:block/pilot_seat_pedestal",
            "leather": "skycraft:block/pilot_seat_leather",
            "backrest": "skycraft:block/pilot_seat_backrest",
            "cushion": "skycraft:block/pilot_seat_cushion",
            "armrest": "skycraft:block/pilot_seat_armrest",
        },
        display={
            "gui": {"rotation": [26, 225, 0], "translation": [0, -1.5, 0], "scale": [0.58, 0.58, 0.58]},
            "ground": {"rotation": [0, 0, 0], "translation": [0, 2, 0], "scale": [0.35, 0.35, 0.35]},
            "fixed": {"rotation": [0, 180, 0], "translation": [0, -1.5, 0], "scale": [0.55, 0.55, 0.55]},
            "thirdperson_righthand": {"rotation": [65, 45, 0], "translation": [0, 2.0, 0], "scale": [0.36, 0.36, 0.36]},
            "firstperson_righthand": {"rotation": [0, 135, 0], "translation": [0, 0.5, 0], "scale": [0.38, 0.38, 0.38]},
        },
    )

    uv_pan = [0.0, 0.0, 16.0, 8.0]       # upper metallic taupe half of pedestal tex
    uv_col = [0.0, 8.0, 16.0, 16.0]      # lower dark obsidian half of pedestal tex
    uv_arm_body = [0.0, 0.0, 8.0, 16.0]  # clean grey-taupe left half of armrest tex
    uv_arm_front = [8.0, 0.5, 16.0, 8.0] # glowing vertical white-cyan front strip
    uv_arm_top = [8.0, 8.0, 16.0, 15.5]  # LCARS top keypad cluster

    # 1. Low-profile Starfleet crimson bridge deck plate (Y = 0.0..0.75)
    m.box("deck_carpet_plate", 1.8, 0.0, 2.2, 14.2, 0.75, 13.8, "carpet")

    # 2. Angled dark obsidian center pedestal stanchion (leans gently back toward +Z as it rises)
    m.box(
        "pedestal_column",
        6.2,
        0.5,
        6.0,
        9.8,
        4.2,
        9.4,
        "pedestal",
        uvs={f: uv_col for f in ("north", "south", "east", "west", "up", "down")},
        rot_axis="x",
        rot_angle=22.5,
        rot_origin=(8.0, 0.6, 7.6),
    )

    # 3. Tapered satin metallic under-chassis pan (Y = 3.6..5.6)
    m.box(
        "under_chassis_lower",
        3.8,
        3.6,
        4.2,
        12.2,
        4.8,
        12.4,
        "pedestal",
        uvs={f: uv_pan for f in ("north", "south", "east", "west", "up", "down")},
    )
    m.box(
        "under_chassis_upper",
        2.8,
        4.7,
        3.2,
        13.2,
        5.8,
        13.2,
        "pedestal",
        uvs={f: uv_pan for f in ("north", "south", "east", "west", "up", "down")},
    )

    # 4. Contoured sandstone/tan plush seat cushion & rounded front knee roll (Y = 5.6..8.2)
    m.box(
        "seat_cushion_main",
        3.6,
        5.6,
        2.6,
        12.4,
        7.9,
        11.6,
        "cushion",
        uvs={"up": [0.0, 0.0, 16.0, 16.0], "north": [0.0, 10.0, 16.0, 16.0]},
    )
    m.box(
        "seat_knee_bolster",
        3.8,
        5.4,
        1.6,
        12.2,
        7.5,
        2.9,
        "cushion",
        rot_axis="x",
        rot_angle=22.5,
        rot_origin=(8.0, 6.8, 2.8),
    )

    # 5. Sculpted olive-taupe leather wrap-around outer side bolsters (Left & Right)
    m.box("bolster_left", 1.2, 5.5, 2.2, 3.7, 8.8, 13.4, "leather")
    m.box("bolster_right", 12.3, 5.5, 2.2, 14.8, 8.8, 13.4, "leather")
    # Curved lower back wrap connecting the side bolsters behind the cushion
    m.box("bucket_rear_lower", 2.0, 5.5, 11.6, 14.0, 9.2, 13.8, "leather")

    # Swept upper side wings curving smoothly up & back from the bolsters into the backrest
    m.box(
        "side_wing_left",
        1.5,
        8.0,
        9.8,
        3.6,
        15.0,
        13.6,
        "leather",
        rot_axis="x",
        rot_angle=22.5,
        rot_origin=(8.0, 8.0, 12.0),
    )
    m.box(
        "side_wing_right",
        12.4,
        8.0,
        9.8,
        14.5,
        15.0,
        13.6,
        "leather",
        rot_axis="x",
        rot_angle=22.5,
        rot_origin=(8.0, 8.0, 12.0),
    )

    # 6. Reclined Enterprise-D Backrest: leather shell + ribbed sandstone/tan cushion with center spine!
    #    Shared pivot `(8.0, 8.0, 12.0)` with `rot_angle=+22.5` reclines smoothly backward toward +Z
    #    and locks the headrest seamlessly flush on top with zero floating gap!
    m.box(
        "backrest_shell",
        2.8,
        7.8,
        11.8,
        13.2,
        17.8,
        13.9,
        "leather",
        rot_axis="x",
        rot_angle=22.5,
        rot_origin=(8.0, 8.0, 12.0),
    )
    m.box(
        "backrest_cushion",
        3.6,
        7.9,
        10.7,
        12.4,
        17.5,
        11.9,
        {
            "north": ("backrest", [0.0, 0.0, 16.0, 16.0]),
            "up": ("leather", [0.0, 0.0, 16.0, 4.0]),
            "down": ("leather", [0.0, 0.0, 16.0, 4.0]),
            "east": ("leather", [0.0, 0.0, 4.0, 16.0]),
            "west": ("leather", [0.0, 0.0, 4.0, 16.0]),
            "south": ("leather", [0.0, 0.0, 16.0, 16.0]),
        },
        rot_axis="x",
        rot_angle=22.5,
        rot_origin=(8.0, 8.0, 12.0),
    )

    # 7. Rounded Padded Leather Headrest locked flush on top of the reclined backrest!
    m.box(
        "headrest_main",
        4.2,
        17.6,
        10.9,
        11.8,
        21.0,
        13.8,
        "leather",
        rot_axis="x",
        rot_angle=22.5,
        rot_origin=(8.0, 8.0, 12.0),
    )
    m.box(
        "headrest_crown",
        4.8,
        20.8,
        11.3,
        11.2,
        21.6,
        13.4,
        "leather",
        rot_axis="x",
        rot_angle=22.5,
        rot_origin=(8.0, 8.0, 12.0),
    )

    # 8. Signature Dual Swept Starfleet Armrest Command Consoles (Left & Right)
    arm_bridge_faces = {
        "up": ("armrest", uv_arm_top),
        "down": ("armrest", uv_arm_body),
        "north": ("armrest", uv_arm_body),
        "south": ("armrest", uv_arm_body),
        "east": ("armrest", uv_arm_body),
        "west": ("armrest", uv_arm_body),
    }
    arm_pod_faces = {
        "north": ("armrest", uv_arm_front),
        "up": ("armrest", uv_arm_top),
        "down": ("armrest", uv_arm_body),
        "south": ("armrest", uv_arm_body),
        "east": ("armrest", uv_arm_body),
        "west": ("armrest", uv_arm_body),
    }

    # Rear support struts connecting bolsters up to the floating armrests
    m.box("arm_strut_left", 1.1, 8.4, 9.6, 3.2, 10.6, 12.6, "armrest", uvs={f: uv_arm_body for f in arm_bridge_faces})
    m.box("arm_strut_right", 12.8, 8.4, 9.6, 14.9, 10.6, 12.6, "armrest", uvs={f: uv_arm_body for f in arm_bridge_faces})

    # Horizontal armrest control decks
    m.box("arm_deck_left", 0.6, 10.2, 5.2, 3.5, 11.9, 12.8, arm_bridge_faces)
    m.box("arm_deck_right", 12.5, 10.2, 5.2, 15.4, 11.9, 12.8, arm_bridge_faces)

    # Upward-and-forward angled LCARS front command pods (iconic Picard armrests!)
    m.box(
        "arm_pod_left",
        0.4,
        10.0,
        1.1,
        3.6,
        12.1,
        5.8,
        arm_pod_faces,
        rot_axis="x",
        rot_angle=22.5,
        rot_origin=(2.0, 10.8, 5.4),
    )
    m.box(
        "arm_pod_right",
        12.4,
        10.0,
        1.1,
        15.6,
        12.1,
        5.8,
        arm_pod_faces,
        rot_axis="x",
        rot_angle=22.5,
        rot_origin=(14.0, 10.8, 5.4),
    )

    return m.to_dict()
