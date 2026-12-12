"""Manifold bevels for the pier, the breaking wave, host cards and keys."""

from functools import lru_cache

import mapbox_earcut
import numpy as np


def arc(x, y, r, start, stop, n=24):
    a = np.radians(np.linspace(start, stop, n))
    return np.array([x + r * np.cos(a), y + r * np.sin(a)]).T


@lru_cache(None)
def plate(w, h, r, d, bevel):
    x, y = w / 2 - r, h / 2 - r
    path = np.vstack(
        [arc(x, y, r, 0, 90), arc(-x, y, r, 90, 180), arc(-x, -y, r, 180, 270), arc(x, -y, r, 270, 360)]
    )
    return solid(path, d, bevel)


@lru_cache(None)
def pier():
    path = np.vstack(
        [
            arc(0.768, 0.839, 0.233, 0, 180),
            arc(0.465, 0.016, 0.07, 0, -90, 9),
            arc(-0.465, 0.016, 0.07, -90, -180, 9),
            arc(-0.768, 0.839, 0.233, 0, 180),
            arc(-0.768, -1.58, 0.233, 180, 360),
            arc(-0.465, -0.427, 0.07, 180, 90, 9),
            arc(0.465, -0.427, 0.07, 90, 0, 9),
            arc(0.768, -1.58, 0.233, 180, 360),
        ]
    )
    return solid(path, 0.29, 0.067)


@lru_cache(None)
def ocean():
    x = np.linspace(1.86, -1.86, 170)
    path = np.vstack(
        [
            arc(1.86, -0.768, 0.09, 0, 90),
            np.column_stack([x, -0.75 + 0.08 * np.cos(np.pi * x)])[1:-1],
            arc(-1.86, -0.768, 0.09, 90, 180),
            arc(-1.06, -1.06, 0.89, 180, 270),
            arc(1.06, -1.06, 0.89, 270, 360),
        ]
    )
    return solid(path, 0.14, 0.038)


def solid(path, depth, bevel):
    """Use the inset contour for the cap so concave profiles have a watertight join."""
    edge = np.roll(path, -1, axis=0) - path
    tangent = edge / np.linalg.norm(edge, axis=1)[:, None]
    outward = tangent[:, ::-1] * [1, -1]
    normal = outward + np.roll(outward, 1, axis=0)
    normal /= np.linalg.norm(normal, axis=1)[:, None]
    inset = normal / np.sum(normal * outward, axis=1)[:, None]
    rings = []
    for sign in (1, -1):
        angles = np.linspace(np.pi / 2, 0, 9)[::sign]
        for a in angles:
            xy = path - inset * bevel * (1 - np.cos(a))
            z = sign * (depth / 2 - bevel * (1 - np.sin(a)))
            rings.append(
                np.column_stack([xy, np.full(len(xy), z), normal * np.cos(a), np.full(len(xy), np.sin(a) * sign)])
            )
    count = len(path)
    cap = mapbox_earcut.triangulate_float64(rings[0][:, :2], np.array([count], "u4"))
    first = np.arange(count * (len(rings) - 1))
    nxt = first + 1 - (first % count == count - 1) * count
    wall = np.column_stack([first, first + count, nxt, nxt, first + count, nxt + count])
    indices = np.concatenate([cap, wall.ravel(), cap[::-1] + count * (len(rings) - 1)])
    return np.ascontiguousarray(np.vstack(rings), "f4"), indices.astype("u4")


def transform(x=0, y=0, z=0, rx=0, ry=0, rz=0, size=1):
    a, b, c = np.radians([rx, ry, rz])
    sa, sb, sc = np.sin([a, b, c])
    ca, cb, cc = np.cos([a, b, c])
    return np.array(
        [
            [cc * cb * size, (cc * sb * sa - sc * ca) * size, (cc * sb * ca + sc * sa) * size, x],
            [sc * cb * size, (sc * sb * sa + cc * ca) * size, (sc * sb * ca - cc * sa) * size, y],
            [-sb * size, cb * sa * size, cb * ca * size, z],
            [0, 0, 0, 1],
        ],
        "f4",
    )
