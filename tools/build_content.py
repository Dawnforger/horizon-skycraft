#!/usr/bin/env python3
"""Generate 100% original cohesive art & MC 26.4.1 data for Horizon Skycraft.

Palette: warm brass, dark oak timber, stitched cream canvas, riveted iron, glowing cyan aether.
Zero Mojang assets, zero external jar dependencies.
"""

from __future__ import annotations

import json
import pathlib
import struct
import sys
import zlib

TOOLS_DIR = pathlib.Path(__file__).resolve().parent
if str(TOOLS_DIR) not in sys.path:
    sys.path.insert(0, str(TOOLS_DIR))

from models.helm import build_ship_helm_model, generate_helm_textures
from models.portal import generate_portal_textures
from models.portal_gen import build_portal_generator_model, generate_portal_gen_textures
from models.seat import build_pilot_seat_model, generate_pilot_seat_textures
from models.thrusters import THRUSTER_BUILDERS, generate_thruster_textures

ROOT = pathlib.Path(__file__).resolve().parent.parent
MOD_DIR = ROOT / "mod"
ASSETS = MOD_DIR / "assets" / "skycraft"
MC_ATLAS = MOD_DIR / "assets" / "minecraft" / "atlases"
DATA = MOD_DIR / "data" / "skycraft"
MC_TAGS = MOD_DIR / "data" / "minecraft" / "tags" / "block"


def write_png(path: pathlib.Path, size: int, pixels: list[tuple[int, int, int, int]]) -> None:
    """Write an RGBA PNG using only stdlib zlib/struct."""
    path.parent.mkdir(parents=True, exist_ok=True)
    raw = bytearray()
    for y in range(size):
        raw.append(0)
        for x in range(size):
            r, g, b, a = pixels[y * size + x]
            raw.extend((r, g, b, a))

    def chunk(ctype: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(ctype + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + ctype + data + struct.pack(">I", crc)

    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")
    path.write_bytes(png)


def write_json(path: pathlib.Path, obj: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(obj, indent=2) + "\n", encoding="utf-8")


# Cohesive Skycraft palette (RGBA)
OAK_DARK = (86, 56, 33, 255)
OAK_MID = (115, 76, 44, 255)
OAK_LIGHT = (145, 98, 58, 255)
BRASS_DARK = (138, 97, 34, 255)
BRASS_MID = (188, 141, 56, 255)
BRASS_BRIGHT = (227, 189, 98, 255)
CANVAS_DARK = (196, 181, 148, 255)
CANVAS_MID = (226, 214, 186, 255)
CANVAS_LIGHT = (242, 234, 214, 255)
IRON_DARK = (58, 64, 74, 255)
IRON_MID = (92, 100, 114, 255)
IRON_LIGHT = (136, 146, 160, 255)
GLASS_DARK = (72, 120, 142, 255)
GLASS_LIGHT = (150, 208, 224, 255)
AETHER_DEEP = (26, 128, 152, 255)
AETHER_MID = (64, 198, 214, 255)
AETHER_CORE = (168, 248, 255, 255)
FIRE_DARK = (188, 64, 24, 255)
FIRE_BRIGHT = (255, 184, 62, 255)
CLEAR = (0, 0, 0, 0)


def px_grid(fn) -> list[tuple[int, int, int, int]]:
    return [fn(x, y) for y in range(16) for x in range(16)]


def make_timber_brass_border(x: int, y: int) -> tuple[int, int, int, int]:
    if x in (0, 15) or y in (0, 15):
        return BRASS_DARK
    if x in (1, 14) or y in (1, 14):
        if (x in (1, 14) and y in (1, 14)):
            return BRASS_BRIGHT
        return BRASS_MID
    if y % 4 == 0:
        return OAK_DARK
    return OAK_LIGHT if (x + y) % 5 == 0 else OAK_MID


def make_helm_front(x: int, y: int) -> tuple[int, int, int, int]:
    base = make_timber_brass_border(x, y)
    cx, cy = x - 7.5, y - 7.5
    dist2 = cx * cx + cy * cy
    if 18.0 <= dist2 <= 28.0:
        return BRASS_BRIGHT if (x + y) % 3 == 0 else BRASS_MID
    if dist2 <= 4.0:
        return AETHER_MID if dist2 <= 1.5 else BRASS_BRIGHT
    if abs(cx) < 0.8 and dist2 < 24.0:
        return BRASS_DARK
    if abs(cy) < 0.8 and dist2 < 24.0:
        return BRASS_DARK
    if abs(abs(cx) - abs(cy)) < 0.9 and dist2 < 22.0:
        return BRASS_MID
    return base


def make_helm_top(x: int, y: int) -> tuple[int, int, int, int]:
    base = make_timber_brass_border(x, y)
    cx, cy = x - 7.5, y - 7.5
    d2 = cx * cx + cy * cy
    if 12.0 <= d2 <= 20.0:
        return BRASS_MID
    if d2 < 12.0:
        if abs(cx) < 1.0 and cy < 0:
            return AETHER_CORE
        return IRON_DARK if d2 > 6.0 else IRON_MID
    return base


def make_balloon(x: int, y: int) -> tuple[int, int, int, int]:
    # Stitched cream canvas with brass corner straps and subtle seam shading
    if x in (0, 15) or y in (0, 15):
        return BRASS_DARK if (x + y) % 4 == 0 else CANVAS_DARK
    if x in (7, 8) and y % 2 == 0:
        return BRASS_MID
    if y in (7, 8) and x % 2 == 0:
        return CANVAS_DARK
    stripe = (x // 4) % 2 == 0
    if (x in (2, 13) or y in (2, 13)) and (x + y) % 2 == 0:
        return CANVAS_DARK
    return CANVAS_LIGHT if stripe and (x + y) % 3 != 0 else CANVAS_MID


def make_propeller_front(x: int, y: int) -> tuple[int, int, int, int]:
    if x in (0, 15) or y in (0, 15):
        return BRASS_DARK
    if x in (1, 14) or y in (1, 14):
        return BRASS_MID
    cx, cy = x - 7.5, y - 7.5
    d2 = cx * cx + cy * cy
    if d2 <= 5.5:
        return BRASS_BRIGHT if d2 <= 2.0 else BRASS_MID
    if abs(cx) <= 2.0 and abs(cy) >= 2.0:
        return OAK_LIGHT if cx < 0 else OAK_MID
    if abs(cy) <= 2.0 and abs(cx) >= 2.0:
        return OAK_LIGHT if cy < 0 else OAK_MID
    return IRON_DARK


def make_propeller_side(x: int, y: int) -> tuple[int, int, int, int]:
    if x in (0, 15) or y in (0, 15):
        return IRON_DARK
    if x in (1, 14):
        return BRASS_MID
    if y in (6, 7, 8, 9):
        return BRASS_BRIGHT if y in (7, 8) else BRASS_DARK
    return IRON_LIGHT if (x + y) % 6 == 0 else IRON_MID


def make_thruster_front(x: int, y: int) -> tuple[int, int, int, int]:
    if x in (0, 15) or y in (0, 15):
        return IRON_DARK
    if x in (1, 14) or y in (1, 14):
        return BRASS_MID
    cx, cy = x - 7.5, y - 7.5
    d2 = cx * cx + cy * cy
    if d2 <= 4.5:
        return AETHER_CORE
    if d2 <= 13.0:
        return AETHER_MID
    if d2 <= 22.0:
        return AETHER_DEEP
    return IRON_MID if (x + y) % 2 == 0 else IRON_DARK


def make_thruster_side(x: int, y: int) -> tuple[int, int, int, int]:
    if x in (0, 15) or y in (0, 15):
        return IRON_DARK
    if x in (1, 14) or y in (1, 14):
        return IRON_LIGHT
    if y in (6, 7, 8, 9) and 3 <= x <= 12:
        return AETHER_CORE if y in (7, 8) and 5 <= x <= 10 else AETHER_MID
    if x in (2, 13) and y in (3, 12):
        return BRASS_BRIGHT
    return IRON_MID


def make_boiler_front(lit: bool):
    def fn(x: int, y: int) -> tuple[int, int, int, int]:
        if x in (0, 15) or y in (0, 15):
            return IRON_DARK
        if x in (1, 14) or y in (1, 14):
            return IRON_LIGHT if (x == 1 or y == 1) else IRON_MID
        if 3 <= x <= 12 and 7 <= y <= 13:
            if y == 7 or x in (3, 12) or y == 13:
                return BRASS_DARK
            if lit:
                return FIRE_BRIGHT if (x + y) % 2 == 0 and y >= 9 else FIRE_DARK
            return IRON_DARK
        if 4 <= x <= 6 and 2 <= y <= 4:
            return BRASS_BRIGHT if lit else GLASS_DARK
        if 9 <= x <= 11 and 2 <= y <= 4:
            return AETHER_CORE if lit else GLASS_LIGHT
        return IRON_MID
    return fn


def make_boiler_side(x: int, y: int) -> tuple[int, int, int, int]:
    if x in (0, 15) or y in (0, 15):
        return IRON_DARK
    if x in (3, 12) and y in (3, 12):
        return BRASS_BRIGHT
    if y in (7, 8):
        return BRASS_MID
    return IRON_LIGHT if (x == 1 or y == 1) else IRON_MID


def make_ballast(x: int, y: int) -> tuple[int, int, int, int]:
    if x in (0, 15) or y in (0, 15):
        return IRON_DARK
    if x in (1, 14) or y in (1, 14):
        return BRASS_MID
    if 3 <= x <= 12 and 3 <= y <= 12:
        if y >= 8:
            return AETHER_MID if (x + y) % 3 != 0 else AETHER_DEEP
        return GLASS_LIGHT if (x + y) % 4 == 0 else GLASS_DARK
    return IRON_MID


def make_mooring(x: int, y: int) -> tuple[int, int, int, int]:
    if y in (0, 1, 2):
        return BRASS_BRIGHT if (x + y) % 3 == 0 else BRASS_MID
    if y in (3, 12):
        return BRASS_DARK
    if x in (0, 15) or y == 15:
        return OAK_DARK
    return OAK_LIGHT if (x in (5, 6, 10)) else OAK_MID


def make_capacitor_side(x: int, y: int) -> tuple[int, int, int, int]:
    if x in (0, 15) or y in (0, 15):
        return IRON_DARK
    if (x in (1, 2, 13, 14) and y in (1, 2, 13, 14)):
        return BRASS_BRIGHT if (x in (1, 14) and y in (1, 14)) else BRASS_MID
    if x in (1, 14) or y in (1, 14):
        return IRON_LIGHT if (x == 1 or y == 1) else IRON_MID
    # Twin vertical glowing cyan energy gauge bars
    if x in (4, 5, 6, 9, 10, 11) and 3 <= y <= 12:
        if x in (5, 10) and 4 <= y <= 11:
            return AETHER_CORE if y % 3 != 0 else AETHER_MID
        return AETHER_DEEP if y in (3, 12) else AETHER_MID
    if x in (7, 8):
        return BRASS_DARK if y % 3 == 0 else IRON_DARK
    return IRON_MID


def make_capacitor_top(x: int, y: int) -> tuple[int, int, int, int]:
    if x in (0, 15) or y in (0, 15):
        return IRON_DARK
    if x in (1, 14) or y in (1, 14):
        return BRASS_MID
    cx, cy = x - 7.5, y - 7.5
    d2 = cx * cx + cy * cy
    if d2 <= 5.0:
        return AETHER_CORE if d2 <= 2.0 else AETHER_MID
    if 9.0 <= d2 <= 18.0:
        return BRASS_BRIGHT if (x + y) % 2 == 0 else BRASS_DARK
    if abs(cx) < 1.0 or abs(cy) < 1.0:
        return IRON_LIGHT
    return IRON_DARK if (x + y) % 2 == 0 else IRON_MID


def make_rcs_gyro(x: int, y: int) -> tuple[int, int, int, int]:
    if x in (0, 15) or y in (0, 15):
        return IRON_DARK
    if x in (1, 14) or y in (1, 14):
        return IRON_MID
    cx, cy = x - 7.5, y - 7.5
    d2 = cx * cx + cy * cy
    # Glowing stabilizer core
    if d2 <= 4.0:
        return AETHER_CORE if d2 <= 1.5 else AETHER_MID
    # Nested brass gimbal ring
    if 15.0 <= d2 <= 26.0:
        return BRASS_BRIGHT if (x + y) % 3 == 0 else BRASS_MID
    # Crossed gimbal axles
    if abs(cx) <= 0.8 and d2 <= 26.0:
        return BRASS_DARK
    if abs(cy) <= 0.8 and d2 <= 26.0:
        return BRASS_DARK
    # Inner dark recess
    if d2 < 15.0:
        return IRON_DARK
    # Corner rivets
    if x in (2, 13) and y in (2, 13):
        return BRASS_BRIGHT
    return IRON_LIGHT if (x + y) % 5 == 0 else IRON_MID


def make_wrench(x: int, y: int) -> tuple[int, int, int, int]:
    # Diagonal brass shipwright wrench
    if 1 <= x <= 6 and 1 <= y <= 6:
        if (x + y) >= 5 and abs(x - y) <= 2:
            if x <= 3 and y <= 3:
                return CLEAR
            return BRASS_BRIGHT if (x + y) == 6 else BRASS_MID
    if abs(x - y) <= 1 and 5 <= x <= 13 and 5 <= y <= 13:
        return BRASS_DARK if x > y else BRASS_MID
    if 11 <= x <= 14 and 11 <= y <= 14 and abs(x - y) <= 1:
        return OAK_DARK
    return CLEAR


# Tier 2 Ion & Tier 3 Plasma palettes
ION_DEEP = (26, 62, 168, 255)
ION_MID = (76, 152, 255, 255)
ION_CORE = (210, 240, 255, 255)
PLASMA_DEEP = (118, 24, 156, 255)
PLASMA_MID = (218, 76, 245, 255)
PLASMA_CORE = (255, 238, 196, 255)
REDSTONE_DARK = (146, 18, 20, 255)
REDSTONE_BRIGHT = (255, 62, 46, 255)


def make_ion_thruster_front(x: int, y: int) -> tuple[int, int, int, int]:
    if x in (0, 15) or y in (0, 15):
        return IRON_DARK
    if x in (1, 14) or y in (1, 14):
        return IRON_LIGHT
    cx, cy = x - 7.5, y - 7.5
    d2 = cx * cx + cy * cy
    if d2 <= 3.5:
        return ION_CORE
    if d2 <= 10.5:
        return ION_MID
    if d2 <= 18.0:
        return BRASS_DARK if (x + y) % 3 == 0 else IRON_DARK
    if d2 <= 28.0:
        return ION_DEEP if (x + y) % 2 == 0 else ION_MID
    return IRON_DARK


def make_ion_thruster_side(x: int, y: int) -> tuple[int, int, int, int]:
    if x in (0, 15) or y in (0, 15):
        return IRON_DARK
    if x in (1, 14) or y in (1, 14):
        return IRON_LIGHT
    if y in (4, 5, 10, 11) and 2 <= x <= 13:
        return ION_MID if x % 2 == 0 else ION_DEEP
    if y in (7, 8) and 3 <= x <= 12:
        return ION_CORE if 5 <= x <= 10 else ION_MID
    if x in (2, 13) and y in (2, 13):
        return BRASS_MID
    return IRON_MID


def make_plasma_thruster_front(x: int, y: int) -> tuple[int, int, int, int]:
    if x in (0, 15) or y in (0, 15):
        return BRASS_DARK
    if x in (1, 14) or y in (1, 14):
        return BRASS_BRIGHT if (x + y) % 2 == 0 else BRASS_MID
    cx, cy = x - 7.5, y - 7.5
    d2 = cx * cx + cy * cy
    if d2 <= 4.5:
        return PLASMA_CORE
    if d2 <= 12.0:
        return PLASMA_MID
    if d2 <= 20.0:
        return PLASMA_DEEP
    if d2 <= 28.0:
        return BRASS_BRIGHT if (x + y) % 4 == 0 else IRON_DARK
    return IRON_DARK


def make_plasma_thruster_side(x: int, y: int) -> tuple[int, int, int, int]:
    if x in (0, 15) or y in (0, 15):
        return BRASS_DARK
    if x in (1, 14) or y in (1, 14):
        return BRASS_MID
    if y in (5, 6, 7, 8, 9, 10) and 3 <= x <= 12:
        if y in (7, 8) and 5 <= x <= 10:
            return PLASMA_CORE
        return PLASMA_MID if (x + y) % 2 == 0 else PLASMA_DEEP
    if x in (2, 13):
        return BRASS_BRIGHT if y in (4, 11) else IRON_DARK
    return IRON_MID


def make_signal_link(x: int, y: int) -> tuple[int, int, int, int]:
    # Brass-and-slate transmitter card with redstone crystal & antenna
    if x in (7, 8) and 1 <= y <= 4:
        return REDSTONE_BRIGHT if y == 1 else IRON_LIGHT
    if x in (6, 9) and y == 2:
        return REDSTONE_BRIGHT if x == 6 else REDSTONE_DARK
    if 3 <= x <= 12 and 4 <= y <= 14:
        if x in (3, 12) or y in (4, 14):
            return BRASS_DARK
        if x in (4, 11) or y in (5, 13):
            return BRASS_BRIGHT if (x + y) % 4 == 0 else BRASS_MID
        if 6 <= x <= 9 and 7 <= y <= 10:
            if x in (7, 8) and y in (8, 9):
                return REDSTONE_BRIGHT
            return REDSTONE_DARK
        if y == 12 and x in (6, 9):
            return AETHER_CORE if x == 6 else AETHER_MID
        return IRON_DARK
    return CLEAR


def emit_block_cube_bottom_top(name: str, top: str, side: str) -> None:
    write_json(
        ASSETS / "models" / "block" / f"{name}.json",
        {
            "parent": "minecraft:block/cube_bottom_top",
            "textures": {
                "top": f"skycraft:block/{top}",
                "bottom": f"skycraft:block/{top}",
                "side": f"skycraft:block/{side}",
            },
        },
    )
    write_json(
        ASSETS / "blockstates" / f"{name}.json",
        {"variants": {"": {"model": f"skycraft:block/{name}"}}},
    )
    write_json(
        ASSETS / "items" / f"{name}.json",
        {"model": {"type": "minecraft:model", "model": f"skycraft:block/{name}"}},
    )


def emit_block_cube_all(name: str, tex: str) -> None:
    write_json(
        ASSETS / "models" / "block" / f"{name}.json",
        {"parent": "minecraft:block/cube_all", "textures": {"all": f"skycraft:block/{tex}"}},
    )
    write_json(
        ASSETS / "blockstates" / f"{name}.json",
        {"variants": {"": {"model": f"skycraft:block/{name}"}}},
    )
    write_json(
        ASSETS / "items" / f"{name}.json",
        {"model": {"type": "minecraft:model", "model": f"skycraft:block/{name}"}},
    )


def emit_block_horizontal(name: str, front: str, side: str, top: str, lit_front: str | None = None) -> None:
    def model(mname: str, fr: str) -> None:
        write_json(
            ASSETS / "models" / "block" / f"{mname}.json",
            {
                "parent": "minecraft:block/orientable",
                "textures": {
                    "top": f"skycraft:block/{top}",
                    "front": f"skycraft:block/{fr}",
                    "side": f"skycraft:block/{side}",
                },
            },
        )

    model(name, front)
    if lit_front:
        model(f"{name}_lit", lit_front)

    rot = {"north": 0, "east": 90, "south": 180, "west": 270}
    variants = {}
    for d, y in rot.items():
        if lit_front:
            variants[f"facing={d},lit=false"] = {"model": f"skycraft:block/{name}", "y": y}
            variants[f"facing={d},lit=true"] = {"model": f"skycraft:block/{name}_lit", "y": y}
        else:
            variants[f"facing={d}"] = {"model": f"skycraft:block/{name}", "y": y}

    write_json(ASSETS / "blockstates" / f"{name}.json", {"variants": variants})
    write_json(
        ASSETS / "items" / f"{name}.json",
        {"model": {"type": "minecraft:model", "model": f"skycraft:block/{name}"}},
    )


def emit_block_6way(name: str, front: str, side: str) -> None:
    write_json(
        ASSETS / "models" / "block" / f"{name}.json",
        {
            "parent": "minecraft:block/cube_bottom_top",
            "textures": {
                "top": f"skycraft:block/{front}",
                "bottom": f"skycraft:block/{side}",
                "side": f"skycraft:block/{side}",
            },
        },
    )
    variants = {
        "facing=up": {"model": f"skycraft:block/{name}"},
        "facing=down": {"model": f"skycraft:block/{name}", "x": 180},
        "facing=north": {"model": f"skycraft:block/{name}", "x": 90},
        "facing=south": {"model": f"skycraft:block/{name}", "x": 90, "y": 180},
        "facing=east": {"model": f"skycraft:block/{name}", "x": 90, "y": 90},
        "facing=west": {"model": f"skycraft:block/{name}", "x": 90, "y": 270},
    }
    write_json(ASSETS / "blockstates" / f"{name}.json", {"variants": variants})
    write_json(
        ASSETS / "items" / f"{name}.json",
        {"model": {"type": "minecraft:model", "model": f"skycraft:block/{name}"}},
    )


def emit_block_custom_horizontal(name: str, model_obj: dict) -> None:
    """Emits a custom multi-element 3D Minecraft block model with 4-way horizontal blockstates."""
    write_json(ASSETS / "models" / "block" / f"{name}.json", model_obj)
    rot = {"north": 0, "east": 90, "south": 180, "west": 270}
    variants = {f"facing={d}": {"model": f"skycraft:block/{name}", "y": y} for d, y in rot.items()}
    write_json(ASSETS / "blockstates" / f"{name}.json", {"variants": variants})
    write_json(
        ASSETS / "items" / f"{name}.json",
        {"model": {"type": "minecraft:model", "model": f"skycraft:block/{name}"}},
    )


def emit_block_custom_6way(name: str, model_obj: dict) -> None:
    """Emits a custom multi-element 3D Minecraft block model with 6-way directional blockstates."""
    write_json(ASSETS / "models" / "block" / f"{name}.json", model_obj)
    variants = {
        "facing=up": {"model": f"skycraft:block/{name}"},
        "facing=down": {"model": f"skycraft:block/{name}", "x": 180},
        "facing=north": {"model": f"skycraft:block/{name}", "x": 90},
        "facing=south": {"model": f"skycraft:block/{name}", "x": 90, "y": 180},
        "facing=east": {"model": f"skycraft:block/{name}", "x": 90, "y": 90},
        "facing=west": {"model": f"skycraft:block/{name}", "x": 90, "y": 270},
    }
    write_json(ASSETS / "blockstates" / f"{name}.json", {"variants": variants})
    write_json(
        ASSETS / "items" / f"{name}.json",
        {"model": {"type": "minecraft:model", "model": f"skycraft:block/{name}"}},
    )


def emit_loot_self(name: str) -> None:
    write_json(
        DATA / "loot_table" / "blocks" / f"{name}.json",
        {
            "type": "minecraft:block",
            "pools": [
                {
                    "rolls": 1,
                    "entries": [{"type": "minecraft:item", "name": f"skycraft:{name}"}],
                    "conditions": [{"condition": "minecraft:survives_explosion"}],
                }
            ],
        },
    )


def emit_shaped(name: str, pattern: list[str], key: dict[str, str], result: str, count: int = 1) -> None:
    write_json(
        DATA / "recipe" / f"{name}.json",
        {
            "type": "minecraft:crafting_shaped",
            "pattern": pattern,
            "key": key,
            "result": {"id": result, "count": count},
        },
    )


def main() -> None:
    # 1. Original 16x16 RGBA textures (remaining classic blocks & items)
    textures_16 = {
        "block/balloon_envelope": px_grid(make_balloon),
        "block/ship_propeller_front": px_grid(make_propeller_front),
        "block/ship_propeller_side": px_grid(make_propeller_side),
        "block/aether_capacitor_side": px_grid(make_capacitor_side),
        "block/aether_capacitor_top": px_grid(make_capacitor_top),
        "block/rcs_gyro": px_grid(make_rcs_gyro),
        "block/steam_boiler_front": px_grid(make_boiler_front(False)),
        "block/steam_boiler_front_lit": px_grid(make_boiler_front(True)),
        "block/steam_boiler_side": px_grid(make_boiler_side),
        "block/ballast_tank": px_grid(make_ballast),
        "block/mooring_post": px_grid(make_mooring),
        "item/shipwright_wrench": px_grid(make_wrench),
        "item/signal_link": px_grid(make_signal_link),
    }
    for rel, pix in textures_16.items():
        write_png(ASSETS / "textures" / f"{rel}.png", 16, pix)

    # 1b. High-craft 32x32/64x64/128x128 Model Studio textures (thrusters, helm, seat, portal gen & rift)
    studio_textures = {
        **generate_thruster_textures(),
        **generate_helm_textures(),
        **generate_pilot_seat_textures(),
        **generate_portal_textures(),
        **generate_portal_gen_textures(),
    }
    for rel, (size, pix) in studio_textures.items():
        write_png(ASSETS / "textures" / f"{rel}.png", size, pix)

    all_texture_keys = sorted(set(textures_16.keys()) | set(studio_textures.keys()))

    # 2. Block models, blockstates, and MC 26.4.1 items/*.json pointers
    emit_block_custom_horizontal("ship_helm", build_ship_helm_model())
    emit_block_custom_horizontal("pilot_seat", build_pilot_seat_model())
    emit_block_custom_horizontal("portal_generator", build_portal_generator_model())
    emit_block_cube_all("balloon_envelope", "balloon_envelope")
    emit_block_6way("ship_propeller", "ship_propeller_front", "ship_propeller_side")
    for tname, builder in THRUSTER_BUILDERS.items():
        emit_block_custom_6way(tname, builder())
    emit_block_cube_bottom_top("aether_capacitor", "aether_capacitor_top", "aether_capacitor_side")
    emit_block_cube_all("rcs_gyro", "rcs_gyro")
    emit_block_horizontal(
        "steam_boiler",
        "steam_boiler_front",
        "steam_boiler_side",
        "steam_boiler_side",
        lit_front="steam_boiler_front_lit",
    )
    emit_block_cube_all("ballast_tank", "ballast_tank")
    emit_block_cube_all("mooring_post", "mooring_post")

    # Invisible internal anchor & redstone signal pulse blocks (no item, empty model)
    write_json(ASSETS / "models" / "block" / "ship_anchor.json", {"elements": []})
    write_json(
        ASSETS / "blockstates" / "ship_anchor.json",
        {"variants": {"": {"model": "skycraft:block/ship_anchor"}}},
    )
    write_json(ASSETS / "models" / "block" / "signal_pulse.json", {"elements": []})
    write_json(
        ASSETS / "blockstates" / "signal_pulse.json",
        {"variants": {"": {"model": "skycraft:block/signal_pulse"}}},
    )

    # Shipwright Wrench & Signal Link items
    write_json(
        ASSETS / "models" / "item" / "shipwright_wrench.json",
        {"parent": "minecraft:item/generated", "textures": {"layer0": "skycraft:item/shipwright_wrench"}},
    )
    write_json(
        ASSETS / "items" / "shipwright_wrench.json",
        {"model": {"type": "minecraft:model", "model": "skycraft:item/shipwright_wrench"}},
    )
    write_json(
        ASSETS / "models" / "item" / "signal_link.json",
        {"parent": "minecraft:item/generated", "textures": {"layer0": "skycraft:item/signal_link"}},
    )
    write_json(
        ASSETS / "items" / "signal_link.json",
        {"model": {"type": "minecraft:model", "model": "skycraft:item/signal_link"}},
    )

    # 3. Atlas sources
    atlas_sources = [
        {"type": "minecraft:single", "resource": f"skycraft:{rel}"}
        for rel in all_texture_keys
    ]
    write_json(MC_ATLAS / "blocks.json", {"sources": atlas_sources})

    # 4. Lang
    write_json(
        ASSETS / "lang" / "en_us.json",
        {
            "block.skycraft.ship_helm": "Ship Helm",
            "block.skycraft.pilot_seat": "Pilot Seat",
            "block.skycraft.portal_generator": "Portal Generator",
            "block.skycraft.ship_anchor": "Ship Anchor",
            "block.skycraft.balloon_envelope": "Balloon Envelope",
            "block.skycraft.ship_propeller": "Ship Propeller",
            "block.skycraft.aether_thruster": "Aether Thruster",
            "block.skycraft.ion_thruster": "Ion Thruster",
            "block.skycraft.plasma_thruster": "Plasma Thruster",
            "block.skycraft.aether_capacitor": "Aether Capacitor",
            "block.skycraft.rcs_gyro": "RCS Gyro",
            "block.skycraft.steam_boiler": "Steam Boiler",
            "block.skycraft.ballast_tank": "Ballast Tank",
            "block.skycraft.mooring_post": "Mooring Post",
            "block.skycraft.signal_pulse": "Signal Pulse",
            "item.skycraft.shipwright_wrench": "Shipwright Wrench",
            "item.skycraft.signal_link": "Signal Link",
            "itemGroup.skycraft.main": "Horizon Skycraft",
        },
    )

    # 5. Loot tables (all 7 player-facing blocks)
    for b in [
        "ship_helm",
        "pilot_seat",
        "portal_generator",
        "balloon_envelope",
        "ship_propeller",
        "aether_thruster",
        "ion_thruster",
        "plasma_thruster",
        "aether_capacitor",
        "rcs_gyro",
        "steam_boiler",
        "ballast_tank",
        "mooring_post",
    ]:
        emit_loot_self(b)

    # 6. Survival recipes (vanilla ingredients only, zero #c: dependency breakage)
    emit_shaped(
        "ship_helm",
        ["GCG", "PBP", "PCP"],
        {"G": "minecraft:gold_ingot", "C": "minecraft:compass", "P": "minecraft:oak_planks", "B": "minecraft:copper_ingot"},
        "skycraft:ship_helm",
    )
    emit_shaped(
        "pilot_seat",
        [" L ", "ILI", "RIR"],
        {
            "L": "minecraft:leather",
            "I": "minecraft:iron_ingot",
            "R": "minecraft:red_wool",
        },
        "skycraft:pilot_seat",
    )
    emit_shaped(
        "portal_generator",
        ["OEO", "ADA", "ICI"],
        {
            "O": "minecraft:obsidian",
            "E": "minecraft:ender_pearl",
            "A": "minecraft:amethyst_shard",
            "D": "minecraft:diamond",
            "I": "minecraft:iron_ingot",
            "C": "skycraft:aether_capacitor",
        },
        "skycraft:portal_generator",
    )
    emit_shaped(
        "balloon_envelope",
        ["WSW", "S S", "WSW"],
        {"W": "minecraft:white_wool", "S": "minecraft:string"},
        "skycraft:balloon_envelope",
        count=4,
    )
    emit_shaped(
        "ship_propeller",
        [" P ", "PCP", " P "],
        {"P": "minecraft:oak_planks", "C": "minecraft:copper_ingot"},
        "skycraft:ship_propeller",
    )
    emit_shaped(
        "aether_thruster",
        ["ICI", "ADA", "IRI"],
        {
            "I": "minecraft:iron_ingot",
            "C": "minecraft:copper_ingot",
            "A": "minecraft:amethyst_shard",
            "D": "minecraft:diamond",
            "R": "minecraft:redstone",
        },
        "skycraft:aether_thruster",
    )
    emit_shaped(
        "ion_thruster",
        ["ITI", "GEG", "IRI"],
        {
            "I": "minecraft:iron_block",
            "T": "skycraft:aether_thruster",
            "G": "minecraft:gold_ingot",
            "E": "minecraft:ender_pearl",
            "R": "minecraft:redstone_block",
        },
        "skycraft:ion_thruster",
    )
    emit_shaped(
        "plasma_thruster",
        ["NTN", "DSD", "CRC"],
        {
            "N": "minecraft:netherite_ingot",
            "T": "skycraft:ion_thruster",
            "D": "minecraft:diamond_block",
            "S": "minecraft:nether_star",
            "C": "skycraft:aether_capacitor",
            "R": "minecraft:redstone_block",
        },
        "skycraft:plasma_thruster",
    )
    emit_shaped(
        "signal_link",
        [" R ", "GCG", " I "],
        {
            "R": "minecraft:redstone_torch",
            "G": "minecraft:gold_ingot",
            "C": "minecraft:copper_ingot",
            "I": "minecraft:iron_ingot",
        },
        "skycraft:signal_link",
    )
    emit_shaped(
        "aether_capacitor",
        ["ICI", "ARA", "ICI"],
        {
            "I": "minecraft:iron_ingot",
            "C": "minecraft:copper_ingot",
            "A": "minecraft:amethyst_shard",
            "R": "minecraft:redstone_block",
        },
        "skycraft:aether_capacitor",
    )
    emit_shaped(
        "rcs_gyro",
        ["GCG", "CDC", "GCG"],
        {
            "G": "minecraft:gold_ingot",
            "C": "minecraft:copper_ingot",
            "D": "minecraft:compass",
        },
        "skycraft:rcs_gyro",
    )
    emit_shaped(
        "steam_boiler",
        ["ICI", "IFI", "III"],
        {"I": "minecraft:iron_ingot", "C": "minecraft:copper_ingot", "F": "minecraft:furnace"},
        "skycraft:steam_boiler",
    )
    emit_shaped(
        "ballast_tank",
        ["IGI", "GWG", "IGI"],
        {"I": "minecraft:iron_ingot", "G": "minecraft:glass", "W": "minecraft:water_bucket"},
        "skycraft:ballast_tank",
    )
    emit_shaped(
        "mooring_post",
        ["C", "P", "P"],
        {"C": "minecraft:copper_ingot", "P": "minecraft:oak_log"},
        "skycraft:mooring_post",
        count=2,
    )
    emit_shaped(
        "shipwright_wrench",
        [" C ", " CC", "P  "],
        {"C": "minecraft:copper_ingot", "P": "minecraft:stick"},
        "skycraft:shipwright_wrench",
    )

    # 7. Mineable tags
    write_json(
        MC_TAGS / "mineable" / "pickaxe.json",
        {
            "replace": False,
            "values": [
                "skycraft:aether_thruster",
                "skycraft:ion_thruster",
                "skycraft:plasma_thruster",
                "skycraft:aether_capacitor",
                "skycraft:portal_generator",
                "skycraft:rcs_gyro",
                "skycraft:steam_boiler",
                "skycraft:ballast_tank",
            ],
        },
    )
    write_json(
        MC_TAGS / "mineable" / "axe.json",
        {
            "replace": False,
            "values": [
                "skycraft:ship_helm",
                "skycraft:pilot_seat",
                "skycraft:portal_generator",
                "skycraft:ship_propeller",
                "skycraft:mooring_post",
            ],
        },
    )

    # 8. Horizon 26.4.1 content declarations (blocks, items, creative tab)
    hblock = DATA / "horizon" / "block"
    hitem = DATA / "horizon" / "item"
    htab = DATA / "horizon" / "creative_tab"

    cardinal = {"type": "enum", "values": ["north", "east", "south", "west"]}
    sixway = {"type": "enum", "values": ["north", "east", "south", "west", "up", "down"]}

    write_json(
        hblock / "ship_helm.json",
        {
            "template": "minecraft:iron_block",
            "item": True,
            "properties": {"hardness": 2.5, "explosion_resistance": 6.0, "sounds": "minecraft:iron_block", "requires_tool": False, "light": 8, "occludes": False},
            "state_properties": {"facing": cardinal},
            "default_state": {"facing": "north"},
        },
    )
    write_json(
        hblock / "pilot_seat.json",
        {
            "template": "minecraft:oak_planks",
            "item": True,
            "properties": {"hardness": 2.0, "explosion_resistance": 5.0, "sounds": "minecraft:white_wool", "requires_tool": False, "light": 3, "occludes": False},
            "state_properties": {"facing": cardinal},
            "default_state": {"facing": "north"},
        },
    )
    write_json(
        hblock / "portal_generator.json",
        {
            "template": "minecraft:iron_block",
            "item": True,
            "properties": {"hardness": 4.5, "explosion_resistance": 12.0, "sounds": "minecraft:iron_block", "requires_tool": True, "light": 12, "occludes": False},
            "state_properties": {"facing": cardinal},
            "default_state": {"facing": "north"},
        },
    )
    write_json(
        hblock / "ship_anchor.json",
        {
            "template": "minecraft:air",
            "item": False,
            "properties": {"hardness": -1.0, "explosion_resistance": 3600000.0, "occludes": False, "replaceable": False},
        },
    )
    write_json(
        hblock / "balloon_envelope.json",
        {
            "template": "minecraft:white_wool",
            "item": True,
            "properties": {"hardness": 0.8, "explosion_resistance": 2.0, "sounds": "minecraft:white_wool", "requires_tool": False},
        },
    )
    write_json(
        hblock / "ship_propeller.json",
        {
            "template": "minecraft:oak_planks",
            "item": True,
            "properties": {"hardness": 2.0, "explosion_resistance": 5.0, "sounds": "minecraft:oak_planks", "requires_tool": False, "occludes": False},
            "state_properties": {"facing": sixway},
            "default_state": {"facing": "north"},
        },
    )
    write_json(
        hblock / "aether_thruster.json",
        {
            "template": "minecraft:iron_block",
            "item": True,
            "properties": {"hardness": 3.5, "explosion_resistance": 8.0, "sounds": "minecraft:iron_block", "requires_tool": True, "light": 6, "occludes": False},
            "state_properties": {"facing": sixway},
            "default_state": {"facing": "north"},
        },
    )
    write_json(
        hblock / "ion_thruster.json",
        {
            "template": "minecraft:iron_block",
            "item": True,
            "properties": {"hardness": 4.5, "explosion_resistance": 10.0, "sounds": "minecraft:iron_block", "requires_tool": True, "light": 10, "occludes": False},
            "state_properties": {"facing": sixway},
            "default_state": {"facing": "north"},
        },
    )
    write_json(
        hblock / "plasma_thruster.json",
        {
            "template": "minecraft:iron_block",
            "item": True,
            "properties": {"hardness": 6.0, "explosion_resistance": 16.0, "sounds": "minecraft:iron_block", "requires_tool": True, "light": 14, "occludes": False},
            "state_properties": {"facing": sixway},
            "default_state": {"facing": "north"},
        },
    )
    write_json(
        hblock / "signal_pulse.json",
        {
            "template": "minecraft:air",
            "item": False,
            "properties": {"hardness": -1.0, "explosion_resistance": 3600000.0, "occludes": False, "replaceable": True},
        },
    )
    write_json(
        hblock / "aether_capacitor.json",
        {
            "template": "minecraft:iron_block",
            "item": True,
            "properties": {"hardness": 3.5, "explosion_resistance": 8.0, "sounds": "minecraft:iron_block", "requires_tool": True, "light": 8},
        },
    )
    write_json(
        hblock / "rcs_gyro.json",
        {
            "template": "minecraft:iron_block",
            "item": True,
            "properties": {"hardness": 3.0, "explosion_resistance": 6.0, "sounds": "minecraft:iron_block", "requires_tool": True, "light": 4},
        },
    )
    write_json(
        hblock / "steam_boiler.json",
        {
            "template": "minecraft:iron_block",
            "item": True,
            "properties": {"hardness": 3.5, "explosion_resistance": 8.0, "sounds": "minecraft:iron_block", "requires_tool": True},
            "state_properties": {"facing": cardinal, "lit": {"type": "boolean"}},
            "default_state": {"facing": "north", "lit": "false"},
            "state_light": {"properties": ["lit"], "values": {"false": 0, "true": 13}},
        },
    )
    write_json(
        hblock / "ballast_tank.json",
        {
            "template": "minecraft:iron_block",
            "item": True,
            "properties": {"hardness": 3.0, "explosion_resistance": 6.0, "sounds": "minecraft:iron_block", "requires_tool": True, "occludes": False},
        },
    )
    write_json(
        hblock / "mooring_post.json",
        {
            "template": "minecraft:oak_log",
            "item": True,
            "properties": {"hardness": 2.5, "explosion_resistance": 6.0, "sounds": "minecraft:oak_log", "requires_tool": False, "occludes": False},
        },
    )
    write_json(
        hitem / "shipwright_wrench.json",
        {"template": "minecraft:copper_ingot", "max_stack_size": 1},
    )
    write_json(
        hitem / "signal_link.json",
        {"template": "minecraft:copper_ingot", "max_stack_size": 1},
    )
    write_json(
        htab / "main.json",
        {
            "title": "itemGroup.skycraft.main",
            "icon": "skycraft:ship_helm",
            "items": [
                "skycraft:ship_helm",
                "skycraft:pilot_seat",
                "skycraft:portal_generator",
                "skycraft:balloon_envelope",
                "skycraft:ship_propeller",
                "skycraft:aether_thruster",
                "skycraft:ion_thruster",
                "skycraft:plasma_thruster",
                "skycraft:aether_capacitor",
                "skycraft:portal_generator",
                "skycraft:rcs_gyro",
                "skycraft:steam_boiler",
                "skycraft:ballast_tank",
                "skycraft:mooring_post",
                "skycraft:shipwright_wrench",
                "skycraft:signal_link",
            ],
        },
    )

    print(f"OK: generated {len(all_texture_keys)} textures, 15 blocks, 2 items, 15 recipes, 13 loot tables, Horizon declarations")


if __name__ == "__main__":
    main()
