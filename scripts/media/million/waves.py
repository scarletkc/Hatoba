"""Starting states: a sea of exactly a million balls with one wave in it, about to break."""

import numpy as np

MILLION = 1_000_000
GRAVITY = 60.0
LENGTH, WIDTH = 220.0, 104.0
# Balls poured at random leave this much between their centres on average.
SPACING = 0.955


def lattice(length, width, top):
    axes = [np.arange(0, length, SPACING), np.arange(0, width, SPACING), np.arange(0.5, top, SPACING)]
    return np.stack(np.meshgrid(*axes, indexing="ij"), -1).reshape(-1, 3)


class Breaker:
    """A wave too steep to stand, so it throws its crest forward."""

    def __init__(self, steep=0.7, second=0.6, shear=22.0, ridge=0.16, claws=1.6, seed=3):
        rng = np.random.default_rng(seed)
        k = 2 * np.pi / LENGTH
        self.start = LENGTH * 0.35
        swell = lambda y: 1 - ridge + ridge * np.cos(2 * np.pi * (y / WIDTH - 0.55))
        phases = rng.uniform(0, 2 * np.pi, 4)
        rough = lambda y: sum(
            np.sin(2 * np.pi * y / WIDTH * m + p) for m, p in zip((7, 11, 13, 17), phases)
        )
        x = lattice(LENGTH, WIDTH, 160)
        turn = k * (x[:, 0] - self.start)
        amp = steep / k * swell(x[:, 1])
        near_crest = np.exp(-(((np.angle(np.exp(1j * turn)) / k) / 16) ** 2))
        surface = amp * (np.cos(turn) + second * steep * np.cos(2 * turn))
        surface += claws * 0.4 * rough(x[:, 1]) * near_crest
        order = np.argpartition(x[:, 2] - surface, MILLION)
        depth = (x[:, 2] - surface)[order[MILLION]]
        keep = order[:MILLION]
        x, turn, amp, near_crest = x[keep], turn[keep], amp[keep], near_crest[keep]
        z = np.clip(x[:, 2], 0, depth + 1.3 * steep / k)
        omega = np.sqrt(GRAVITY * k * np.tanh(k * depth) * (1 + steep**2))
        scale = amp * omega / np.sinh(k * depth)
        height = np.clip((x[:, 2] - depth) / (steep / k), 0, 2)
        u = scale * np.cosh(k * z) * np.cos(turn) + shear * height
        u += claws * 2.2 * rough(x[:, 1]) * height**2 * near_crest
        w = scale * np.sinh(k * z) * np.sin(turn)
        self.x = x + rng.uniform(-0.2, 0.2, x.shape)
        self.v = np.stack([u, 0 * u, w], -1)
        self.speed = omega / k
        self.depth = depth
        # Water moves up a wave's face, not along it, so stripes across the wave stay stripes.
        lane = x[:, 1] + 1.6 * np.sin(x[:, 0] * k * 3)
        stripes = 0.5 + 0.5 * np.sin(2 * np.pi * lane / 13 + 0.9 * np.sin(2 * np.pi * lane / 37))
        self.tint = np.clip(0.8 * stripes + rng.uniform(0, 0.2, len(x)), 0, 1)

    def ride(self, x, t):
        """Move into the frame of the wave: its crest starts at x = 0 and stays near it."""
        out = x.copy()
        out[:, 0] = (x[:, 0] - self.start - self.speed * t + LENGTH / 2) % LENGTH - LENGTH / 2
        return out


class Storm:
    """A rough sea: several swells that cross each other."""

    LENGTH = WIDTH = 200.0
    #         waves along x and y, height, phase
    SWELLS = [(2, 0, 7.0, 0.0), (1, 1, 4.6, 1.0), (3, -1, 2.6, 2.4), (1, -2, 2.8, 4.0), (4, 2, 1.1, 0.7)]

    def __init__(self, seed=5):
        rng = np.random.default_rng(seed)
        x = lattice(self.LENGTH, self.WIDTH, 60)
        depth = MILLION * SPACING**3 / self.LENGTH / self.WIDTH
        surface = np.zeros(len(x))
        v = np.zeros_like(x)
        z = np.clip(x[:, 2], 0, depth * 1.6)
        for m, n, amp, phase in self.SWELLS:
            kx, ky = 2 * np.pi * m / self.LENGTH, 2 * np.pi * n / self.WIDTH
            k = np.hypot(kx, ky)
            turn = kx * x[:, 0] + ky * x[:, 1] + phase
            omega = np.sqrt(GRAVITY * k * np.tanh(k * depth))
            surface += amp * np.cos(turn)
            along = 1.1 * amp * omega * np.cosh(k * z) / np.sinh(k * depth) * np.cos(turn)
            v[:, 0] += along * kx / k
            v[:, 1] += along * ky / k
            v[:, 2] += 1.1 * amp * omega * np.sinh(k * z) / np.sinh(k * depth) * np.sin(turn)
        keep = np.argpartition(x[:, 2] - surface, MILLION)[:MILLION]
        x, self.v = x[keep], v[keep]
        self.x = x + rng.uniform(-0.2, 0.2, x.shape)
        lane = x[:, 1] + 6 * np.sin(x[:, 0] * 2 * np.pi / 100) + 3 * np.sin(x[:, 0] * 2 * np.pi / 40)
        stripes = 0.5 + 0.5 * np.sin(2 * np.pi * lane / 20)
        self.tint = np.clip(0.75 * stripes + rng.uniform(0, 0.25, len(x)), 0, 1)
