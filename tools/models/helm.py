#!/usr/bin/env python3
"""3D sci-fi computer pedestal + floating panoramic holographic HUD model for `skycraft:ship_helm`.

Reference DNA:
- Dark gunmetal / brushed titanium computer console bottom half with angled instrument deck,
  backlit cyan keypad clusters, twin telemetry sub-displays, and central nav-ball dial.
- Recessed holo-projector emitter lens bar with soft translucent cyan light cone.
- Curved 3-panel floating translucent cyan holographic visor screen:
  - Left wing: circular radar sweep with range rings & blips
  - Center panel: flight attitude / artificial horizon targeting reticle
  - Right wing: hull/shield emblem ring + segmented power & thrust gauges
"""

from __future__ import annotations

import math
from typing import Any

from model_kit import ModelBuilder

RGBA = tuple[int, int, int, int]

METAL_VOID: RGBA = (18, 24, 32, 255)
METAL_DEEP: RGBA = (30, 38, 50, 255)
METAL_MID: RGBA = (54, 68, 86, 255)
METAL_HI: RGBA = (104, 126, 150, 255)
BRONZE_DARK: RGBA = (112, 72, 38, 255)
BRONZE_MID: RGBA = (176, 118, 58, 255)
BRONZE_HI: RGBA = (224, 168, 96, 255)
CYAN_DIM: RGBA = (18, 96, 132, 255)
CYAN_MID: RGBA = (54, 206, 238, 255)
CYAN_BRIGHT: RGBA = (168, 248, 255, 255)
CYAN_CORE: RGBA = (228, 254, 255, 255)
CLEAR: RGBA = (0, 0, 0, 0)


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


def make_chassis_tex(size: int = 32) -> list[RGBA]:
    """Dark armored avionics chassis with machined bevels, server louvers, and cyan status LEDs."""

    def fn(x: int, y: int) -> RGBA:
        if x in (0, size - 1) or y in (0, size - 1):
            return METAL_VOID
        if x in (1, size - 2) or y in (1, size - 2):
            return METAL_HI if (x == 1 or y == 1) else METAL_DEEP
        # Recessed cooling vent louvers in middle band
        if 6 <= x <= 25 and 10 <= y <= 23:
            if y % 3 == 0:
                return METAL_VOID
            if y % 3 == 1:
                return METAL_DEEP
            return _shade(METAL_MID, 0.92)
        # Status LED row near top
        if y in (4, 5) and x in (6, 7, 10, 11, 20, 21, 24, 25):
            return CYAN_BRIGHT if x in (6, 10, 24) else CYAN_MID
        # Subtle bronze structural strip along bottom
        if y in (26, 27) and 3 <= x <= 28:
            return BRONZE_MID if y == 26 else BRONZE_DARK
        n = (_hash(x, y, 7) - 0.5) * 0.10
        return _shade(METAL_MID, 1.0 + n)

    return _grid(size, fn)


def make_trim_tex(size: int = 32) -> list[RGBA]:
    """Brushed titanium-gunmetal bezel with warm bronze edge inlay."""

    def fn(x: int, y: int) -> RGBA:
        if x in (0, size - 1) or y in (0, size - 1):
            return METAL_VOID
        if y in (2, 3):
            return BRONZE_HI if x % 8 < 4 else BRONZE_MID
        if y == 4:
            return BRONZE_DARK
        u = x / (size - 1)
        g = 0.45 + 0.55 * math.sin(u * math.pi)
        base = _lerp(METAL_DEEP, METAL_HI, g * 0.65)
        n = (_hash(x, y, 19) - 0.5) * 0.10
        return _shade(base, 1.0 + n)

    return _grid(size, fn)


def make_console_deck_tex(size: int = 64) -> list[RGBA]:
    """Captain's angled command desk: center nav-ball + switches, twin glowing sub-screens & keypads."""

    def fn(x: int, y: int) -> RGBA:
        # Outer dark frame
        if x <= 1 or x >= size - 2 or y <= 1 or y >= size - 2:
            return METAL_VOID
        if x == 2 or x == size - 3 or y == 2 or y == size - 3:
            return METAL_HI if y < size // 2 else METAL_DEEP

        # Center raised instrument column (x in 23..40)
        if 23 <= x <= 40:
            if x in (23, 40):
                return METAL_VOID
            if x in (24, 39):
                return METAL_HI
            # Three toggle switches at top (y in 8..16)
            if 8 <= y <= 16:
                for sx in (27, 31, 35):
                    if sx <= x <= sx + 2:
                        if y in (9, 10):
                            return CYAN_BRIGHT
                        if y in (11, 15):
                            return METAL_VOID
                        return METAL_MID
            # Central circular glowing nav-ball / helm dial (center 31.5, 34)
            cx, cy = 31.5, 35.0
            r = math.hypot(x - cx, y - cy)
            if 9.5 <= r <= 11.2:
                return METAL_HI if y < cy else METAL_VOID
            if 7.8 <= r < 9.5:
                return CYAN_MID if (abs(x - cx) < 1.2 or abs(y - cy) < 1.2) else CYAN_DIM
            if r < 7.8:
                if abs(x - cx) < 0.85 or abs(y - cy) < 0.85:
                    return CYAN_BRIGHT if r < 3.5 else CYAN_MID
                if 3.2 <= r <= 4.2:
                    return CYAN_BRIGHT
                return _lerp(CYAN_DIM, METAL_VOID, r / 8.5)
            # Lower status bar under dial
            if 51 <= y <= 55 and 27 <= x <= 36:
                return CYAN_MID if x % 2 == 0 else CYAN_DIM
            return METAL_DEEP

        # Mirror left/right side wings (lx in 3..22)
        lx = x if x < 23 else (size - 1 - x)
        # Upper mini telemetry display (lx in 6..20, y in 12..29)
        if 6 <= lx <= 20 and 12 <= y <= 29:
            if lx in (6, 20) or y in (12, 29):
                return CYAN_MID
            if lx in (7, 19) or y in (13, 28):
                return METAL_VOID
            # Mini radar / bar waveform inside sub-screen
            if x < 23:
                # Left sub-screen: mini compass + radar arc
                d = math.hypot(lx - 13.0, y - 20.5)
                if 4.0 <= d <= 5.0 or abs(lx - 13.0) < 0.8 or abs(y - 20.5) < 0.8:
                    return CYAN_BRIGHT if d < 2.2 else CYAN_MID
                return (14, 42, 62, 255)
            else:
                # Right sub-screen: power bar telemetry
                if y in (17, 21, 25) and 9 <= lx <= 17:
                    return CYAN_BRIGHT if lx <= 15 else CYAN_DIM
                return (14, 42, 62, 255)

        # Backlit cyan keypad cluster (lx in 6..20, y in 34..54)
        if 6 <= lx <= 20 and 34 <= y <= 54:
            if (lx - 6) % 4 in (0, 1, 2) and (y - 34) % 4 in (0, 1, 2):
                # Highlight selected keys brighter
                if (lx + y) % 7 == 0:
                    return CYAN_CORE
                if (lx * 3 + y) % 5 == 0:
                    return CYAN_BRIGHT
                return CYAN_MID
            return METAL_VOID

        # Subtle console surface bevel & rotary knob near outer edge
        if 4 <= lx <= 5 and 38 <= y <= 46:
            return BRONZE_MID if y % 2 == 0 else BRONZE_DARK
        n = (_hash(x, y, 31) - 0.5) * 0.08
        return _shade(METAL_DEEP, 1.0 + n)

    return _grid(size, fn)


def make_emitter_tex(size: int = 32) -> list[RGBA]:
    """Holo-projector optical lens bar with bright glowing cyan emission slit."""

    def fn(x: int, y: int) -> RGBA:
        if x in (0, size - 1) or y in (0, size - 1):
            return METAL_VOID
        if 11 <= y <= 20 and 3 <= x <= 28:
            if y in (11, 20) or x in (3, 28):
                return BRONZE_MID
            if 14 <= y <= 17:
                return CYAN_CORE
            return CYAN_BRIGHT
        return METAL_DEEP if (x + y) % 4 == 0 else METAL_MID

    return _grid(size, fn)


def _holo_shell_alpha(x: int, y: int, size: int, open_left: bool, open_right: bool) -> tuple[bool, bool]:
    """Returns `(inside_chamfered_panel, is_outer_border)` for the holographic visor shape."""
    # Chamfered sci-fi bezel corners + notched top/bottom lip matching the reference HUD!
    pad_x = 2
    pad_y = 4
    left_edge = 0 if open_left else pad_x
    right_edge = (size - 1) if open_right else (size - 1 - pad_x)
    top_edge = pad_y
    bot_edge = size - 1 - pad_y

    if x < left_edge or x > right_edge or y < top_edge or y > bot_edge:
        return (False, False)

    # Corner chamfers on closed outer sides
    chamfer = 8
    if not open_left:
        if (x - left_edge) + (y - top_edge) < chamfer:
            return (False, False)
        if (x - left_edge) + (bot_edge - y) < chamfer:
            return (False, False)
        # Mid-side tech notch (like Ref's iconic indented left/right HUD ears!)
        if 20 <= y <= 43 and x < left_edge + 3:
            return (False, False)
    if not open_right:
        if (right_edge - x) + (y - top_edge) < chamfer:
            return (False, False)
        if (right_edge - x) + (bot_edge - y) < chamfer:
            return (False, False)
        if 20 <= y <= 43 and x > right_edge - 3:
            return (False, False)

    # Border check: any 4-neighbor outside -> crisp glowing cyan outline
    def inside_raw(px: int, py: int) -> bool:
        if px < left_edge or px > right_edge or py < top_edge or py > bot_edge:
            return False
        if not open_left:
            if (px - left_edge) + (py - top_edge) < chamfer:
                return False
            if (px - left_edge) + (bot_edge - py) < chamfer:
                return False
            if 20 <= py <= 43 and px < left_edge + 3:
                return False
        if not open_right:
            if (right_edge - px) + (py - top_edge) < chamfer:
                return False
            if (right_edge - px) + (bot_edge - py) < chamfer:
                return False
            if 20 <= py <= 43 and px > right_edge - 3:
                return False
        return True

    border = False
    for dx, dy in ((-1, 0), (1, 0), (0, -1), (0, 1), (-2, 0), (2, 0), (0, -2), (0, 2)):
        if not inside_raw(x + dx, y + dy):
            # Don't draw a hard vertical divider line across open inner seams
            if open_left and x + dx < 0:
                continue
            if open_right and x + dx >= size:
                continue
            border = True
            break
    return (True, border)


def _holo_bg(x: int, y: int) -> RGBA:
    """Translucent cyan glass tint with delicate holographic scanlines."""
    scan = 18 if y % 3 == 0 else 0
    return (36, 178, 218, 52 + scan)


def make_holo_center_tex(size: int = 64) -> list[RGBA]:
    """Center floating holo HUD: artificial horizon & targeting reticle (Ref center)."""
    cx, cy = (size - 1) * 0.5, (size - 1) * 0.5

    def fn(x: int, y: int) -> RGBA:
        inside, border = _holo_shell_alpha(x, y, size, open_left=True, open_right=True)
        if not inside:
            return CLEAR
        if border:
            return (126, 240, 255, 228)

        dx, dy = x - cx, y - cy
        r = math.hypot(dx, dy)

        # Outer curved pitch-ladder arcs (left & right brackets around center reticle)
        if 20.5 <= r <= 22.3 and abs(dx) > 12.0 and abs(dy) < 15.0:
            return (92, 232, 255, 220)
        # Main reticle ring
        if 12.2 <= r <= 13.8:
            return (148, 248, 255, 240)
        # Inner ring
        if 4.2 <= r <= 5.4:
            return (196, 252, 255, 245)
        # Crosshair ticks
        if abs(dy) < 0.85 and (6.0 <= abs(dx) <= 17.0):
            return (132, 242, 255, 230)
        if abs(dx) < 0.85 and (6.0 <= abs(dy) <= 17.0):
            return (132, 242, 255, 230)
        # Diagonal center tick marks
        if abs(abs(dx) - abs(dy)) < 0.9 and 6.5 <= r <= 10.5:
            return (104, 228, 250, 200)
        # Center pip
        if r < 1.8:
            return (232, 255, 255, 255)
        # Top heading compass ticks
        if y in (8, 9) and x % 6 == 0:
            return (120, 238, 255, 210)
        if y == 10 and 8 <= x <= size - 9:
            return (74, 212, 242, 145)
        return _holo_bg(x, y)

    return _grid(size, fn)


def make_holo_left_tex(size: int = 64) -> list[RGBA]:
    """Left floating holo wing: circular radar sweep with range rings & glowing blips (Ref left)."""
    cx, cy = 33.5, 32.0

    def fn(x: int, y: int) -> RGBA:
        inside, border = _holo_shell_alpha(x, y, size, open_left=False, open_right=True)
        if not inside:
            return CLEAR
        if border:
            return (126, 240, 255, 228)

        dx, dy = x - cx, y - cy
        r = math.hypot(dx, dy)
        ang = math.atan2(dy, dx)  # -pi..pi

        # Radar outer ring & concentric range circles
        if 17.8 <= r <= 19.4:
            return (148, 248, 255, 240)
        if 11.4 <= r <= 12.6 or 5.4 <= r <= 6.4:
            return (82, 220, 246, 175)
        # Crosshair grid inside radar
        if r < 18.0 and (abs(dx) < 0.7 or abs(dy) < 0.7):
            return (74, 206, 236, 140)
        # Bright target blips
        for bx, by in ((38.0, 21.0), (43.0, 27.0), (26.0, 38.0), (29.0, 42.0)):
            if math.hypot(x - bx, y - by) < 1.8:
                return (236, 255, 255, 255)
        # Glowing radar sweep wedge in upper-right quadrant (-1.45..-0.45 rad)
        if r < 17.8 and -1.45 <= ang <= -0.42:
            lead = (ang - (-1.45)) / 1.03
            if lead > 0.90:
                return (206, 254, 255, 245)
            a = _clamp8(80 + 135 * (lead ** 1.4))
            return (86, 234, 255, a)
        return _holo_bg(x, y)

    return _grid(size, fn)


def make_holo_right_tex(size: int = 64) -> list[RGBA]:
    """Right floating holo wing: shield integrity ring + segmented power/thrust gauges (Ref right)."""
    cx, cy = 30.0, 24.5

    def fn(x: int, y: int) -> RGBA:
        inside, border = _holo_shell_alpha(x, y, size, open_left=True, open_right=False)
        if not inside:
            return CLEAR
        if border:
            return (126, 240, 255, 228)

        dx, dy = x - cx, y - cy
        r = math.hypot(dx, dy)
        ang = math.atan2(dy, dx)

        # Outer circular shield/hull gauge arc (~75% charged bright cyan glow)
        if 11.2 <= r <= 14.0:
            if -1.6 <= ang <= 2.3:
                return (148, 250, 255, 245)
            return (54, 174, 208, 125)
        # Shield emblem silhouette inside the ring
        sx = abs(dx)
        if -6.0 <= dy <= 6.5:
            shield_w = 5.6 if dy < 1.0 else max(0.0, 5.6 * (1.0 - (dy - 1.0) / 6.0))
            if sx <= shield_w:
                if abs(sx - shield_w) < 1.2 or dy < -4.8:
                    return (218, 254, 255, 250)
                return (74, 218, 248, 170)

        # Two horizontal segmented telemetry bar gauges along bottom (y in 43..54)
        for gy, fill_x in ((44, 44), (50, 36)):
            if gy <= y <= gy + 4 and 10 <= x <= 50:
                if y in (gy, gy + 4) or x in (10, 50):
                    return (104, 232, 252, 210)
                if x <= fill_x and (x - 10) % 3 != 0:
                    return (176, 252, 255, 240)
                return (34, 126, 158, 95)

        return _holo_bg(x, y)

    return _grid(size, fn)


def make_beam_tex(size: int = 32) -> list[RGBA]:
    """Soft translucent cyan holographic projector light cone."""

    def fn(x: int, y: int) -> RGBA:
        # y=size-1 is emitter lens (bright), y=0 is screen bottom (fades out)
        v = (y + 0.5) / size  # 0 at top, 1 at bottom emitter
        u = abs((x + 0.5) / size - 0.5) * 2.0
        # Cone narrows slightly at bottom and widens upward
        half = 0.62 + 0.36 * (1.0 - v)
        if u > half:
            return CLEAR
        edge = max(0.0, 1.0 - (u / half) ** 1.6)
        streak = 0.72 + 0.28 * math.sin(x * 1.4)
        a = _clamp8(125.0 * (v ** 0.75) * edge * streak)
        if a < 8:
            return CLEAR
        rgb = _lerp(CYAN_MID, CYAN_CORE, v * 0.65)
        return (rgb[0], rgb[1], rgb[2], a)

    return _grid(size, fn)


def generate_helm_textures() -> dict[str, tuple[int, list[RGBA]]]:
    """Returns `{rel_path: (size, pixels)}` for the 3D holographic Ship Helm."""
    return {
        "block/ship_helm_chassis": (32, make_chassis_tex(32)),
        "block/ship_helm_trim": (32, make_trim_tex(32)),
        "block/ship_helm_console": (64, make_console_deck_tex(64)),
        "block/ship_helm_emitter": (32, make_emitter_tex(32)),
        "block/ship_helm_holo_center": (64, make_holo_center_tex(64)),
        "block/ship_helm_holo_left": (64, make_holo_left_tex(64)),
        "block/ship_helm_holo_right": (64, make_holo_right_tex(64)),
        "block/ship_helm_beam": (32, make_beam_tex(32)),
    }


def build_ship_helm_model() -> dict[str, Any]:
    """Builds the 3D Ship Helm (`facing=north`: captain stands on -Z looking toward +Z)."""
    m = ModelBuilder(
        {
            "particle": "skycraft:block/ship_helm_chassis",
            "chassis": "skycraft:block/ship_helm_chassis",
            "trim": "skycraft:block/ship_helm_trim",
            "console": "skycraft:block/ship_helm_console",
            "emitter": "skycraft:block/ship_helm_emitter",
            "holo_c": "skycraft:block/ship_helm_holo_center",
            "holo_l": "skycraft:block/ship_helm_holo_left",
            "holo_r": "skycraft:block/ship_helm_holo_right",
            "beam": "skycraft:block/ship_helm_beam",
        },
        ambientocclusion=False,
        render_type="translucent",
    )

    # 1. Armored floor pedestal plinth (Y=0..2.2)
    m.box("base_plinth", 1.2, 0.0, 2.2, 14.8, 1.4, 14.8, "trim")
    m.box("base_step", 2.0, 1.4, 3.2, 14.0, 2.4, 14.2, "chassis")

    # 2. Computer server / avionics torso core (Y=2.4..6.8)
    m.box("core_tower", 3.0, 2.4, 4.4, 13.0, 6.8, 13.8, "chassis")
    # Armored side cheek shrouds flanking the core
    m.box("side_cheek_l", 1.4, 2.0, 4.0, 3.2, 7.2, 13.6, "trim")
    m.box("side_cheek_r", 12.8, 2.0, 4.0, 14.6, 7.2, 13.6, "trim")
    # Rear heat-sink radiator fins (facing +Z, away from captain)
    for fx in (4.0, 6.5, 9.0, 11.5):
        m.box(f"rear_fin_{int(fx)}", fx, 2.6, 13.6, fx + 1.0, 6.8, 14.8, "trim")

    # 3. Sloped Captain's Command Desk (-22.5° around X so the display slopes toward -Z!)
    #    Flip V (16 -> 0) on `up` so switches & sub-screens sit at the upper edge (+Z) and
    #    backlit keypads sit closest to the captain's hands (-Z), matching the reference!
    desk_uvs = {
        "up": [16.0, 16.0, 0.0, 0.0],
        "north": [0.0, 12.0, 16.0, 16.0],
    }
    m.box(
        "command_desk",
        1.2,
        6.2,
        2.0,
        14.8,
        8.0,
        11.4,
        {
            "up": "console",
            "down": "chassis",
            "north": "trim",
            "south": "chassis",
            "west": "trim",
            "east": "trim",
        },
        uvs=desk_uvs,
        rot_axis="x",
        rot_angle=-22.5,
        rot_origin=(8.0, 7.2, 7.0),
    )
    # Center raised instrument spine on the desk (matching Ref's center nav-ball housing)
    m.box(
        "center_spine",
        6.0,
        7.85,
        3.2,
        10.0,
        8.65,
        11.0,
        {
            "up": ("console", [10.25, 14.5, 5.75, 1.5]),
            "north": "trim",
            "south": "trim",
            "west": "trim",
            "east": "trim",
            "down": "chassis",
        },
        rot_axis="x",
        rot_angle=-22.5,
        rot_origin=(8.0, 7.2, 7.0),
    )
    # Twin side cockpit armrest/throttle pods
    m.box("pod_left", 0.2, 5.4, 2.6, 1.8, 7.6, 10.4, "trim")
    m.box("pod_right", 14.2, 5.4, 2.6, 15.8, 7.6, 10.4, "trim")

    # 4. Holo-Projector Emitter Lens Bar at rear top edge of console (Y=8.1..9.3, z=9.4..13.2)
    m.box(
        "projector_housing",
        2.4,
        8.0,
        9.4,
        13.6,
        9.2,
        13.2,
        {
            "up": "emitter",
            "down": "chassis",
            "north": "trim",
            "south": "chassis",
            "west": "trim",
            "east": "trim",
        },
    )
    m.box(
        "projector_lens_glow",
        3.4,
        9.15,
        10.4,
        12.6,
        9.45,
        12.1,
        "emitter",
        uvs={"up": [1.5, 5.5, 14.5, 10.5]},
        shade=False,
    )

    # 5. Translucent cyan projection light-cone connecting emitter lens to the floating HUD
    beam_faces = {
        "north": ("beam", [0.0, 0.0, 16.0, 16.0]),
        "south": ("beam", [0.0, 0.0, 16.0, 16.0]),
    }
    m.box(
        "holo_beam_front",
        3.2,
        9.4,
        10.9,
        12.8,
        11.2,
        11.0,
        beam_faces,
        rot_axis="x",
        rot_angle=-22.5,
        rot_origin=(8.0, 9.4, 11.2),
        shade=False,
    )
    m.box(
        "holo_beam_back",
        3.2,
        9.4,
        11.5,
        12.8,
        11.2,
        11.6,
        beam_faces,
        rot_axis="x",
        rot_angle=22.5,
        rot_origin=(8.0, 9.4, 11.2),
        shade=False,
    )

    # 6. Floating Curved 3-Panel Panoramic Holographic Screen (Y=10.6..17.6!)
    #    - Center panel at x=4.5..11.5, z=11.15..11.35 (facing -Z toward captain!)
    #    - Left wing (from captain's view looking toward +Z, left is +X! Wait:
    #      Captain stands at -Z looking toward +Z:
    #      Captain's RIGHT is -X (West), Captain's LEFT is +X (East)!
    #      So `holo_l` (radar) goes on +X (x=11.45..17.6) angled +22.5° forward toward -Z,
    #      and `holo_r` (shield+bars) goes on -X (x=-1.6..4.55) angled -22.5° forward toward -Z!
    #      Check `north` face UV orientation: in MC `north` face reads left-to-right from +X to -X!
    #      So from the captain's POV looking from -Z toward +Z:
    #      +X is on the captain's LEFT, and -X is on the captain's RIGHT!)
    full_uv = [0.0, 0.0, 16.0, 16.0]
    mirror_uv = [16.0, 0.0, 0.0, 16.0]

    m.box(
        "holo_screen_center",
        4.5,
        10.6,
        11.15,
        11.5,
        17.6,
        11.35,
        {
            "north": ("holo_c", full_uv),
            "south": ("holo_c", mirror_uv),
        },
        shade=False,
    )
    # Captain's LEFT wing (+X side, Radar display) curving FORWARD around captain toward -Z
    m.box(
        "holo_screen_left",
        11.45,
        10.6,
        11.15,
        17.65,
        17.6,
        11.35,
        {
            "north": ("holo_l", full_uv),
            "south": ("holo_l", mirror_uv),
        },
        rot_axis="y",
        rot_angle=-22.5,
        rot_origin=(11.5, 14.0, 11.25),
        shade=False,
    )
    # Captain's RIGHT wing (-X side, Shield + Power Bars) curving FORWARD around captain toward -Z
    m.box(
        "holo_screen_right",
        -1.65,
        10.6,
        11.15,
        4.55,
        17.6,
        11.35,
        {
            "north": ("holo_r", full_uv),
            "south": ("holo_r", mirror_uv),
        },
        rot_axis="y",
        rot_angle=22.5,
        rot_origin=(4.5, 14.0, 11.25),
        shade=False,
    )

    return m.to_dict()
