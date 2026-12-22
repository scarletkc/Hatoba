"""A Million: every shot of the film, simulated and rendered."""

import argparse
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import cv2
import numpy as np
from scipy.interpolate import PchipInterpolator

import waves
from waves import MILLION

FPS = 60
BASE = Path(__file__).resolve().parent
OUT = BASE / "out"
SIZES = {"wide": (2560, 1440), "tall": (1080, 1920)}
HIDDEN = (0.0, 0.0, -60.0)


def ease(x):
    x = np.clip(x, 0, 1)
    return x * x * x * (x * (6 * x - 15) + 10)


def keys(*rows):
    """A smooth path through rows of (time, value, value, ...)."""
    rows = np.array(rows, float)
    path = PchipInterpolator(rows[:, 0], rows[:, 1:])
    return lambda t: path(np.clip(t, rows[0, 0], rows[-1, 0]))


def orbit(target, distance, heading, height):
    """A point this far from `target`, by heading and height in degrees."""
    a, b = np.radians(heading), np.radians(height)
    way = np.array([np.cos(a) * np.cos(b), np.sin(a) * np.cos(b), np.sin(b)])
    return np.asarray(target, float) + distance * way


def shown(balls, eye, ball):
    """How much of a ball can be seen past the others, from 0 to 1."""
    way = eye - ball
    far = np.linalg.norm(way)
    way = way / far
    rest = balls - ball
    along = rest @ way
    aside = np.sqrt(np.maximum((rest**2).sum(1) - along**2, 0))
    front = (along > 0.2) & (along < far)
    return float(1 - np.clip(1 - aside[front], 0, 1).sum().clip(0, 1))


class Take:
    """One shot, from `start` to `end` in the film."""

    start = end = 0.0

    def __init__(self, studio):
        self.studio = studio
        studio.balls("sea", MILLION)
        studio.balls("one", 1, orange=True)
        self.setup()

    def setup(self):
        pass

    def show(self, x, v, foam=None, tint=None, one=None, one_v=None):
        """Put the balls in place, with ball number `one` in orange."""
        x = np.array(x, "f")
        if np.isscalar(one):
            spot, one_v = x[one].copy(), v[one].copy()
            x[one] = HIDDEN
        else:
            spot = np.asarray(HIDDEN if one is None else one)
        if one_v is None:
            one_v = np.zeros(3)
        self.studio.place("sea", x, v, foam, tint)
        self.studio.place("one", spot[None], np.asarray(one_v)[None])
        return spot


# --- 1 to 1,000,000 ---------------------------------------------------------------------------

FIRST_STEP, STEP = 2.4, 1.2
SIDE = 100


def cube():
    """Lattice places for a million balls, the orange one first, and the drop each belongs to."""
    i = np.arange(MILLION)
    digits = [(i // 10**d) % 10 for d in range(6)]
    # Row, square, cube, then a row, a square and a cube of those.
    x = digits[0] + 10 * digits[3]
    y = digits[1] + 10 * digits[4]
    z = digits[2] + 10 * digits[5]
    step = np.zeros(MILLION, int)
    unit = np.zeros(MILLION, int)
    for d in range(6):
        step = np.where(digits[d] > 0, d, step)
        unit = np.where(digits[d] > 0, digits[d], unit)
    unit[0] = 0
    return np.stack([x, y, z], -1).astype("f") + [0, 0, 0.5], step, unit


def shade(places):
    """Blues that differ a little by ball and a lot by block of a thousand."""
    rng = np.random.default_rng(11)
    block = (places // 10).astype(int)
    of_block = rng.random((10, 10, 10))[block[:, 0], block[:, 1], block[:, 2]]
    return 0.55 * of_block + 0.45 * rng.random(len(places))


BOUNCES = [(0.42, 0.62), (1.04, 0.44), (1.48, 0.29), (1.77, 0.18), (1.95, 0.1)]


def drop_height(t):
    """The first ball: it falls in, then bounces lower each time."""
    if t < BOUNCES[0][0]:
        return 9.0 * (1 - (t / BOUNCES[0][0]) ** 2)
    for at, length in BOUNCES:
        if at <= t < at + length:
            u = (t - at) / length
            return 9.0 * (length / 2 / BOUNCES[0][0]) ** 2 * 4 * u * (1 - u)
    return 0.0


class Count(Take):
    start, end = 0.0, 10.8
    HEIGHT = np.array([3.5, 7, 13, 32, 55, 120.0])
    FALL = np.array([0.34, 0.36, 0.38, 0.42, 0.46, 0.55])
    RIPPLE = np.array([0, 0.04, 0.05, 0.05, 0.07, 0.16])

    def setup(self):
        self.places, step, unit = cube()
        extent = np.array([1, 10, 10, 10, 100, 100.0])[step]
        reach = np.where(
            step == 0, 0, np.where(step < 3, self.places[:, 0] % 10, self.places[:, :2].sum(1) / 2)
        )
        self.lands = (
            FIRST_STEP + STEP * step + STEP / 10 * (unit - 1) + self.RIPPLE[step] * reach / extent
        )
        self.height, self.fall = self.HEIGHT[step], self.FALL[step]
        # Waiting under the floor, apart: a ray through a pile of them would have to test every one.
        self.store = self.places * 3 + [-150, -150, -400]
        self.tint = shade(self.places)
        self.studio.aim_sun(-0.75, -0.25, 0.85)
        self.studio.set(haze_near=350, haze_far=2200)
        #             time  target        distance heading height lens
        self.wide = keys(
            (0.0, 0, 0, 1.5, np.log(8.5), 262, 7, 32),
            (2.2, 0.5, 0, 1.0, np.log(10), 256, 9, 32),
            (3.3, 4, 0, 0.8, np.log(15), 250, 14, 32),
            (4.5, 4.5, 4, 0.5, np.log(25), 244, 25, 32),
            (5.7, 5, 5, 3.5, np.log(34), 238, 20, 32),
            (6.9, 34, 5, 4, np.log(118), 246, 14, 30),
            (8.1, 45, 42, 0, np.log(205), 237, 24, 30),
            (9.6, 48, 48, 44, np.log(268), 231, 5, 28),
            (10.8, 48, 48, 46, np.log(252), 229, 3.2, 28),
        )
        self.tall = keys(
            (0.0, 0, 0, 1.6, np.log(12), 262, 7, 32),
            (2.2, 0.5, 0, 1.2, np.log(14), 256, 9, 32),
            (3.3, 4.5, 0, 0.8, np.log(28), 252, 14, 32),
            (4.5, 4.5, 4.5, 0.5, np.log(42), 236, 28, 32),
            (5.7, 5, 5, 3.5, np.log(48), 232, 20, 32),
            (6.9, 45, 5, 4, np.log(265), 252, 14, 30),
            (8.1, 48, 46, 0, np.log(330), 233, 27, 30),
            (9.6, 49, 49, 46, np.log(345), 228, 5, 28),
            (10.8, 49, 49, 48, np.log(325), 227, 3.2, 28),
        )

    def height_at(self, t):
        early = (self.lands - t) / self.fall
        z = np.where(early > 0, self.height * (1 - (1 - np.clip(early, 0, 1)) ** 2), 0)
        # One small hop on landing.
        after = np.clip((t - self.lands) / 0.16, 0, 1)
        z += np.where(early <= 0, self.height * 0.02 * 4 * after * (1 - after), 0)
        return z, early < 1

    def frame(self, t):
        z0, shown = self.height_at(t)
        z1, _ = self.height_at(t + 1 / FPS)
        x = self.places + 0.0
        x[:, 2] += z0
        x[~shown] = self.store[~shown]
        v = np.zeros_like(x)
        v[:, 2] = np.where(shown, z1 - z0, 0)
        up = drop_height(t)
        rise = drop_height(t + 1 / FPS) - up
        x[0] = (0, 0, 0.5 + up)
        v[0] = (0, 0, rise if abs(rise) < 1 else 0)
        self.show(x, v, np.zeros(len(x)), self.tint, 0)

    def camera(self, t, tall):
        a = (self.tall if tall else self.wide)(t)
        eye = orbit(a[:3], np.exp(a[3]), a[4], a[5])
        eye[2] = max(eye[2], 0.4)
        focus = (0, 0, 0.5) if t < 5.4 else None
        far = np.exp(a[3])
        self.studio.set(haze_near=1.6 * far, haze_far=6.5 * far)
        self.studio.look(eye, a[:3], a[6], focus=focus, fstop=1.2)


# --- the cube rises and falls -----------------------------------------------------------------

HOVER = 45.0


class Lift(Take):
    start, end = 10.8, 15.0

    def setup(self):
        self.places, _, _ = cube()
        self.tint = shade(self.places)
        self.shake = np.random.default_rng(5).normal(size=(MILLION, 3)).astype("f")
        self.studio.aim_sun(-0.75, -0.25, 0.85)
        self.studio.set(haze_near=60, haze_far=800)

    def lift(self, t):
        return HOVER * ease((t - self.start - 0.5) / 2.3)

    def frame(self, t):
        x = self.places + 0.0
        up = self.lift(t)
        x[:, 2] += up
        u = t - self.start
        tremble = 0.035 * ease(u / 0.5) * (1 - ease((u - 2.2) / 0.8))
        x += self.shake * tremble * np.sin(t * 71 + self.shake[:, ::-1] * 9)
        v = np.zeros_like(x)
        v[:, 2] = self.lift(t + 1 / FPS) - up
        x[0], v[0] = (0, 0, 0.5), 0
        self.show(x, v, np.zeros(len(x)), self.tint, 0)

    def camera(self, t, tall):
        u = ease((t - self.start) / 3.6)
        far = 1.35 if tall else 1.0
        eye = np.array([-7.5 - 3 * u, -11 - 4 * u, 1.5 - 0.6 * u]) * [far, far, 1]
        target = np.array([3 + 3 * u, 5 + 5 * u, 2.6 + 6.5 * u])
        self.studio.look(eye, target, 20, focus=(0, 0, 0.5), fstop=1.4)


class Baked(Take):
    """A shot whose balls are simulated first and filmed afterwards."""

    LO, SIZE = (0.0, 0.0, 0.0), (1.0, 1.0, 1.0)
    # The film time over which the ball that turns orange should be easy to see.
    watch = None

    @classmethod
    def path(cls):
        return OUT / "bake" / f"{cls.__name__.lower()}.npy"

    @classmethod
    def count(cls):
        # One more than the film shows, for the last frame's motion.
        return round((cls.end - cls.start) * FPS) + 1

    @classmethod
    def clock(cls, t):
        """Seconds of simulation at film time `t`."""
        return t - cls.start

    @classmethod
    def begin(cls):
        """The simulation at time zero, and every ball's tint."""
        raise NotImplementedError

    @classmethod
    def view(cls, x, now):
        """From the simulation's place to the film's."""
        return x

    @classmethod
    def change(cls, sim, t):
        """Adjust the simulation as the film reaches `t`."""

    @classmethod
    def bake(cls):
        cls.path().parent.mkdir(parents=True, exist_ok=True)
        cls.path().with_suffix(".one.npy").unlink(missing_ok=True)
        sim, tint = cls.begin()
        # Position in 65536ths of the box, and foam in the last column.
        out = np.lib.format.open_memmap(cls.path(), "w+", np.uint16, (cls.count(), MILLION, 4))
        np.save(cls.path().with_suffix(".tint.npy"), tint.astype("f"))
        now, noise = 0.0, []
        for f in range(cls.count()):
            t = cls.start + f / FPS
            cls.change(sim, t)
            to = cls.clock(t)
            while now < to - 1e-6:
                dt = min(1 / 120, to - now)
                sim.step(dt)
                now += dt
            x, v, foam = sim.state()
            x = cls.view(x, now)
            unit = (x - cls.LO) / cls.SIZE
            out[f, :, :3] = np.clip(unit * 65535, 0, 65535).round()
            out[f, :, 3] = (np.clip(foam, 0, 1) * 65535).round()
            noise.append([np.linalg.norm(v, axis=1).mean(), foam.mean(), (foam > 0.4).sum()])
        out.flush()
        np.save(cls.path().with_suffix(".noise.npy"), np.array(noise))
        print(f"{cls.__name__.lower()} baked", flush=True)

    def setup(self):
        self.data = np.load(self.path(), mmap_mode="r")
        self.tint = np.load(self.path().with_suffix(".tint.npy"))
        self.light()
        chosen = self.path().with_suffix(".one.npy")
        self.one = int(np.load(chosen)) if chosen.exists() else self.choose()
        np.save(chosen, self.one)

    def light(self):
        self.studio.aim_sun(-0.75, -0.25, 0.85)
        self.studio.set(haze_near=120, haze_far=1100)

    def read(self, f):
        raw = np.asarray(self.data[int(np.clip(f, 0, len(self.data) - 1))])
        return raw[:, :3] * (np.array(self.SIZE, "f") / 65535) + np.array(self.LO, "f"), raw[:, 3] / 65535

    def state(self, t):
        f = round((t - self.start) * FPS)
        x, foam = self.read(f)
        v = self.read(f + 1)[0] - x
        # A ball that left one side and came back on the other didn't cross the frame.
        v[np.abs(v).max(1) > 12] = 0
        return x, v, foam

    def frame(self, t):
        x, v, foam = self.state(t)
        self.show(x, v, foam, self.tint, self.one)

    def choose(self):
        """The ball that the camera sees best for the whole shot."""
        first, last = self.watch or (self.start, self.end)
        score = np.zeros(MILLION, "f")
        for t in np.linspace(first, last - 1 / FPS, 24):
            x, _ = self.read(round((t - self.start) * FPS))
            self.camera(t, True)
            seen, near = self.visible(x)
            score[seen] += np.clip(near, 0, 1)
        return int(score.argmax())

    def visible(self, x, w=360, h=640):
        """Balls that nothing hides, and how much each one stands out, from 0 to 1."""
        camera = self.studio.camera
        turn = np.array(camera.rotation_quaternion.to_matrix())
        local = (x - np.array(camera.location)) @ turn
        depth = -local[:, 2]
        ahead = np.flatnonzero(depth > 2)
        focal = camera.data.lens / 24 * h
        px = local[ahead, 0] / depth[ahead] * focal + w / 2
        py = local[ahead, 1] / depth[ahead] * focal + h / 2
        size = focal / depth[ahead]
        inside = (px > 0) & (px < w) & (py > 0) & (py < h)
        ahead, px, py, size = ahead[inside], px[inside], py[inside], size[inside]
        order = np.argsort(size)
        ahead, px, py, size = ahead[order], px[order], py[order], size[order]
        front = np.full((h, w), -1)
        reach = np.clip((size / 2).astype(int), 0, 12)
        for r in range(reach.max(initial=0) + 1):
            here = np.flatnonzero(reach >= r)
            for dx, dy in {(r, 0), (-r, 0), (0, r), (0, -r), (r, r), (-r, r), (r, -r), (-r, -r)}:
                ix = np.clip(px[here] + dx * 0.8, 0, w - 1).astype(int)
                iy = np.clip(py[here] + dy * 0.8, 0, h - 1).astype(int)
                # Later writes win, and the nearest balls come last.
                old = front[iy, ix]
                front[iy, ix] = np.maximum(old, here)
        shown = np.flatnonzero(front[py.astype(int), px.astype(int)] == np.arange(len(ahead)))
        middle = 1 - np.hypot(px[shown] / w - 0.5, py[shown] / h - 0.5) * 0.9
        return ahead[shown], middle * np.clip(size[shown] / 16, 0.1, 1)

    def track(self, smooth=14):
        """The orange ball's path, without its jitter."""
        from scipy.ndimage import gaussian_filter1d

        raw = np.asarray(self.data[:, self.one, :3]) * (np.array(self.SIZE) / 65535) + self.LO
        return gaussian_filter1d(raw, smooth, axis=0, mode="nearest")


class Fall(Baked):
    """Drop the cube, and film it from outside."""

    start, end = 15.0, 17.4
    SIZE = (720.0, 720.0, 180.0)
    LO = (50 - SIZE[0] / 2, 50 - SIZE[1] / 2, 0.0)
    FIRST = (0.0, 0.0, 0.5)

    @classmethod
    def clock(cls, t):
        # Full speed to the impact, then slower.
        u = t - cls.start
        return u if u < 1.2 else 1.2 + (u - 1.2) * 0.62

    @classmethod
    def begin(cls):
        from solver import Balls

        places, _, _ = cube()
        x = places + np.random.default_rng(2).uniform(-0.01, 0.01, places.shape)
        x[1:, 2] += HOVER
        x[0] = cls.FIRST
        sim = Balls(x, np.zeros_like(x), cls.LO, cls.SIZE, gravity=62.5, flip=0.985)
        sim.fast, sim.sweeps = 75, 50
        return sim, shade(places)

    def choose(self):
        return 0

    def camera(self, t, tall):
        u = (t - self.start) / (self.end - self.start)
        eye = orbit((50, 50, 0), (350 if tall else 235) + 30 * u, 226 - 5 * u, 2.4 + 5 * ease(u))
        self.studio.look(eye, (50, 50, 58 - 20 * ease(u * 1.2)), 24)


class Bloom(Fall):
    """The same fall from straight above."""

    start, end = 17.4, 19.2

    @classmethod
    def clock(cls, t):
        return 1.05 + (t - cls.start) * 0.62

    def camera(self, t, tall):
        u = (t - self.start) / (self.end - self.start)
        high = (560 if tall else 300) + 60 * u
        self.studio.look((50, 49.9, high), (50, 50, 0), 28, roll=0.25 + 0.4 * u)


class Chase(Fall):
    """The flood arrives, seen from behind the orange ball."""

    start, end = 19.2, 22.8
    FIRST = (-34.0, -41.0, 0.5)

    @classmethod
    def clock(cls, t):
        u = t - cls.start
        return 0.95 + u * 0.27

    def camera(self, t, tall):
        u = (t - self.start) / (self.end - self.start)
        away = np.array([-0.64, -0.77, 0])
        eye = np.array(self.FIRST) + away * (9.5 if tall else 7.5) + [0.6, -0.4, 0.7]
        self.studio.look(eye, eye - away * 10 + [0, 0, 2.6 - 0.9 * u], 19, focus=self.FIRST, fstop=2.0)


# --- the sea ----------------------------------------------------------------------------------


class Swell(Baked):
    start, end = 22.8, 28.8
    LO, SIZE = (0.0, 0.0, 0.0), (200.0, 200.0, 100.0)
    watch = (23.4, 28.8)

    @classmethod
    def clock(cls, t):
        return 0.15 + (t - cls.start) * 0.62

    @classmethod
    def begin(cls):
        from solver import Balls

        storm = waves.Storm()
        size = (storm.LENGTH, storm.WIDTH, 100)
        sim = Balls(storm.x, storm.v, (0, 0, 0), size, wrap=(1, 1), gravity=waves.GRAVITY, flip=0.99)
        sim.contacts, sim.fast, sim.fade = 3, 42, 1.0
        return sim, storm.tint

    def light(self):
        self.studio.aim_sun(0.75, -0.35, 0.6)
        self.studio.set(haze_near=45, haze_far=150)

    def choose(self):
        """A ball that stays on top of the water and goes far up and down."""
        best = np.zeros(MILLION, "f")
        heights = []
        for f in np.linspace(20, len(self.data) - 1, 26).astype(int):
            x, foam = self.read(f)
            column = (x[:, 0] // 2).astype(int) * 100 + (x[:, 1] // 2).astype(int)
            top = np.zeros(100 * 100, "f")
            np.maximum.at(top, np.clip(column, 0, 9999), x[:, 2])
            best = np.maximum(best, top[np.clip(column, 0, 9999)] - x[:, 2] + foam)
            heights.append(x[:, 2])
        travel = np.ptp(heights, axis=0)
        likely = np.argpartition(best - 0.06 * travel, 240)[:240]
        # Of those, the one that the camera beside it loses least.
        paths = {one: self.follow(one) for one in likely}
        seen = np.zeros(len(likely))
        for t in np.linspace(25, self.end - 0.05, 16):
            f = round((t - self.start) * FPS)
            x, _ = self.read(f)
            for n, one in enumerate(likely):
                self.here = paths[one][f]
                near = x[:, :2] - self.here[:2]
                near -= np.round(near / 200) * 200
                close = np.flatnonzero(np.abs(near).max(1) < 14)
                around = np.column_stack([near[close], x[close, 2] - self.here[2]])
                self.camera(t, False)
                eye = np.array(self.studio.camera.location) - self.here
                seen[n] += shown(around, eye, around[close == one][0])
        return int(likely[seen.argmax()])

    def follow(self, one):
        """A ball's smoothed path, across the sides where the sea repeats."""
        from scipy.ndimage import gaussian_filter1d

        raw = np.asarray(self.data[:, one, :3]) * (np.array(self.SIZE) / 65535)
        jumps = np.diff(raw[:, :2], axis=0)
        raw[1:, :2] -= np.cumsum(np.round(jumps / 200.0) * 200.0, axis=0)
        return gaussian_filter1d(raw, 16, axis=0, mode="nearest")

    def frame(self, t):
        x, v, foam = self.state(t)
        if not hasattr(self, "course"):
            self.course = self.follow(self.one)
        here = self.course[round((t - self.start) * FPS)]
        # The sea repeats, so keep the ball in the middle of it.
        x[:, :2] = (x[:, :2] - here[:2] + 100) % 200 - 100 + here[:2]
        self.here = here
        # The camera goes along with the ball, so only blur what moves past it.
        v = v - (self.course[min(round((t - self.start) * FPS) + 1, len(self.course) - 1)] - here)
        self.show(x, v, foam, self.tint, self.one)

    def camera(self, t, tall):
        u = (t - self.start) / (self.end - self.start)
        # From high above, where the ball is hard to find, down to its side.
        dive = ease(u / 0.5)
        distance = np.exp(np.log(78 if not tall else 92) * (1 - dive) + np.log(11) * dive)
        heading = 205 + 45 * u + 25 * dive
        height = 78 * (1 - dive) + 7 * dive
        eye = orbit(self.here, distance, heading, height)
        self.studio.set(haze_near=60 + 45 * (1 - dive), haze_far=210 + 110 * (1 - dive))
        aim = self.here + np.array([14, 9, 0]) * (1 - dive) + np.array([0, 0, 1.2]) * dive
        self.studio.look(eye, aim, 24, focus=self.here if dive > 0.9 else None, fstop=4)


class Sea(Baked):
    """A wave, filmed from the frame that moves with it."""

    wave = dict()
    HEIGHT = 200.0
    LO = (-90.0, 0.0, 0.0)
    # The lip reaches out over the next stretch of sea.
    SIZE = (waves.LENGTH + 150, waves.WIDTH, HEIGHT)
    last = None

    @classmethod
    def begin(cls):
        from solver import Balls

        cls.breaker, cls.last = waves.Breaker(**cls.wave), None
        b = cls.breaker
        size = (waves.LENGTH, waves.WIDTH, 200)
        sim = Balls(b.x, b.v, (0, 0, 0), size, wrap=(1, 1), gravity=waves.GRAVITY, flip=0.99)
        sim.contacts, sim.fast, sim.fade = 3, 68, 1.2
        return sim, b.tint

    @classmethod
    def view(cls, x, now):
        long, left = waves.LENGTH, cls.LO[0]
        x = cls.breaker.ride(x, now)
        if cls.last is None:
            x[:, 0] = (x[:, 0] - left) % long + left
        else:
            # What the lip throws forward stays in front.
            x[:, 0] = cls.last + (x[:, 0] - cls.last + long / 2) % long - long / 2
            x[:, 0] += long * (x[:, 0] < left)
        cls.last = x[:, 0].copy()
        return x

    def light(self):
        self.studio.aim_sun(0.75, -0.35, 0.6)
        self.studio.set(haze_near=170, haze_far=640)
        self.studio.floor.location.z = -500


class Barrel(Sea):
    """Inside the wave."""

    start, end = 28.8, 33.0
    wave = dict(steep=0.72, second=0.6, shear=25.0, ridge=0.06, claws=1.2, seed=21)

    @classmethod
    def clock(cls, t):
        return 1.15 + (t - cls.start) * 0.21

    def light(self):
        super().light()
        self.studio.aim_sun(0.85, 0.35, 0.22)
        self.studio.set(haze_near=60, haze_far=190, dome=1.5)

    def camera(self, t, tall):
        u = (t - self.start) / (self.end - self.start)
        y = 1 + 58 * (0.55 * u + 0.45 * u * u)
        self.studio.look((76 - 4 * u, y, 37 - u), (71, y + 75, 39), 13, roll=0.14 - 0.36 * u)


FREEZE = 39.0
# Where the pier stands in the distance, in the wide film and the tall one.
PIERS = [(132.0, 330.0), (76.0, 330.0)]


class Great(Sea):
    """The great wave rises, and stops."""

    start, end = 33.0, FREEZE

    def read(self, f):
        """The sea repeats, so what the camera leaves behind on the left goes to the right."""
        x, foam = super().read(f)
        turned = ease(f / (len(self.data) - 1)) if type(self) is Great else 1
        x[:, 0] += waves.LENGTH * (x[:, 0] < -90 + 13 * turned)
        return x, foam

    @classmethod
    def clock(cls, t):
        # At speed until the very end, so that the stop is felt.
        u = min((t - cls.start) / (cls.end - cls.start), 1)
        return 0.3 + 1.0 * (u + 0.12 * u * (1 - u))

    def light(self):
        super().light()
        self.pier = self.studio.pier(0.62)

    def choose(self):
        """A ball that rides up the face and ends at the tip of the lip."""
        x, _ = self.read(len(self.data) - 1)
        self.camera(self.end, False)
        seen, near = self.visible(x, 1138, 640)
        spot = x[seen]
        lip = spot[:, 0] - 0.5 * np.abs(spot[:, 1] - 22) + 0.25 * spot[:, 2]
        best = seen[np.argsort(-lip)[:60]]
        score = np.zeros(MILLION, "f")
        for t in np.linspace(self.start, self.end - 1 / FPS, 12):
            self.camera(t, False)
            seen, _ = self.visible(self.read(round((t - self.start) * FPS))[0], 1138, 640)
            score[seen] += 1
        # Nothing beyond it, so that the camera finds it against the sky.
        beyond = [((x - x[b] - [1.2, 0, 0]) ** 2).sum(1) < 1.4**2 for b in best]
        return int(best[(score[best] - 3 * np.sum(beyond, axis=1)).argmax()])

    def pose(self, tall):
        """Where the camera ends: eye, aim and lens."""
        self.pier.location = (*PIERS[tall], 0)
        if tall:
            return np.array([104, -92, 36.0]), np.array([66, 60, 64.0]), 21
        return np.array([84, -80, 37.0]), np.array([30, 60, 60.0]), 26.5

    def camera(self, t, tall):
        u = ease((t - self.start) / (self.end - self.start))
        eye, aim, lens = self.pose(tall)
        eye = np.array([104, 6, 33]) * (1 - u) + eye * u
        aim = np.array([36, 64, 52]) * (1 - u) + aim * u
        self.studio.look(eye, aim, lens)


class Frozen(Great):
    """Nothing moves but the camera."""

    start, end = FREEZE, 46.8

    @classmethod
    def path(cls):
        return Great.path()

    @classmethod
    def bake(cls):
        """Nothing to simulate: this is where the great wave stopped, with the same orange ball."""

    def frame(self, t):
        if hasattr(self, "spot"):
            return
        x, foam = self.read(len(self.data) - 1)
        self.spot = self.show(x, np.zeros_like(x), foam, self.tint, self.one)

    def clear_way(self, way):
        """The direction closest to `way` that looks at the ball past its neighbours."""
        if not hasattr(self, "near"):
            x, _ = self.read(len(self.data) - 1)
            away = x - x[self.one]
            size = np.linalg.norm(away, axis=1)
            self.near = away[(size < 7) & (size > 0.1)]
        rng = np.random.default_rng(1)
        ways = way + rng.normal(size=(4000, 3)) * 0.35
        ways /= np.linalg.norm(ways, axis=1)[:, None]
        # How far each neighbour in front is from the line of sight.
        along = -(self.near @ ways.T)
        aside = np.sqrt(np.maximum((self.near**2).sum(1)[:, None] - along**2, 0))
        cover = np.where((along > 0) & (along < 7), np.clip(1.05 - aside, 0, 1), 0).sum(0)
        return ways[np.argmin(cover + 0.5 * (1 - ways @ way))]

    def camera(self, t, tall):
        eye, aim, lens = self.pose(tall)
        ball = getattr(self, "spot", eye)
        to_pier = np.array([*PIERS[tall], 70.0]) - ball
        to_pier /= np.linalg.norm(to_pier)
        close = ball - self.clear_way(to_pier) * (7.5 if tall else 6)
        path = keys(
            (0.0, *eye, *aim, lens),
            (2.4, *(eye * 0.97 + aim * 0.03), *aim, lens),
            (5.0, *(close * 0.75 + eye * 0.25 + [10, -6, -8]), *(ball * 0.8 + aim * 0.2), 24),
            (7.8, *close, *(ball + self.clear_way(to_pier) * 3), 30),
        )
        p = path(t - self.start)
        near = (t - self.start - 4.2) / 2.4
        focus = ball if near > 0 else None
        self.studio.look(p[:3], p[3:6], p[6], focus=focus, fstop=22 - 19 * ease(near))


class Calm(Great):
    """Time starts again, gently, and the wave lies down."""

    start, end = 46.8, 50.4
    LEAD = 1.3

    @classmethod
    def bake(cls):
        Baked.bake.__func__(cls)

    @classmethod
    def path(cls):
        return Baked.path.__func__(cls)

    @classmethod
    def clock(cls, t):
        return cls.LEAD + (t - cls.start) * 1.0

    @classmethod
    def change(cls, sim, t):
        if t > cls.start:
            import warp as wp

            sim.gravity, sim.calm, sim.flip = wp.vec3(0.0, 0.0, -75.0), 0.983, 0.85
            sim.fade = 0.9

    @classmethod
    def view(cls, x, now):
        # The wave's frame stops with it.
        return super().view(x, cls.LEAD)

    def choose(self):
        x, _ = self.read(0)
        before = np.load(Great.path(), mmap_mode="r")[-1, int(np.load(Great.path().with_suffix(".one.npy"))), :3]
        spot = before * (np.array(self.SIZE) / 65535) + self.LO
        return int(np.argmin(((x - spot) ** 2).sum(1)))

    def camera(self, t, tall):
        # In over the sea as it goes flat, until only the pier stands above it.
        u = ease((t - self.start - 1.0) / 2.6)
        eye, aim, lens = self.pose(tall)
        pier = np.array([*PIERS[tall], 0.0])
        last = np.array([pier[0] - 42 if not tall else pier[0] + 6, 5.0, 53.0])
        far = np.array([pier[0] - 60 if not tall else pier[0], 330, 74.0])
        self.studio.look(eye * (1 - u) + last * u, aim * (1 - u) + far * u, lens * (1 + 0.25 * u))


# --- the pier ---------------------------------------------------------------------------------

ICON = 160.0


class Pier(Baked):
    """The ball comes down on the pier, and the sea falls into line around it."""

    start, end = 50.4, 58.8
    DEEP = 108.0
    LO, SIZE = (-ICON / 2, 0.0, 0.0), (ICON, DEEP, 80.0)
    H = (0.0, 30.0)
    LAND = 51.3
    # Time, distance to the aim, height and heading in degrees, frame width there, and the aim.
    PATHS = [
        [
            (50.4, 13, 11, -84, 13, 0, 30, 83.6),
            (52.0, 15, 13, -87, 15, 0, 30, 83.4),
            (54.7, 175, 44, -101, 150, 0, 52, 52),
            (55.3, 200, 43, -100, 160, 0, 52, 52),
            (58.2, 1430, 0, -90, 569, 0, 30, 54),
        ],
        [
            (50.4, 13, 11, -84, 8, 0, 30, 83.6),
            (52.0, 15, 13, -87, 9, 0, 30, 83.4),
            (54.7, 230, 50, -101, 118, 0, 56, 50),
            (55.3, 250, 49, -100, 124, 0, 56, 50),
            (58.2, 1430, 0, -90, 273, 0, 30, 60),
        ],
    ]

    @classmethod
    def count(cls):
        return 1

    @classmethod
    def begin(cls):
        from solver import Balls

        x = waves.lattice(ICON, cls.DEEP, 60)
        x = x[np.argsort(x[:, 2], kind="stable")[:MILLION]] + [cls.LO[0], 0, 0]
        rng = np.random.default_rng(9)
        x += rng.uniform(-0.45, 0.45, x.shape)
        sim = Balls(x, np.zeros_like(x), cls.LO, cls.SIZE, wrap=(1, 1), gravity=40, flip=0.9)
        sim.calm = 0.97
        for _ in range(240):
            sim.step(1 / 120)
        return sim, rng.random(MILLION)

    def light(self):
        self.studio.aim_sun(-0.55, -0.65, 0.75)
        thing = self.studio.pier(1.0)
        thing.location = (*self.H, 0)
        self.studio.floor.location.z = -500
        self.rest = self.spread(self.read(0)[0])
        self.level = 47.5
        x, y, z = self.rest.T
        self.scales = seigaiha(x, y + self.level - z)
        self.reach = np.hypot(x - self.H[0], y - self.H[1]) + 0.6 * (self.level - z)

    def spread(self, block):
        """Lay the million out as a wide sea that is only deep where the icon shows its depth."""
        block[:, 2] += 47.5 - np.percentile(block[:, 2], 99)
        tiles = [block + [ICON * i, self.DEEP * j, 0] for i in (-1, 0, 1) for j in (0, 1, 2)]
        x = np.concatenate(tiles)
        deep = (np.abs(x[:, 0]) < ICON / 2 + 4) & (x[:, 1] < 14)
        x = x[deep | (x[:, 2] > 36.5)]
        deep = (np.abs(x[:, 0]) < ICON / 2 + 4) & (x[:, 1] < 14)
        far = np.where(deep, 0, np.maximum(np.abs(x[:, 0]) * 1.05, x[:, 1]))
        return x[np.argpartition(far, MILLION)[:MILLION]].astype("f")

    def choose(self):
        return 0

    def height(self, t):
        # The first shot's bounces again, for the same ball.
        return drop_height(t - self.LAND + BOUNCES[0][0])

    def swell(self, x, t):
        """The icon's waterline: two waves across, high at the edges and in the middle."""
        roll = 1.6 * (1 - ease((t - 52) / 4))
        line = 3.2 * np.cos(2 * np.pi * x[:, 0] / (ICON / 2))
        return line + roll * np.sin(2 * np.pi * (x[:, 0] / ICON * 3 + t * 0.35) + x[:, 1] * 0.09)

    def frame(self, t):
        x = self.rest.copy()
        lift = self.swell(x, t)
        v = np.zeros_like(x)
        v[:, 2] = (self.swell(x, t + 1 / FPS) - lift) * x[:, 2] / self.level
        x[:, 2] *= 1 + lift / self.level
        # Rings of order spread from where the ball landed.
        front = (t - self.LAND) * 20 + 14 * max(t - 53.2, 0) ** 2
        done = ease((front - self.reach) / 14)
        ring = np.exp(-(((front - self.reach) / 5) ** 2)) * (t > self.LAND)
        tint = (0.1 + 0.45 * self.tint) * (1 - done) + (0.12 + 0.76 * self.scales + 0.1 * self.tint) * done
        x[:, 2] += 1.3 * ring * x[:, 2] / self.level
        top = (960 - 500) / 5.6 + 0.5
        up = max(self.height(t), 0) if t > self.LAND - 0.7 else 40
        rise = self.height(t + 1 / FPS) - up
        spot = np.array([0, self.H[1], top + up])
        self.show(x, v, ring * 0.75, np.clip(tint, 0, 1), spot, [0, 0, rise if abs(rise) < 1 else 0])
        night = ease((t - 52.4) / 2.6)
        far = self.path_at(t, False)[1]
        self.studio.set(night=night, dome=0.75 + 0.45 * night, haze_near=far + 45, haze_far=far + 230)
        self.studio.sun.data.energy = 2.6 - 0.2 * night
        self.studio.sun.data.color = np.array([1, 0.95, 0.88]) * (1 - night) + np.array([0.93, 0.97, 1]) * night

    def path_at(self, t, tall):
        """Eye, distance, aim and lens."""
        rows = np.array(self.PATHS[tall], float)
        rows[:, [1, 4]] = np.log(rows[:, [1, 4]])
        far, height, heading, width, *aim = keys(*rows)(t)
        far, width = np.exp(far), np.exp(width)
        shape = 9 / 16 if tall else 16 / 9
        return orbit(aim, far, heading, height), far, np.array(aim), 24 * far * shape / width

    def camera(self, t, tall):
        eye, _, aim, lens = self.path_at(t, tall)
        self.studio.look(eye, aim, lens)

    @classmethod
    def corners(cls, t, tall, points):
        """Where points of the icon's face fall in the frame, from 0 to 1. For the compositor."""
        eye, far, aim, lens = cls.path_at(cls, t, tall)
        ahead = (aim - eye) / np.linalg.norm(aim - eye)
        right = np.cross(ahead, [0, 0, 1])
        right /= np.linalg.norm(right)
        up = np.cross(right, ahead)
        away = np.asarray(points, float) - eye
        depth = away @ ahead
        shape = 9 / 16 if tall else 16 / 9
        x = away @ right / depth * lens / 24 / shape + 0.5
        return np.stack([x, 0.5 - away @ up / depth * lens / 24], -1)


def seigaiha(x, y, width=40.0):
    """The blue sea waves pattern: rows of overlapping fans, 0 to 1."""
    row = width / 4
    out = np.zeros(len(x), "f")
    empty = np.ones(len(x), bool)
    first = np.floor(y / row)
    # Each row of fans covers the one behind it.
    for k in range(-1, 3):
        level = first - 1 + k
        cy = level * row
        shift = np.where(level % 2 == 0, 0, width / 2)
        cx = np.round((x - shift) / width) * width + shift
        r = np.hypot(x - cx, y - cy) / (width / 2)
        here = empty & (r <= 1) & (y >= cy)
        out[here] = (0.5 + 0.5 * np.cos(2 * np.pi * r * 3.5))[here]
        empty &= ~here
    return out


TAKES = dict(
    count=Count,
    lift=Lift,
    fall=Fall,
    bloom=Bloom,
    chase=Chase,
    swell=Swell,
    barrel=Barrel,
    great=Great,
    frozen=Frozen,
    calm=Calm,
    pier=Pier,
)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("takes", nargs="*", default=list(TAKES))
    parser.add_argument("--frame", nargs="+", default=["wide"], choices=SIZES)
    parser.add_argument("--scale", type=float, default=1.0)
    parser.add_argument("--samples", type=int, default=36)
    # Some rented machines have the ray tracing part of OptiX but not the weights of its denoiser.
    parser.add_argument("--denoiser", default="OPTIX", choices=["OPTIX", "OPENIMAGEDENOISE"])
    parser.add_argument("--bake", action="store_true", help="simulate again before rendering")
    parser.add_argument("--between", nargs=2, type=float, help="only this stretch of the film, in seconds")
    parser.add_argument("--stills", type=int, help="save this many evenly spaced frames as one sheet")
    args = parser.parse_args()
    from look import Studio

    OUT.mkdir(exist_ok=True)
    for name in args.takes:
        kind = TAKES[name]
        first, last = round(kind.start * FPS), round(kind.end * FPS)
        if args.between:
            first, last = (int(np.clip(round(t * FPS), first, last)) for t in args.between)
        frames = range(first, last)
        if args.stills:
            frames = np.linspace(first, last - 1, args.stills).round().astype(int)
        if issubclass(kind, Baked) and (args.bake or not kind.path().exists()):
            kind.bake()
        studio = Studio(*SIZES["wide"], args.samples, args.denoiser)
        take = kind(studio)
        sheets, pipes = {s: [] for s in args.frame}, {}
        began = time.time()
        with tempfile.TemporaryDirectory() as folder:
            shot = Path(folder) / "frame.bmp"
            for n, f in enumerate(frames):
                t = f / FPS
                take.frame(t)
                for shape in args.frame:
                    w, h = (2 * round(s * args.scale / 2) for s in SIZES[shape])
                    studio.scene.render.resolution_x, studio.scene.render.resolution_y = w, h
                    take.camera(t, shape == "tall")
                    studio.shoot(shot)
                    if args.stills:
                        sheets[shape].append(cv2.imread(str(shot)))
                        continue
                    if shape not in pipes:
                        pipes[shape] = encoder(OUT / f"{name}-{shape}.part.mkv", w, h)
                    pipes[shape].stdin.write(cv2.imread(str(shot)).tobytes())
                if n % 30 == 0:
                    print(f"{name} {n}/{len(frames)} {time.time() - began:.0f}s", flush=True)
        for shape, pipe in pipes.items():
            pipe.stdin.close()
            if pipe.wait():
                sys.exit("ffmpeg failed")
            (OUT / f"{name}-{shape}.part.mkv").replace(OUT / f"{name}-{shape}.mkv")
        for shape, sheet in sheets.items():
            if sheet:
                across = {"wide": 3, "tall": 6}[shape]
                blank = np.zeros_like(sheet[0])
                sheet += [blank] * (-len(sheet) % across)
                rows = [np.hstack(sheet[i : i + across]) for i in range(0, len(sheet), across)]
                cv2.imwrite(str(OUT / f"{name}-{shape}.png"), np.vstack(rows))


def encoder(path, w, h):
    """Near-lossless, so that the final encode starts from clean frames."""
    command = ["ffmpeg", "-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "bgr24", "-s", f"{w}x{h}"]
    command += ["-r", str(FPS), "-i", "-", "-c:v", "libx264", "-preset", "superfast", "-crf", "8"]
    command += ["-pix_fmt", "yuv444p", str(path)]
    return subprocess.Popen(command, stdin=subprocess.PIPE)


if __name__ == "__main__":
    main()
