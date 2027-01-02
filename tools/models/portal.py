#!/usr/bin/env python3
"""Procedural high-craft 128x128 cosmic wormhole textures for `skycraft:rift_portal`.

Fuses all 3 concept art references:
1. Prismatic cosmic nebula spiral vortex (solar gold -> magenta -> violet -> electric cyan)
2. Blazing incandescent electric-violet / sapphire / white-hot plasma ring tearing space open
3. Deep starry black-hole event horizon core with billowing violet-cyan outer nebula clouds & starlight
"""

from __future__ import annotations

import math

RGBA = tuple[int, int, int, int]


def _clamp01(v: float) -> float:
    return 0.0 if v < 0.0 else (1.0 if v > 1.0 else v)


def _clamp8(v: float) -> int:
    return max(0, min(255, int(round(v))))


def _smoothstep(e0: float, e1: float, x: float) -> float:
    if e0 == e1:
        return 0.0
    t = _clamp01((x - e0) / (e1 - e0))
    return t * t * (3.0 - 2.0 * t)


def _hash2(ix: int, iy: int, seed: int = 0) -> float:
    n = (ix * 374761393 + iy * 668265263 + seed * 1442695041) & 0xFFFFFFFF
    n = ((n ^ (n >> 13)) * 1274126177) & 0xFFFFFFFF
    return ((n ^ (n >> 16)) & 0xFFFF) / 65535.0


def _vnoise(x: float, y: float, seed: int = 0) -> float:
    ix = math.floor(x)
    iy = math.floor(y)
    fx = x - ix
    fy = y - iy
    ux = fx * fx * (3.0 - 2.0 * fx)
    uy = fy * fy * (3.0 - 2.0 * fy)
    a = _hash2(ix, iy, seed)
    b = _hash2(ix + 1, iy, seed)
    c = _hash2(ix, iy + 1, seed)
    d = _hash2(ix + 1, iy + 1, seed)
    return a + (b - a) * ux + (c - a) * uy + (a - b - c + d) * ux * uy


def _fbm(x: float, y: float, octaves: int = 4, seed: int = 0) -> float:
    val = 0.0
    amp = 0.5
    freq = 1.0
    norm = 0.0
    for o in range(octaves):
        val += amp * _vnoise(x * freq, y * freq, seed + o * 31)
        norm += amp
        freq *= 2.05
        amp *= 0.52
    return val / max(norm, 1e-6)


def _polar_fbm(r: float, theta: float, freq_ang: float, freq_rad: float, seed: int) -> float:
    """Seam-free polar fBM noise sampled on a 2D ring so there is zero angular seam at +-pi."""
    cx = math.cos(theta) * freq_ang
    cy = math.sin(theta) * freq_ang
    # Fold radial coordinate smoothly into the 2D noise domain
    return _fbm(cx + r * freq_rad * 0.65, cy + r * freq_rad * 0.65, octaves=4, seed=seed)


def _mix_rgb(a: tuple[float, float, float], b: tuple[float, float, float], t: float) -> tuple[float, float, float]:
    t = _clamp01(t)
    return (
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    )


def _prismatic_palette(phase: float) -> tuple[float, float, float]:
    """Smooth 4-stop cosmic nebula wheel matching Ref #1 (Gold -> Magenta -> Violet -> Cyan -> Gold)."""
    p = phase % 1.0
    gold = (255.0, 188.0, 68.0)
    crimson_mag = (232.0, 64.0, 178.0)
    violet = (128.0, 68.0, 255.0)
    cyan = (46.0, 218.0, 246.0)
    if p < 0.25:
        return _mix_rgb(gold, crimson_mag, p / 0.25)
    if p < 0.55:
        return _mix_rgb(crimson_mag, violet, (p - 0.25) / 0.30)
    if p < 0.80:
        return _mix_rgb(violet, cyan, (p - 0.55) / 0.25)
    return _mix_rgb(cyan, gold, (p - 0.80) / 0.20)


def make_event_horizon_tex(size: int = 128) -> list[RGBA]:
    """Deep black-hole event horizon void speckled with pinpoint cosmic starfield & faint violet rim."""
    pixels: list[RGBA] = []
    half = (size - 1) * 0.5
    for y in range(size):
        ny = (y - half) / half
        for x in range(size):
            nx = (x - half) / half
            r = math.hypot(nx, ny)
            if r >= 0.99:
                pixels.append((0, 0, 0, 0))
                continue
            theta = math.atan2(ny, nx)
            # Soft feather near outer edge of core disc
            edge_alpha = 1.0 - _smoothstep(0.74, 0.98, r)
            # Deep cosmic void gradient: pitch-black abyss at center -> deep indigo near event horizon
            rim_glow = _smoothstep(0.45, 0.90, r)
            neb = _polar_fbm(r * 2.0, theta + r * 3.0, 2.2, 2.5, seed=7)
            cr = 6.0 + rim_glow * (38.0 + 48.0 * neb)
            cg = 5.0 + rim_glow * (22.0 + 44.0 * neb)
            cb = 16.0 + rim_glow * (88.0 + 96.0 * neb)

            # Twinkling deep-space stars inside the black hole window
            star_cell = _hash2(x, y, 101)
            if star_cell > 0.986 and r < 0.82:
                br = (star_cell - 0.986) / 0.014
                tint = _hash2(x, y, 107)
                if tint < 0.33:
                    sc = (190.0, 238.0, 255.0)
                elif tint < 0.66:
                    sc = (232.0, 192.0, 255.0)
                else:
                    sc = (255.0, 244.0, 224.0)
                cr = min(255.0, cr + sc[0] * (0.45 + 0.55 * br))
                cg = min(255.0, cg + sc[1] * (0.45 + 0.55 * br))
                cb = min(255.0, cb + sc[2] * (0.45 + 0.55 * br))

            a = _clamp8(edge_alpha * 248.0)
            pixels.append((_clamp8(cr), _clamp8(cg), _clamp8(cb), a))
    return pixels


def make_plasma_ring_tex(size: int = 128) -> list[RGBA]:
    """Incandescent electric-violet / sapphire / white-hot plasma ring (Ref #2 signature look)."""
    pixels: list[RGBA] = []
    half = (size - 1) * 0.5
    for y in range(size):
        ny = (y - half) / half
        for x in range(size):
            nx = (x - half) / half
            r = math.hypot(nx, ny)
            if r >= 0.99 or r < 0.25:
                pixels.append((0, 0, 0, 0))
                continue
            theta = math.atan2(ny, nx)
            # Warp ring radius with layered plasma turbulence for crackling energy edge
            n1 = _polar_fbm(r, theta, 3.0, 3.5, seed=21)
            n2 = _polar_fbm(r * 1.8, theta + 1.1, 6.0, 5.0, seed=37)
            ring_r = 0.64 + (n1 - 0.5) * 0.08 + (n2 - 0.5) * 0.04
            dist = abs(r - ring_r)

            # Razor-bright white-hot core filament + wide electric violet/sapphire bloom
            core = math.exp(-(dist * dist) / (0.028 * 0.028))
            inner_arc = math.exp(-(dist * dist) / (0.085 * 0.085)) * (0.55 + 0.75 * n2)
            cloud = math.exp(-(dist * dist) / (0.20 * 0.20)) * (0.25 + 0.85 * n1) * _smoothstep(0.32, 0.56, r)
            outer_fade = 1.0 - _smoothstep(0.76, 0.98, r)
            intensity = _clamp01((core * 1.25 + inner_arc * 0.75 + cloud * 0.55) * outer_fade)

            # Color transition around the ring: electric sapphire blue on one side, blazing violet-magenta on other (Ref #2!)
            ang_mix = 0.5 + 0.5 * math.sin(theta + n1 * 1.8)
            violet = (168.0, 74.0, 255.0)
            sapphire = (62.0, 152.0, 255.0)
            hot_white = (242.0, 246.0, 255.0)
            base = _mix_rgb(violet, sapphire, ang_mix)
            col = _mix_rgb(base, hot_white, _clamp01(core * 0.92 + inner_arc * 0.25))

            a = _clamp8(_clamp01(intensity * 1.15) * 255.0)
            if a < 4:
                pixels.append((0, 0, 0, 0))
            else:
                pixels.append((_clamp8(col[0]), _clamp8(col[1]), _clamp8(col[2]), a))
    return pixels


def make_nebula_swirl_tex(size: int = 128) -> list[RGBA]:
    """Swirling prismatic cosmic nebula spiral arms funneling into the dark center (Ref #1!)."""
    pixels: list[RGBA] = []
    half = (size - 1) * 0.5
    for y in range(size):
        ny = (y - half) / half
        for x in range(size):
            nx = (x - half) / half
            r = math.hypot(nx, ny)
            if r >= 0.99 or r < 0.22:
                pixels.append((0, 0, 0, 0))
                continue
            theta = math.atan2(ny, nx)

            # Logarithmic 3-arm cosmic vortex spiral
            twist = 3.8 * math.log(max(r, 0.12) + 0.15)
            n_cloud = _polar_fbm(r * 1.6, theta - twist * 0.35, 2.8, 3.2, seed=53)
            n_wisp = _polar_fbm(r * 2.4, theta + twist * 0.55, 5.2, 4.5, seed=71)

            arm_angle = 3.0 * theta + twist * 2.1 + (n_cloud - 0.5) * 2.2
            arms = 0.5 + 0.5 * math.sin(arm_angle)
            arms = arms ** 1.45

            # Hollow out the center for the event horizon core & feather outer cloud edge
            inner_mask = _smoothstep(0.24, 0.44, r)
            outer_mask = 1.0 - _smoothstep(0.56, 0.98, r)
            # Bright inner accretion lip around r ≈ 0.42..0.56
            accretion = math.exp(-((r - 0.44) ** 2) / (0.12 * 0.12))

            density = inner_mask * outer_mask * (0.28 + 0.72 * arms) * (0.45 + 0.75 * n_wisp)
            density = _clamp01(density + accretion * 0.48 * outer_mask * (0.5 + 0.5 * n_cloud))

            # Color wheel sweeping continuously around the vortex (Ref #1: Gold -> Magenta -> Violet -> Cyan!)
            phase = (theta / (2.0 * math.pi)) + r * 0.28 + (n_cloud - 0.5) * 0.14
            base = _prismatic_palette(phase)
            # Hot bright inner rim glow where matter accelerates into the singularity
            hot = (255.0, 246.0, 224.0)
            col = _mix_rgb(base, hot, _clamp01(accretion * 0.55 * arms))

            a = _clamp8(_clamp01(density * 1.18) * 235.0)
            if a < 4:
                pixels.append((0, 0, 0, 0))
            else:
                pixels.append((_clamp8(col[0]), _clamp8(col[1]), _clamp8(col[2]), a))
    return pixels


def make_outer_halo_tex(size: int = 128) -> list[RGBA]:
    """Billowing violet-cyan outer cosmic mist, arcane navigation ring ticks, and drifting starlight."""
    pixels: list[RGBA] = []
    half = (size - 1) * 0.5
    for y in range(size):
        ny = (y - half) / half
        for x in range(size):
            nx = (x - half) / half
            r = math.hypot(nx, ny)
            if r >= 0.99 or r < 0.35:
                pixels.append((0, 0, 0, 0))
                continue
            theta = math.atan2(ny, nx)
            n1 = _polar_fbm(r * 1.4, theta, 2.4, 2.8, seed=89)
            n2 = _polar_fbm(r * 2.5, theta - 0.7, 5.0, 4.2, seed=97)

            # Soft outer nebula aura fading smoothly into the sky
            ring_env = _smoothstep(0.38, 0.56, r) * (1.0 - _smoothstep(0.60, 0.98, r))
            mist = ring_env * (0.20 + 0.80 * (n1 * 0.65 + n2 * 0.35))

            # Subtle glowing cyan energy ring filament & starry compass ticks (Ref #3 sky-ship energy trails!)
            ring_line = math.exp(-((r - 0.58) ** 2) / (0.016 * 0.016)) * (0.55 + 0.45 * math.sin(theta * 12.0))
            outer_ticks = (
                math.exp(-((r - 0.72) ** 2) / (0.012 * 0.012))
                * _smoothstep(0.65, 0.95, abs(math.cos(theta * 8.0)))
            )

            # Drifting bright cosmic dust sparkles around the portal rim
            spark = 0.0
            sp = _hash2(x, y, 131)
            if sp > 0.984 and 0.48 < r < 0.92:
                spark = ((sp - 0.984) / 0.016) * (1.0 - _smoothstep(0.75, 0.94, r))

            violet_mist = (128.0, 62.0, 232.0)
            cyan_energy = (88.0, 234.0, 255.0)
            col = _mix_rgb(violet_mist, cyan_energy, _clamp01(0.28 + 0.42 * n2 + ring_line * 0.8 + outer_ticks * 0.8))
            if spark > 0.0:
                col = _mix_rgb(col, (245.0, 252.0, 255.0), spark)

            alpha_f = _clamp01(mist * 0.72 + ring_line * 0.65 + outer_ticks * 0.48 + spark * 0.95)
            a = _clamp8(alpha_f * 225.0)
            if a < 4:
                pixels.append((0, 0, 0, 0))
            else:
                pixels.append((_clamp8(col[0]), _clamp8(col[1]), _clamp8(col[2]), a))
    return pixels


def generate_portal_textures() -> dict[str, tuple[int, list[RGBA]]]:
    """Return all 128x128 procedural cosmic wormhole textures for `skycraft:rift_portal`."""
    return {
        "block/rift_event_horizon": (128, make_event_horizon_tex(128)),
        "block/rift_plasma_ring": (128, make_plasma_ring_tex(128)),
        "block/rift_nebula_swirl": (128, make_nebula_swirl_tex(128)),
        "block/rift_outer_halo": (128, make_outer_halo_tex(128)),
    }
