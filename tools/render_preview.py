#!/usr/bin/env python3
"""Software 3D preview renderer for Minecraft block model JSON files (numpy + Pillow).

Reads ANY standard Minecraft `models/block/<name>.json` and its PNG textures, rasterizes
every cuboid element (with full 3D rotations, exact UV mapping, Z-buffering, directional
studio lighting, and emissive core glow for `shade: false`), and outputs crisp multi-angle
blueprint contact sheets so models can be visually reviewed & iterated in seconds.

Usage:
  python3 tools/render_preview.py aether_thruster ion_thruster plasma_thruster
  python3 tools/render_preview.py --all-thrusters --out tools/previews/thrusters_lineup.png
"""

from __future__ import annotations

import argparse
import json
import math
import pathlib
from typing import Any

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

ROOT = pathlib.Path(__file__).resolve().parent.parent
ASSETS = ROOT / "mod" / "assets" / "skycraft"
PREVIEW_DIR = ROOT / "tools" / "previews"


def _load_texture(tex_ref: str, cache: dict[str, np.ndarray]) -> np.ndarray:
    if tex_ref in cache:
        return cache[tex_ref]
    rel = tex_ref.split(":", 1)[-1]
    path = ASSETS / "textures" / f"{rel}.png"
    img = Image.open(path).convert("RGBA")
    arr = np.asarray(img, dtype=np.float32) / 255.0
    cache[tex_ref] = arr
    return arr


def _rot_matrix(axis: str, angle_deg: float) -> np.ndarray:
    rad = math.radians(angle_deg)
    c, s = math.cos(rad), math.sin(rad)
    if axis == "x":
        return np.array([[1, 0, 0], [0, c, -s], [0, s, c]], dtype=np.float64)
    if axis == "y":
        return np.array([[c, 0, s], [0, 1, 0], [-s, 0, c]], dtype=np.float64)
    return np.array([[c, -s, 0], [s, c, 0], [0, 0, 1]], dtype=np.float64)


def _element_quads(el: dict[str, Any], textures: dict[str, str]) -> list[dict[str, Any]]:
    x0, y0, z0 = [v / 16.0 - 0.5 for v in el["from"]]
    x1, y1, z1 = [v / 16.0 - 0.5 for v in el["to"]]
    shade = el.get("shade", True)

    rot = el.get("rotation")
    if rot is not None and abs(rot.get("angle", 0.0)) > 1e-6:
        orig = np.array([v / 16.0 - 0.5 for v in rot["origin"]], dtype=np.float64)
        R = _rot_matrix(rot["axis"], float(rot["angle"]))
    else:
        orig = None
        R = None

    def xform(pts: np.ndarray) -> np.ndarray:
        if R is None:
            return pts
        return (pts - orig) @ R.T + orig

    def xform_n(n: np.ndarray) -> np.ndarray:
        if R is None:
            return n
        return n @ R.T

    # Quad vertices in CCW order from outside, with UV corners (u0,v0), (u1,v0), (u1,v1), (u0,v1).
    face_defs = {
        "north": (
            np.array([[x1, y1, z0], [x0, y1, z0], [x0, y0, z0], [x1, y0, z0]], dtype=np.float64),
            np.array([0.0, 0.0, -1.0]),
        ),
        "south": (
            np.array([[x0, y1, z1], [x1, y1, z1], [x1, y0, z1], [x0, y0, z1]], dtype=np.float64),
            np.array([0.0, 0.0, 1.0]),
        ),
        "west": (
            np.array([[x0, y1, z0], [x0, y1, z1], [x0, y0, z1], [x0, y0, z0]], dtype=np.float64),
            np.array([-1.0, 0.0, 0.0]),
        ),
        "east": (
            np.array([[x1, y1, z1], [x1, y1, z0], [x1, y0, z0], [x1, y0, z1]], dtype=np.float64),
            np.array([1.0, 0.0, 0.0]),
        ),
        "up": (
            np.array([[x0, y1, z0], [x1, y1, z0], [x1, y1, z1], [x0, y1, z1]], dtype=np.float64),
            np.array([0.0, 1.0, 0.0]),
        ),
        "down": (
            np.array([[x0, y0, z1], [x1, y0, z1], [x1, y0, z0], [x0, y0, z0]], dtype=np.float64),
            np.array([0.0, -1.0, 0.0]),
        ),
    }

    quads = []
    for fname, fdata in el["faces"].items():
        if fname not in face_defs:
            continue
        verts, norm = face_defs[fname]
        tkey = fdata["texture"].lstrip("#")
        tref = textures[tkey]
        u0, v0, u1, v1 = [c / 16.0 for c in fdata.get("uv", [0, 0, 16, 16])]
        uvs = np.array([[u0, v0], [u1, v0], [u1, v1], [u0, v1]], dtype=np.float64)
        quads.append(
            {
                "verts": xform(verts),
                "normal": xform_n(norm),
                "uvs": uvs,
                "tex": tref,
                "shade": shade,
            }
        )
    return quads


def _make_blueprint_bg(w: int, h: int) -> np.ndarray:
    """Subtle dark blueprint studio backdrop matching the user's reference aesthetic."""
    y = np.linspace(0.0, 1.0, h, dtype=np.float32)[:, None]
    x = np.linspace(0.0, 1.0, w, dtype=np.float32)[None, :]
    r = 0.04 + 0.03 * (1.0 - y)
    g = 0.08 + 0.07 * (1.0 - y) * (1.0 - 0.3 * np.abs(x - 0.5))
    b = 0.14 + 0.11 * (1.0 - y)
    bg = np.stack(np.broadcast_arrays(r, g, b), axis=-1)
    # Faint blueprint grid
    grid = ((np.arange(w)[None, :] % 24 == 0) | (np.arange(h)[:, None] % 24 == 0)).astype(np.float32)
    bg += grid[:, :, None] * np.array([0.02, 0.05, 0.08], dtype=np.float32)
    return np.clip(bg, 0.0, 1.0)


def render_view(
    model_path: pathlib.Path,
    yaw_deg: float,
    pitch_deg: float,
    size: int = 320,
    scale: float = 0.62,
    flip_horizontal_axis: bool = True,
) -> Image.Image:
    """Renders a single orthographic view of a Minecraft block model with emissive bloom."""
    data = json.loads(model_path.read_text(encoding="utf-8"))
    textures = data["textures"]
    tex_cache: dict[str, np.ndarray] = {}

    # Optional 90-degree tilt so horizontal-firing thruster silhouette matches Ref 1 & 2!
    pre_rot = _rot_matrix("z", -90.0) if flip_horizontal_axis else np.eye(3)

    # Camera rotation matrix (world -> camera)
    R_cam = _rot_matrix("x", pitch_deg) @ _rot_matrix("y", yaw_deg) @ pre_rot
    light_key = np.array([0.45, 0.78, 0.48], dtype=np.float64)
    light_key /= np.linalg.norm(light_key)
    light_fill = np.array([-0.6, 0.25, 0.75], dtype=np.float64)
    light_fill /= np.linalg.norm(light_fill)

    color_buf = _make_blueprint_bg(size, size)
    glow_buf = np.zeros((size, size, 3), dtype=np.float32)
    z_buf = np.full((size, size), -1e9, dtype=np.float64)

    half = size * 0.5
    px_scale = size * scale

    # Collect quads into opaque pass (with Z-write) and translucent pass (sorted back-to-front).
    opaque_quads: list[tuple[dict[str, Any], np.ndarray, np.ndarray, float, np.ndarray]] = []
    trans_quads: list[tuple[float, dict[str, Any], np.ndarray, np.ndarray, float, np.ndarray]] = []

    for el in data["elements"]:
        for q in _element_quads(el, textures):
            v_cam = q["verts"] @ R_cam.T
            n_cam = q["normal"] @ R_cam.T
            if n_cam[2] <= 1e-4:
                continue

            if q["shade"]:
                diff_k = max(0.0, float(np.dot(n_cam, light_key)))
                diff_f = max(0.0, float(np.dot(n_cam, light_fill)))
                rim = (1.0 - max(0.0, float(n_cam[2]))) ** 2 * 0.22
                lit = min(1.25, 0.34 + 0.62 * diff_k + 0.24 * diff_f + rim)
            else:
                lit = 1.25

            tex = _load_texture(q["tex"], tex_cache)
            has_semi = bool(np.any((tex[:, :, 3] > 0.02) & (tex[:, :, 3] < 0.98)))
            if has_semi:
                mean_z = float(np.mean(v_cam[:, 2]))
                trans_quads.append((mean_z, q, v_cam, n_cam, lit, tex))
            else:
                opaque_quads.append((q, v_cam, n_cam, lit, tex))

    def rasterize(q: dict[str, Any], v_cam: np.ndarray, lit: float, tex: np.ndarray, blend: bool) -> None:
        th, tw, _ = tex.shape
        sx = half + v_cam[:, 0] * px_scale
        sy = half - v_cam[:, 1] * px_scale
        sz = v_cam[:, 2]

        for i0, i1, i2 in ((0, 1, 2), (0, 2, 3)):
            x0, y0, z0 = sx[i0], sy[i0], sz[i0]
            x1, y1, z1 = sx[i1], sy[i1], sz[i1]
            x2, y2, z2 = sx[i2], sy[i2], sz[i2]

            min_x = max(0, int(math.floor(min(x0, x1, x2))))
            max_x = min(size - 1, int(math.ceil(max(x0, x1, x2))))
            min_y = max(0, int(math.floor(min(y0, y1, y2))))
            max_y = min(size - 1, int(math.ceil(max(y0, y1, y2))))
            if min_x > max_x or min_y > max_y:
                continue

            denom = (y1 - y2) * (x0 - x2) + (x2 - x1) * (y0 - y2)
            if abs(denom) < 1e-8:
                continue

            xs = np.arange(min_x, max_x + 1, dtype=np.float64)[None, :] + 0.5
            ys = np.arange(min_y, max_y + 1, dtype=np.float64)[:, None] + 0.5

            w0 = ((y1 - y2) * (xs - x2) + (x2 - x1) * (ys - y2)) / denom
            w1 = ((y2 - y0) * (xs - x2) + (x0 - x2) * (ys - y2)) / denom
            w2 = 1.0 - w0 - w1

            inside = (w0 >= -1e-4) & (w1 >= -1e-4) & (w2 >= -1e-4)
            if not np.any(inside):
                continue

            z = w0 * z0 + w1 * z1 + w2 * z2
            z_slice = z_buf[min_y : max_y + 1, min_x : max_x + 1]
            mask = inside & (z > z_slice)
            if not np.any(mask):
                continue

            u = w0 * q["uvs"][i0, 0] + w1 * q["uvs"][i1, 0] + w2 * q["uvs"][i2, 0]
            v = w0 * q["uvs"][i0, 1] + w1 * q["uvs"][i1, 1] + w2 * q["uvs"][i2, 1]
            tx = np.clip((u * tw).astype(np.int32), 0, tw - 1)
            ty = np.clip((v * th).astype(np.int32), 0, th - 1)
            rgba = tex[ty, tx]

            if blend:
                vis = mask & (rgba[:, :, 3] > 0.02)
                if not np.any(vis):
                    continue
                a = rgba[:, :, 3:4]
                src = np.clip(rgba[:, :, :3] * lit, 0.0, 1.0)
                c_slice = color_buf[min_y : max_y + 1, min_x : max_x + 1]
                c_slice[vis] = src[vis] * a[vis] + c_slice[vis] * (1.0 - a[vis])
                if not q["shade"]:
                    g_slice = glow_buf[min_y : max_y + 1, min_x : max_x + 1]
                    g_slice[vis] = np.clip(g_slice[vis] + rgba[:, :, :3][vis] * a[vis], 0.0, 1.0)
            else:
                vis = mask & (rgba[:, :, 3] > 0.5)
                if not np.any(vis):
                    continue
                z_slice[vis] = z[vis]
                rgb = np.clip(rgba[:, :, :3] * lit, 0.0, 1.0)
                c_slice = color_buf[min_y : max_y + 1, min_x : max_x + 1]
                c_slice[vis] = rgb[vis]
                if not q["shade"]:
                    g_slice = glow_buf[min_y : max_y + 1, min_x : max_x + 1]
                    g_slice[vis] = rgba[:, :, :3][vis]

    for q, v_cam, _, lit, tex in opaque_quads:
        rasterize(q, v_cam, lit, tex, blend=False)
    trans_quads.sort(key=lambda item: item[0])
    for _, q, v_cam, _, lit, tex in trans_quads:
        rasterize(q, v_cam, lit, tex, blend=True)

    base_img = Image.fromarray((np.clip(color_buf, 0.0, 1.0) * 255).astype(np.uint8), "RGB")
    if np.any(glow_buf > 0.05):
        glow_img = Image.fromarray((np.clip(glow_buf, 0.0, 1.0) * 255).astype(np.uint8), "RGB")
        bloom = glow_img.filter(ImageFilter.GaussianBlur(radius=size * 0.032))
        merged = np.clip(
            np.asarray(base_img, dtype=np.float32) + np.asarray(bloom, dtype=np.float32) * 0.72,
            0.0,
            255.0,
        ).astype(np.uint8)
        base_img = Image.fromarray(merged, "RGB")
    return base_img


def render_contact_sheet(
    model_names: list[str],
    out_path: pathlib.Path,
    tile: int = 280,
    upright: bool = False,
) -> None:
    """Renders a multi-angle studio lineup sheet (rows = models, cols = 4 camera angles)."""
    if upright:
        # Upright console/block views (front = -Z looking toward +Z, yaw=180 shows -Z head-on!)
        views = [
            ("Captain 3/4 Hero", 150.0, 22.0, False, 0.54),
            ("Captain Head-On", 180.0, 14.0, False, 0.56),
            ("Side Profile", 90.0, 10.0, False, 0.56),
            ("Rear / Avionics 3/4", -36.0, 22.0, False, 0.54),
        ]
    else:
        views = [
            ("3/4 Nozzle Hero", -38.0, 18.0, True, 0.62),
            ("Nozzle Head-On", -90.0, 0.0, True, 0.62),
            ("Side Profile", 0.0, 6.0, True, 0.62),
            ("Rear / Flange 3/4", 132.0, 22.0, True, 0.62),
        ]
    pad = 12
    header_h = 34
    label_w = 150
    w = label_w + len(views) * (tile + pad) + pad
    h = header_h + len(model_names) * (tile + pad) + pad

    sheet = Image.new("RGB", (w, h), (10, 16, 26))
    draw = ImageDraw.Draw(sheet)

    for ci, (vname, _, _, _, _) in enumerate(views):
        x = label_w + pad + ci * (tile + pad)
        draw.text((x + 6, 10), vname, fill=(180, 224, 245))

    for ri, name in enumerate(model_names):
        mpath = ASSETS / "models" / "block" / f"{name}.json"
        y = header_h + pad + ri * (tile + pad)
        pretty = name.replace("_", " ").title()
        draw.text((14, y + tile // 2 - 12), pretty, fill=(238, 214, 152))
        data = json.loads(mpath.read_text(encoding="utf-8"))
        draw.text((14, y + tile // 2 + 6), f"{len(data['elements'])} elements", fill=(138, 166, 192))
        for ci, (_, yaw, pitch, horiz, sc) in enumerate(views):
            x = label_w + pad + ci * (tile + pad)
            im = render_view(mpath, yaw, pitch, size=tile, scale=sc, flip_horizontal_axis=horiz)
            sheet.paste(im, (x, y))
            draw.rectangle([x, y, x + tile - 1, y + tile - 1], outline=(42, 74, 104))

    out_path.parent.mkdir(parents=True, exist_ok=True)
    sheet.save(out_path)
    print(f"OK: rendered preview sheet -> {out_path}")


def main() -> None:
    ap = argparse.ArgumentParser(description="Render 3D preview sheets for Skycraft MC block models")
    ap.add_argument("models", nargs="*", help="Model names under assets/skycraft/models/block/")
    ap.add_argument("--all-thrusters", action="store_true", help="Render the 3-tier thruster lineup")
    ap.add_argument("--upright", action="store_true", help="Use upright console/block camera angles")
    ap.add_argument("--out", type=pathlib.Path, default=PREVIEW_DIR / "thrusters_lineup.png")
    ap.add_argument("--tile", type=int, default=280)
    args = ap.parse_args()

    names = list(args.models)
    if args.all_thrusters or not names:
        names = ["aether_thruster", "ion_thruster", "plasma_thruster"]
    render_contact_sheet(names, args.out, tile=args.tile, upright=args.upright)


if __name__ == "__main__":
    main()
