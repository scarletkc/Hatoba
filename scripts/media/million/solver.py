"""A liquid made of balls: FLIP for the flow, plus contacts so that no two balls overlap.

One unit is one ball's diameter, and z is up.
"""

import numpy as np
import warp as wp

wp.config.quiet = True
wp.init()

RADIUS = 0.5
# Balls poured at random fill about 0.6 of the space.
PACKING = 0.6
AIR, FLUID, SOLID = 0, 1, 2


@wp.struct
class Box:
    lo: wp.vec3
    n: wp.vec3i
    h: wp.float32
    wrap: wp.vec3i


@wp.func
def wrapped(i: int, n: int, wrap: int):
    if wrap == 1:
        return (i + n) % n
    return wp.clamp(i, 0, n)


@wp.func
def node(box: Box, i: int, j: int, k: int):
    return wp.vec3i(
        wrapped(i, box.n[0], box.wrap[0]),
        wrapped(j, box.n[1], box.wrap[1]),
        wrapped(k, box.n[2], box.wrap[2]),
    )


@wp.func
def solid(box: Box, i: int, j: int, k: int):
    if box.wrap[0] == 0 and (i < 0 or i >= box.n[0]):
        return True
    if box.wrap[1] == 0 and (j < 0 or j >= box.n[1]):
        return True
    return k < 0


@wp.func
def local(box: Box, x: wp.vec3, shift: wp.vec3):
    return (x - box.lo) / box.h - shift


@wp.kernel
def deposit(
    box: Box,
    shift: wp.vec3,
    axis: int,
    x: wp.array(dtype=wp.vec3),
    v: wp.array(dtype=wp.vec3),
    value: wp.array3d(dtype=wp.float32),
    weight: wp.array3d(dtype=wp.float32),
):
    p = wp.tid()
    g = local(box, x[p], shift)
    b = wp.vec3(wp.floor(g[0]), wp.floor(g[1]), wp.floor(g[2]))
    f = g - b
    q = 1.0
    if axis >= 0:
        q = v[p][axis]
    for a in range(8):
        i, j, k = a & 1, (a >> 1) & 1, (a >> 2) & 1
        w = (
            wp.where(i == 1, f[0], 1.0 - f[0])
            * wp.where(j == 1, f[1], 1.0 - f[1])
            * wp.where(k == 1, f[2], 1.0 - f[2])
        )
        c = node(box, int(b[0]) + i, int(b[1]) + j, int(b[2]) + k)
        wp.atomic_add(value, c[0], c[1], c[2], q * w)
        if axis >= 0:
            wp.atomic_add(weight, c[0], c[1], c[2], w)


@wp.kernel
def normalize(
    box: Box,
    axis: int,
    push: float,
    value: wp.array3d(dtype=wp.float32),
    weight: wp.array3d(dtype=wp.float32),
    before: wp.array3d(dtype=wp.float32),
):
    i, j, k = wp.tid()
    w = weight[i, j, k]
    u = 0.0
    if w > 1e-6:
        u = value[i, j, k] / w
    before[i, j, k] = u
    u += push
    lo = wp.vec3i(i, j, k)
    lo[axis] = lo[axis] - 1
    if solid(box, i, j, k) or solid(box, lo[0], lo[1], lo[2]):
        u = 0.0
    value[i, j, k] = u


@wp.kernel
def mark(
    x: wp.array(dtype=wp.vec3),
    box: Box,
    kind: wp.array3d(dtype=wp.int32),
):
    g = local(box, x[wp.tid()], wp.vec3(0.0, 0.0, 0.0))
    c = node(box, int(wp.floor(g[0])), int(wp.floor(g[1])), int(wp.floor(g[2])))
    kind[c[0], c[1], c[2]] = FLUID


@wp.kernel
def divergence(
    box: Box,
    rest: float,
    stiff: float,
    kind: wp.array3d(dtype=wp.int32),
    u: wp.array3d(dtype=wp.float32),
    v: wp.array3d(dtype=wp.float32),
    w: wp.array3d(dtype=wp.float32),
    rho: wp.array3d(dtype=wp.float32),
    rhs: wp.array3d(dtype=wp.float32),
):
    i, j, k = wp.tid()
    if kind[i, j, k] != FLUID:
        rhs[i, j, k] = 0.0
        return
    e = node(box, i + 1, j + 1, k + 1)
    d = u[e[0], j, k] - u[i, j, k] + v[i, e[1], k] - v[i, j, k] + w[i, j, e[2]] - w[i, j, k]
    rhs[i, j, k] = d - stiff * wp.max(0.0, rho[i, j, k] / rest - 1.0)


@wp.kernel
def relax(
    box: Box,
    color: int,
    omega: float,
    kind: wp.array3d(dtype=wp.int32),
    rhs: wp.array3d(dtype=wp.float32),
    p: wp.array3d(dtype=wp.float32),
):
    i, j, half = wp.tid()
    k = half * 2 + ((i + j + color) & 1)
    if k >= box.n[2] or kind[i, j, k] != FLUID:
        return
    total = 0.0
    count = 0.0
    for a in range(6):
        s = 1 - 2 * (a & 1)
        axis = a >> 1
        ii = i + wp.where(axis == 0, s, 0)
        jj = j + wp.where(axis == 1, s, 0)
        kk = k + wp.where(axis == 2, s, 0)
        if solid(box, ii, jj, kk):
            continue
        count += 1.0
        c = node(box, ii, jj, kk)
        if c[2] < box.n[2] and kind[c[0], c[1], c[2]] == FLUID:
            total += p[c[0], c[1], c[2]]
    if count > 0.0:
        p[i, j, k] = p[i, j, k] + omega * ((total - rhs[i, j, k]) / count - p[i, j, k])


@wp.kernel
def project(
    box: Box,
    axis: int,
    kind: wp.array3d(dtype=wp.int32),
    p: wp.array3d(dtype=wp.float32),
    value: wp.array3d(dtype=wp.float32),
):
    i, j, k = wp.tid()
    lo = wp.vec3i(i, j, k)
    lo[axis] = lo[axis] - 1
    if solid(box, i, j, k) or solid(box, lo[0], lo[1], lo[2]):
        return
    lo = node(box, lo[0], lo[1], lo[2])
    here = kind[i, j, k] == FLUID
    there = kind[lo[0], lo[1], lo[2]] == FLUID
    if not (here or there):
        return
    a = 0.0
    b = 0.0
    if here:
        a = p[i, j, k]
    if there:
        b = p[lo[0], lo[1], lo[2]]
    value[i, j, k] = value[i, j, k] - (a - b)


@wp.func
def gather(
    box: Box,
    shift: wp.vec3,
    x: wp.vec3,
    after: wp.array3d(dtype=wp.float32),
    before: wp.array3d(dtype=wp.float32),
    weight: wp.array3d(dtype=wp.float32),
):
    g = local(box, x, shift)
    b = wp.vec3(wp.floor(g[0]), wp.floor(g[1]), wp.floor(g[2]))
    f = g - b
    pic = 0.0
    change = 0.0
    total = 0.0
    for a in range(8):
        i, j, k = a & 1, (a >> 1) & 1, (a >> 2) & 1
        w = (
            wp.where(i == 1, f[0], 1.0 - f[0])
            * wp.where(j == 1, f[1], 1.0 - f[1])
            * wp.where(k == 1, f[2], 1.0 - f[2])
        )
        c = node(box, int(b[0]) + i, int(b[1]) + j, int(b[2]) + k)
        if weight[c[0], c[1], c[2]] > 1e-6:
            pic += w * after[c[0], c[1], c[2]]
            change += w * (after[c[0], c[1], c[2]] - before[c[0], c[1], c[2]])
            total += w
    if total > 0.0:
        return wp.vec2(pic / total, change / total)
    return wp.vec2(0.0, 0.0)


@wp.kernel
def pick_up(
    box: Box,
    flip: float,
    calm: float,
    x: wp.array(dtype=wp.vec3),
    v: wp.array(dtype=wp.vec3),
    u1: wp.array3d(dtype=wp.float32),
    u0: wp.array3d(dtype=wp.float32),
    uw: wp.array3d(dtype=wp.float32),
    v1: wp.array3d(dtype=wp.float32),
    v0: wp.array3d(dtype=wp.float32),
    vw: wp.array3d(dtype=wp.float32),
    w1: wp.array3d(dtype=wp.float32),
    w0: wp.array3d(dtype=wp.float32),
    ww: wp.array3d(dtype=wp.float32),
):
    p = wp.tid()
    a = gather(box, wp.vec3(0.0, 0.5, 0.5), x[p], u1, u0, uw)
    b = gather(box, wp.vec3(0.5, 0.0, 0.5), x[p], v1, v0, vw)
    c = gather(box, wp.vec3(0.5, 0.5, 0.0), x[p], w1, w0, ww)
    pic = wp.vec3(a[0], b[0], c[0])
    change = wp.vec3(a[1], b[1], c[1])
    v[p] = ((v[p] + change) * flip + pic * (1.0 - flip)) * calm


@wp.func
def fold(box: Box, x: wp.vec3):
    for a in range(2):
        if box.wrap[a] == 1:
            size = float(box.n[a]) * box.h
            x[a] = x[a] - wp.floor((x[a] - box.lo[a]) / size) * size
    return x


@wp.func
def blocked(box: Box, x: wp.vec3):
    for a in range(2):
        if box.wrap[a] == 0:
            x[a] = wp.clamp(
                x[a], box.lo[a] + RADIUS, box.lo[a] + float(box.n[a]) * box.h - RADIUS
            )
    x[2] = wp.max(x[2], box.lo[2] + RADIUS)
    return x


@wp.kernel
def advance(
    box: Box,
    dt: float,
    bounce: float,
    x: wp.array(dtype=wp.vec3),
    v: wp.array(dtype=wp.vec3),
):
    p = wp.tid()
    y = x[p] + v[p] * dt
    u = v[p]
    kept = blocked(box, y)
    for a in range(3):
        if kept[a] != y[a]:
            u[a] = -bounce * u[a]
            if wp.abs(u[a]) < 2.0:
                u[a] = 0.0
    v[p] = u
    x[p] = fold(box, kept)


@wp.kernel
def reorder(
    grid: wp.uint64,
    x: wp.array(dtype=wp.vec3),
    v: wp.array(dtype=wp.vec3),
    name: wp.array(dtype=wp.int32),
    foam: wp.array(dtype=wp.float32),
    x1: wp.array(dtype=wp.vec3),
    v1: wp.array(dtype=wp.vec3),
    name1: wp.array(dtype=wp.int32),
    foam1: wp.array(dtype=wp.float32),
):
    i = wp.tid()
    j = wp.hash_grid_point_id(grid, i)
    x1[i] = x[j]
    v1[i] = v[j]
    name1[i] = name[j]
    foam1[i] = foam[j]


@wp.kernel
def separate(
    grid: wp.uint64,
    box: Box,
    x: wp.array(dtype=wp.vec3),
    foam: wp.array(dtype=wp.float32),
    out: wp.array(dtype=wp.vec3),
    near: wp.array(dtype=wp.float32),
    spread: wp.array(dtype=wp.float32),
):
    i = wp.tid()
    xi = x[i]
    push = wp.vec3()
    hits = float(0.0)
    crowd = float(0.0)
    shared = float(0.0)
    size = wp.vec3(float(box.n[0]) * box.h, float(box.n[1]) * box.h, 0.0)
    for j in wp.hash_grid_query(grid, xi, 1.3):
        if i == j:
            continue
        d = xi - x[j]
        for a in range(2):
            if box.wrap[a] == 1:
                d[a] = d[a] - wp.round(d[a] / size[a]) * size[a]
        r = wp.length(d)
        if r < 1.3:
            crowd += 1.0
            shared += foam[j]
        if r < 1.0 and r > 1e-5:
            push += d * (0.5 * (1.0 - r) / r)
            hits += 1.0
    if hits > 0.0:
        xi += push * wp.min(1.0, 2.2 / hits)
    out[i] = fold(box, blocked(box, xi))
    near[i] = crowd
    spread[i] = foam[i]
    if crowd > 0.0:
        spread[i] = wp.lerp(foam[i], shared / crowd, 0.12)


@wp.kernel
def froth(
    dt: float,
    fast: float,
    fade: float,
    v: wp.array(dtype=wp.vec3),
    near: wp.array(dtype=wp.float32),
    foam: wp.array(dtype=wp.float32),
):
    i = wp.tid()
    loose = wp.clamp((4.5 - near[i]) / 3.0, 0.0, 1.0)
    quick = wp.clamp(wp.length(v[i]) / fast - 0.5, 0.0, 1.0)
    foam[i] = wp.clamp(foam[i] + dt * (14.0 * loose * quick - foam[i] / fade), 0.0, 1.0)


@wp.kernel
def scatter(
    name: wp.array(dtype=wp.int32),
    x: wp.array(dtype=wp.vec3),
    v: wp.array(dtype=wp.vec3),
    foam: wp.array(dtype=wp.float32),
    x1: wp.array(dtype=wp.vec3),
    v1: wp.array(dtype=wp.vec3),
    foam1: wp.array(dtype=wp.float32),
):
    i = wp.tid()
    x1[name[i]] = x[i]
    v1[name[i]] = v[i]
    foam1[name[i]] = foam[i]


FACES = [(0.0, 0.5, 0.5), (0.5, 0.0, 0.5), (0.5, 0.5, 0.0)]


class Balls:
    def __init__(self, x, v, lo, size, wrap=(0, 0), h=2.0, gravity=60.0, flip=0.98):
        """The balls at `x` moving at `v`, in a box from `lo` that is `size` big."""
        self.n = len(x)
        self.h = h
        cells = [round(s / h) for s in size]
        self.box = Box()
        self.box.lo = wp.vec3(*lo)
        self.box.n = wp.vec3i(*cells)
        self.box.h = h
        self.box.wrap = wp.vec3i(wrap[0], wrap[1], 0)
        self.cells = cells
        shape = tuple(c + 1 for c in cells)
        self.x = wp.array(np.asarray(x, "f"), dtype=wp.vec3)
        self.v = wp.array(np.asarray(v, "f"), dtype=wp.vec3)
        self.name = wp.array(np.arange(self.n), dtype=wp.int32)
        self.foam = wp.zeros(self.n, dtype=float)
        self.near = wp.zeros(self.n, dtype=float)
        self.spare = [wp.empty_like(a) for a in (self.x, self.v, self.name, self.foam)]
        self.value = [wp.zeros(shape, dtype=float) for _ in range(3)]
        self.before = [wp.zeros(shape, dtype=float) for _ in range(3)]
        self.weight = [wp.zeros(shape, dtype=float) for _ in range(3)]
        self.rho = wp.zeros(shape, dtype=float)
        self.rhs = wp.zeros(shape, dtype=float)
        self.p = wp.zeros(shape, dtype=float)
        self.kind = wp.zeros(shape, dtype=int)
        # Buckets wrap around, so a wrapped axis has to hold a whole number of them.
        wide = [round(s / 1.3) for s in size]
        wide = [min(c, 256) if not (a < 2 and wrap[a]) else c for a, c in enumerate(wide)]
        self.bucket = 1.3
        if any(wrap):
            axis = 0 if wrap[0] else 1
            self.bucket = size[axis] / int(size[axis] / 1.3)
            wide = [round(s / self.bucket) for s in size]
        self.grid = wp.HashGrid(*wide)
        self.grid.reserve(self.n)
        self.gravity = wp.vec3(0.0, 0.0, -gravity)
        self.flip = flip
        self.calm = 1.0
        self.bounce = 0.3
        self.sweeps = 60
        self.contacts = 4
        self.stiff = 1.0
        self.fast = 60.0
        self.fade = 1.5
        self.rest = h**3 * PACKING / (np.pi / 6)

    def flow(self, dt):
        box, dims = self.box, self.value[0].shape
        for axis in range(3):
            self.value[axis].zero_()
            self.weight[axis].zero_()
            shift = wp.vec3(*FACES[axis])
            wp.launch(
                deposit,
                self.n,
                [box, shift, axis, self.x, self.v, self.value[axis], self.weight[axis]],
            )
            wp.launch(
                normalize,
                dims,
                [box, axis, self.gravity[axis] * dt]
                + [a[axis] for a in (self.value, self.weight, self.before)],
            )
        self.kind.zero_()
        self.rho.zero_()
        wp.launch(mark, self.n, [self.x, box, self.kind])
        middle = wp.vec3(0.5, 0.5, 0.5)
        wp.launch(deposit, self.n, [box, middle, -1, self.x, self.v, self.rho, self.rho])
        # The pressure is in velocity units, so the last step's is a close first guess.
        stiff = self.stiff * self.h * 0.1 / dt * 0.1
        wp.launch(
            divergence, self.cells, [box, self.rest, stiff, self.kind, *self.value, self.rho, self.rhs]
        )
        half = (self.cells[0], self.cells[1], self.cells[2] // 2 + 1)
        for _ in range(self.sweeps):
            for color in range(2):
                wp.launch(relax, half, [box, color, 1.88, self.kind, self.rhs, self.p])
        for axis in range(3):
            wp.launch(project, dims, [box, axis, self.kind, self.p, self.value[axis]])
        grids = [a[axis] for axis in range(3) for a in (self.value, self.before, self.weight)]
        wp.launch(pick_up, self.n, [box, self.flip, self.calm, self.x, self.v, *grids])

    def step(self, dt):
        self.flow(dt)
        wp.launch(advance, self.n, [self.box, dt, self.bounce, self.x, self.v])
        for _ in range(self.contacts):
            self.grid.build(self.x, self.bucket)
            state = [self.x, self.v, self.name, self.foam]
            wp.launch(reorder, self.n, [self.grid.id, *state, *self.spare])
            (self.x, self.v, self.name, self.foam), self.spare = self.spare, state
            self.grid.build(self.x, self.bucket)
            wp.launch(
                separate,
                self.n,
                [self.grid.id, self.box, self.x, self.foam, self.spare[0], self.near, self.spare[3]],
            )
            self.x, self.spare[0] = self.spare[0], self.x
            self.foam, self.spare[3] = self.spare[3], self.foam
        wp.launch(froth, self.n, [dt, self.fast, self.fade, self.v, self.near, self.foam])

    def state(self):
        """Positions, velocities and foam, in the order the balls came in."""
        out = [wp.empty_like(a) for a in (self.x, self.v, self.foam)]
        wp.launch(scatter, self.n, [self.name, self.x, self.v, self.foam, *out])
        return [a.numpy() for a in out]
