#!/usr/bin/env python3
"""Reusable Minecraft 26.4.1 / Blockbench-compatible 3D voxel model builder & validator.

All coordinates use standard Minecraft 0..16 block-space units (valid range -16..32).
All rotation angles use standard Minecraft multiples of 22.5 degrees (-45, -22.5, 0, 22.5, 45).
"""

from __future__ import annotations

import math
from typing import Any

VALID_ANGLES = (-45.0, -22.5, 0.0, 22.5, 45.0)
ALL_FACES = ("north", "east", "south", "west", "up", "down")

DEFAULT_DISPLAY: dict[str, Any] = {
    "gui": {
        "rotation": [28, 135, 0],
        "translation": [0, 0, 0],
        "scale": [0.625, 0.625, 0.625],
    },
    "ground": {
        "rotation": [0, 0, 0],
        "translation": [0, 3, 0],
        "scale": [0.25, 0.25, 0.25],
    },
    "fixed": {
        "rotation": [0, 0, 0],
        "translation": [0, 0, 0],
        "scale": [0.5, 0.5, 0.5],
    },
    "thirdperson_righthand": {
        "rotation": [75, 45, 0],
        "translation": [0, 2.5, 0],
        "scale": [0.375, 0.375, 0.375],
    },
    "firstperson_righthand": {
        "rotation": [0, 45, 0],
        "translation": [0, 0, 0],
        "scale": [0.4, 0.4, 0.4],
    },
    "firstperson_lefthand": {
        "rotation": [0, 225, 0],
        "translation": [0, 0, 0],
        "scale": [0.4, 0.4, 0.4],
    },
}


def _r(v: float) -> float:
    return round(float(v), 4)


def _auto_uv(face: str, x0: float, y0: float, z0: float, x1: float, y1: float, z1: float) -> list[float]:
    """Computes clean auto-projected UVs in [0, 16] matching Minecraft's default projection."""
    c = lambda v: max(0.0, min(16.0, _r(v)))
    if face == "up":
        return [c(x0), c(z0), c(x1), c(z1)]
    if face == "down":
        return [c(x0), c(16.0 - z1), c(x1), c(16.0 - z0)]
    if face == "north":
        return [c(16.0 - x1), c(16.0 - y1), c(16.0 - x0), c(16.0 - y0)]
    if face == "south":
        return [c(x0), c(16.0 - y1), c(x1), c(16.0 - y0)]
    if face == "west":
        return [c(z0), c(16.0 - y1), c(z1), c(16.0 - y0)]
    return [c(16.0 - z1), c(16.0 - y1), c(16.0 - z0), c(16.0 - y0)]


class ModelBuilder:
    """Declarative builder for multi-element Minecraft Java / Horizon block models."""

    def __init__(
        self,
        textures: dict[str, str],
        *,
        ambientocclusion: bool = True,
        render_type: str | None = None,
        display: dict[str, Any] | None = None,
    ) -> None:
        self.textures = dict(textures)
        self.ambientocclusion = ambientocclusion
        self.render_type = render_type
        self.display = display if display is not None else DEFAULT_DISPLAY
        self.elements: list[dict[str, Any]] = []

    def box(
        self,
        name: str,
        x0: float,
        y0: float,
        z0: float,
        x1: float,
        y1: float,
        z1: float,
        tex: str | dict[str, str | tuple[str, list[float]]],
        *,
        uvs: dict[str, list[float]] | None = None,
        skip_faces: set[str] | None = None,
        rot_axis: str | None = None,
        rot_angle: float = 0.0,
        rot_origin: tuple[float, float, float] = (8.0, 8.0, 8.0),
        shade: bool = True,
    ) -> "ModelBuilder":
        """Adds one cuboid element with per-face textures, optional UVs, and optional rotation."""
        skip = skip_faces or set()
        uv_map = uvs or {}
        faces: dict[str, Any] = {}
        for f in ALL_FACES:
            if f in skip:
                continue
            if isinstance(tex, str):
                tref = tex
                fuv = uv_map.get(f, _auto_uv(f, x0, y0, z0, x1, y1, z1))
            else:
                if f not in tex:
                    continue
                val = tex[f]
                if isinstance(val, tuple):
                    tref, fuv = val
                else:
                    tref = val
                    fuv = uv_map.get(f, _auto_uv(f, x0, y0, z0, x1, y1, z1))
            if not tref.startswith("#"):
                tref = f"#{tref}"
            faces[f] = {"uv": [_r(v) for v in fuv], "texture": tref}

        elem: dict[str, Any] = {
            "name": name,
            "from": [_r(x0), _r(y0), _r(z0)],
            "to": [_r(x1), _r(y1), _r(z1)],
            "faces": faces,
        }
        if not shade:
            elem["shade"] = False
        if rot_axis is not None and abs(rot_angle) > 1e-6:
            elem["rotation"] = {
                "origin": [_r(rot_origin[0]), _r(rot_origin[1]), _r(rot_origin[2])],
                "axis": rot_axis,
                "angle": _r(rot_angle),
            }
        self.elements.append(elem)
        return self

    def octa_drum(
        self,
        name: str,
        y0: float,
        y1: float,
        radius: float,
        side_tex: str,
        cap_tex: str | None = None,
        *,
        down_tex: str | None = None,
        shade: bool = True,
        uv_y: tuple[float, float] | None = None,
    ) -> "ModelBuilder":
        """Builds a solid 8-sided (octagonal) vertical turbine drum centered at (8, y, 8).

        Uses two 45-degree-offset prisms with tiny Y epsilon to eliminate z-fighting on caps.
        """
        cap = cap_tex or side_tex
        bot = down_tex or cap
        # Regular octagon inscribed half-width for flat-to-flat radius `r`:
        # side length s = 2 * r * tan(22.5 deg) ≈ 0.8284 * r.
        # Two overlapping boxes of width (2*r) and depth (s) at 0/45/90/-45?
        # Even cleaner & lighter: two squares of half-side `a = r * 0.9239` (inscribed)
        # gives a crisp 8-pointed star/octagonal barrel with only 2 elements!
        # For a true flush regular octagon (zero corner spikes): 4 thin slabs at 0, 45, 90, -45
        # OR 2 crossed rectangles of dimensions (2*r) x (2*r*tan(22.5°)) at 0° and 45° + 2 at 90° and -45°?
        # Actually 2 crossed rectangles of (2*r) x (2*r*tan(22.5°)) rotated by 0, 45, 90, -45
        # Wait: a 0° box of [8-r, 8+r] x [8-w, 8+w] plus 90° box of [8-w, 8+w] x [8-r, 8+r]
        # PLUS 45°-rotated versions of both forms an EXACT flush regular octagon!
        w = radius * math.tan(math.pi / 8.0)  # ~0.4142 * r
        eps = 0.008

        def side_uvs(lo: float, hi: float) -> dict[str, list[float]]:
            if uv_y is None:
                return {}
            v0, v1 = uv_y
            return {
                "north": [lo, v0, hi, v1],
                "south": [lo, v0, hi, v1],
                "east": [lo, v0, hi, v1],
                "west": [lo, v0, hi, v1],
                "up": [max(0.0, 8.0 - radius), max(0.0, 8.0 - radius), min(16.0, 8.0 + radius), min(16.0, 8.0 + radius)],
                "down": [max(0.0, 8.0 - radius), max(0.0, 8.0 - radius), min(16.0, 8.0 + radius), min(16.0, 8.0 + radius)],
            }

        face_tex = {
            "north": side_tex,
            "south": side_tex,
            "east": side_tex,
            "west": side_tex,
            "up": cap,
            "down": bot,
        }
        # 4 overlapping bars forming an exact regular octagon (zero corner spikes, clean flat faces).
        configs = [
            (f"{name}_a", 8.0 - radius, 8.0 - w, 8.0 + radius, 8.0 + w, 0.0, 0.0),
            (f"{name}_b", 8.0 - w, 8.0 - radius, 8.0 + w, 8.0 + radius, 0.0, eps),
            (f"{name}_c", 8.0 - radius, 8.0 - w, 8.0 + radius, 8.0 + w, 45.0, eps * 2),
            (f"{name}_d", 8.0 - w, 8.0 - radius, 8.0 + w, 8.0 + radius, 45.0, eps * 3),
        ]
        for cname, x0, z0, x1, z1, ang, dy in configs:
            self.box(
                cname,
                x0,
                y0 + dy,
                z0,
                x1,
                y1 - dy,
                z1,
                face_tex,
                uvs=side_uvs(4.0, 12.0),
                rot_axis="y" if ang != 0.0 else None,
                rot_angle=ang,
                rot_origin=(8.0, (y0 + y1) * 0.5, 8.0),
                shade=shade,
            )
        return self

    def octa_ring(
        self,
        name: str,
        y0: float,
        y1: float,
        inner_r: float,
        outer_r: float,
        outer_tex: str,
        inner_tex: str | None = None,
        rim_tex: str | None = None,
        *,
        shade: bool = True,
    ) -> "ModelBuilder":
        """Builds a TRUE HOLLOW 8-sided nozzle shroud / collar ring centered at (8, y, 8).

        Leaves an open recessed center chamber so the player can look directly into the thruster bell.
        """
        itex = inner_tex or outer_tex
        rtex = rim_tex or outer_tex
        # Half-length of each outer octagonal face so adjacent segments meet cleanly without gaps.
        half_len = outer_r * math.tan(math.pi / 8.0) + 0.12
        thick = max(0.35, outer_r - inner_r)
        eps = 0.006

        # 4 cardinal walls (N/S/E/W) at angle=0, plus 4 diagonal walls rotated 45° around (8, y, 8).
        walls = [
            # (suffix, x0, z0, x1, z1, angle, dy, inner_face)
            ("n", 8.0 - half_len, 8.0 - outer_r, 8.0 + half_len, 8.0 - outer_r + thick, 0.0, 0.0, "south"),
            ("s", 8.0 - half_len, 8.0 + outer_r - thick, 8.0 + half_len, 8.0 + outer_r, 0.0, 0.0, "north"),
            ("w", 8.0 - outer_r, 8.0 - half_len, 8.0 - outer_r + thick, 8.0 + half_len, 0.0, eps, "east"),
            ("e", 8.0 + outer_r - thick, 8.0 - half_len, 8.0 + outer_r, 8.0 + half_len, 0.0, eps, "west"),
            ("nw", 8.0 - half_len, 8.0 - outer_r, 8.0 + half_len, 8.0 - outer_r + thick, 45.0, eps * 2, "south"),
            ("se", 8.0 - half_len, 8.0 + outer_r - thick, 8.0 + half_len, 8.0 + outer_r, 45.0, eps * 2, "north"),
            ("sw", 8.0 - outer_r, 8.0 - half_len, 8.0 - outer_r + thick, 8.0 + half_len, 45.0, eps * 3, "east"),
            ("ne", 8.0 + outer_r - thick, 8.0 - half_len, 8.0 + outer_r, 8.0 + half_len, 45.0, eps * 3, "west"),
        ]
        for suf, x0, z0, x1, z1, ang, dy, in_face in walls:
            ftex = {
                "north": outer_tex,
                "south": outer_tex,
                "east": outer_tex,
                "west": outer_tex,
                "up": rtex,
                "down": rtex,
            }
            ftex[in_face] = itex
            self.box(
                f"{name}_{suf}",
                x0,
                y0 + dy,
                z0,
                x1,
                y1 - dy,
                z1,
                ftex,
                rot_axis="y" if ang != 0.0 else None,
                rot_angle=ang,
                rot_origin=(8.0, (y0 + y1) * 0.5, 8.0),
                shade=shade,
            )
        return self

    def gear_collar(
        self,
        name: str,
        y0: float,
        y1: float,
        inner_r: float,
        tooth_r: float,
        tooth_width: float,
        tex: str,
        cap_tex: str | None = None,
        *,
        count: int = 8,
    ) -> "ModelBuilder":
        """Builds an iconic crenellated / cogged industrial cooling collar (8 or 12 radial teeth)."""
        ctex = cap_tex or tex
        ftex = {f: tex for f in ("north", "south", "east", "west")}
        ftex["up"] = ctex
        ftex["down"] = ctex
        hw = tooth_width * 0.5
        eps = 0.005

        # 8 radial teeth = 4 crossed bars through the center (at 0°, 90°, 45°, -45°),
        # or 8 individual exterior lugs so the hollow interior stays unobstructed!
        angles = [0.0, 45.0] if count == 8 else [0.0, 22.5, 45.0, -22.5]
        idx = 0
        for ang in angles:
            # 4 radial lugs at N, S, E, W rotated by `ang`.
            lugs = [
                (8.0 - hw, 8.0 - tooth_r, 8.0 + hw, 8.0 - inner_r),
                (8.0 - hw, 8.0 + inner_r, 8.0 + hw, 8.0 + tooth_r),
                (8.0 - tooth_r, 8.0 - hw, 8.0 - inner_r, 8.0 + hw),
                (8.0 + inner_r, 8.0 - hw, 8.0 + tooth_r, 8.0 + hw),
            ]
            for x0, z0, x1, z1 in lugs:
                dy = (idx % 4) * eps
                self.box(
                    f"{name}_t{idx}",
                    x0,
                    y0 + dy,
                    z0,
                    x1,
                    y1 - dy,
                    z1,
                    ftex,
                    rot_axis="y" if ang != 0.0 else None,
                    rot_angle=ang,
                    rot_origin=(8.0, (y0 + y1) * 0.5, 8.0),
                )
                idx += 1
        return self

    def radial_struts(
        self,
        name: str,
        y0: float,
        y1: float,
        r_in: float,
        r_out: float,
        width: float,
        tex: str,
        *,
        diagonal: bool = False,
        shade: bool = True,
    ) -> "ModelBuilder":
        """Adds 4 symmetric external structural brackets / energy conduits along the barrel."""
        hw = width * 0.5
        ang = 45.0 if diagonal else 0.0
        lugs = [
            ("n", 8.0 - hw, 8.0 - r_out, 8.0 + hw, 8.0 - r_in),
            ("s", 8.0 - hw, 8.0 + r_in, 8.0 + hw, 8.0 + r_out),
            ("w", 8.0 - r_out, 8.0 - hw, 8.0 - r_in, 8.0 + hw),
            ("e", 8.0 + r_in, 8.0 - hw, 8.0 + r_out, 8.0 + hw),
        ]
        for suf, x0, z0, x1, z1 in lugs:
            self.box(
                f"{name}_{suf}",
                x0,
                y0,
                z0,
                x1,
                y1,
                z1,
                tex,
                rot_axis="y" if diagonal else None,
                rot_angle=ang,
                rot_origin=(8.0, (y0 + y1) * 0.5, 8.0),
                shade=shade,
            )
        return self

    def validate(self) -> list[str]:
        """Validates Minecraft JSON invariants; returns a list of errors (empty == valid)."""
        errs: list[str] = []
        if "particle" not in self.textures:
            errs.append("missing 'particle' texture key")
        for i, el in enumerate(self.elements):
            nm = el.get("name", f"elem_{i}")
            f = el["from"]
            t = el["to"]
            for axis in range(3):
                if f[axis] < -16.0 or t[axis] > 32.0:
                    errs.append(f"{nm}: coord out of [-16, 32] ({f} -> {t})")
                if f[axis] > t[axis]:
                    errs.append(f"{nm}: inverted bounds on axis {axis} ({f} -> {t})")
            if "rotation" in el:
                ang = float(el["rotation"]["angle"])
                if not any(abs(ang - v) < 1e-4 for v in VALID_ANGLES):
                    errs.append(f"{nm}: invalid MC rotation angle {ang}")
            for fname, face in el["faces"].items():
                tkey = face["texture"].lstrip("#")
                if tkey not in self.textures:
                    errs.append(f"{nm}.{fname}: unknown texture #{tkey}")
                uv = face.get("uv", [0, 0, 16, 16])
                if any(v < 0.0 or v > 16.0 for v in uv):
                    errs.append(f"{nm}.{fname}: UV out of [0, 16]: {uv}")
        return errs

    def to_dict(self) -> dict[str, Any]:
        errs = self.validate()
        if errs:
            raise ValueError("Invalid MC model:\n  " + "\n  ".join(errs))
        out: dict[str, Any] = {
            "credit": "Horizon Skycraft Model Studio (Blockbench-compatible)",
            "ambientocclusion": self.ambientocclusion,
        }
        if self.render_type is not None:
            out["render_type"] = self.render_type
        out["textures"] = self.textures
        out["elements"] = self.elements
        out["display"] = self.display
        return out
