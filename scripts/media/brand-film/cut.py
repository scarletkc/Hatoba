"""Edit points in seconds, coordinated with the score at 120 BPM."""

from math import cos, exp, pi

from solid import plate
from solid import transform as M
from studio import PAPER, WHITE

INK = (0.023, 0.031, 0.055)
DARK = (0.009, 0.012, 0.018)


def progress(t, a, b):
    return min(1, max(0, (t - a) / (b - a)))


def ease(t, a, b):
    return 0.5 - 0.5 * cos(pi * progress(t, a, b))


def arrive(t, a, b):
    return 1 - (1 - progress(t, a, b)) ** 4


def accelerate(t, a, b):
    return progress(t, a, b) ** 3


def lerp(a, b, u):
    return a + (b - a) * u


def debut(s, t):
    if t < 1.5:
        p = progress(t, 0, 1.5)
        s.begin(t, DARK, -1.1 + 1.68 * p, focus=24.6 - 2 * p, aperture=1.13, bloom=0.14)
        m = M(2.6 - 2.8 * p, -6.7 + 3.54 * p, 0, -26 + 5 * p, 34 - 29 * p, -36 + 8 * p, 5.6 - 0.95 * p)
        s.icon(m)
    elif t < 2.5:
        p = t - 1.5
        s.begin(t, DARK, light=1.9 - 0.68 * p, focus=23.4, aperture=1.64)
        m = M(0.85 - 0.66 * p, -0.11, 0, 17 + 5 * p, -72 + 11 * p, 23 - p * 4, 2.69 - 0.46 * p)
        s.icon(m, 0.98 - 0.28 * p)
    else:
        p = arrive(t, 2.5, 4.27)
        q = ease(t, 2.94, 3.83)
        end = accelerate(t, 4.96, 5.25)
        s.begin(t, DARK, light=2.43 - 0.8 * p + 0.58 * q, focus=24, bloom=0.085)
        m = M(
            0.19 * (1 - p),
            1.31 * p - 0.11 * (1 - p) + end * 8,
            0,
            22 * (1 - p),
            -58 * (1 - p) - 3 * (1 - q),
            19 * (1 - p),
            0.935 + 1.295 * (1 - p) - end * 0.32,
        )
        flat = ease(t, 3.32, 3.97)
        if flat < 1:
            s.icon(m, 0.7 * (1 - p))
        if flat:
            s.mark(0, 1.31 + end * 8, 3.85 + 5 * (1 - p) - end * 1.28, flat)
        for i, (word, w, y, weight, width, col) in enumerate(
            [
                ("Hatoba", 5.77, -1.64, 800, 125, WHITE),
                ("开源 SSH 客户端", 3.62, -2.94, 560, 100, (0.78, 0.81, 0.87)),
            ]
        ):
            alpha = arrive(t, 2.83 + i * 0.23, 3.77 + i * 0.28)
            s.title(
                word,
                0,
                y - 0.86 * (1 - alpha) + end * 8,
                w,
                col,
                alpha,
                weight,
                width,
                -0.046 if not i else 0.045,
                blur=4 * (1 - alpha),
            )


def prompt(s, t):
    p = arrive(t, 5.25, 5.67)
    q = ease(t, 5.55, 5.98)
    typed = progress(t, 5.94, 6.37)
    exit = accelerate(t, 6.65, 7)
    s.begin(t, PAPER, light=0, bloom=0)
    w = 9.2 - 7.1 * q
    x = -4.43 * q
    s.title("ssh", x, 0.64 * (1 - p), w, INK, p * (1 - exit), 670, blur=2 * (1 - p), tracking=-0.035)
    s.title("prod-api-tokyo", 1.44, -0.06, 8.61, INK, opacity=1 - exit, reveal=typed, tracking=-0.036)
    caret = lerp(5.19, -2.93, q) + 8.91 * typed
    s.draw(
        plate(0.109, 1.54, 0.029, 0.06, 0.01),
        M(caret * (1 - exit**2), 0, 0, rz=-13 * exit, size=1 + 2.3 * (1 - q) + 185 * exit**4),
        4,
        (0.064, 0.37, 0.993),
    )


def window(s, transform, image, w, region, rad=0.18, depth=0.16):
    x, y, width, height = region
    h = w * height / width
    s.draw(
        plate(w + 0.06, h + 0.06, rad + 0.025, depth, 0.045), transform @ M(z=-depth * 0.5), 1, (0.59, 0.67, 0.77)
    )
    s.draw(
        plate(w, h, rad, 0.034, 0.014), transform, 3, WHITE, image, (x / 1440, y / 900, width / 1440, height / 900)
    )


def hosts(s, t):
    a = arrive(t, 7, 8.22)
    p = ease(t, 7.98, 9.1)
    dive = accelerate(t, 10.01, 10.5)
    sweep = ease(t, 8.91, 9.85)
    stage = M(
        1.86 * (1 - a) - 0.24 * p,
        -0.8 + 1.86 * (1 - a) + 0.8 * p,
        -1 + p,
        -46 * (1 - p) - 7,
        23 * (1 - p),
        19 * (1 - p) - 4 * p + 4 * sweep,
        1.96 + 0.38 * (1 - a) - 1.06 * p,
    )
    s.begin(t, PAPER, light=t - 7, focus=24 - 3.27 * sweep - 18 * dive, aperture=2.1 * (1 - p) + 1.12 * sweep)
    for row in range(2):
        for col in range(5):
            delay = (4 - col) * 0.065 + row * 0.09
            jump = arrive(t, 6.76 + delay, 7.92 + delay)
            hero = row == 0 and col == 1
            x = (col - 1 - p + sweep) * 5.27
            y = (1.86 * p - 4.45 * row) - 9 * (1 - jump)
            centre = 3.6 * ease(t, 9.05, 9.84) if hero else 0
            matrix = stage @ M(x, y, centre - 6 * (1 - jump), rx=41 * (1 - jump) + centre * 2, ry=centre * 1.7)
            if hero:
                matrix = M(0.24 * sweep, -1.67 * sweep, dive * 18) @ matrix @ M(size=1 + 0.36 * sweep)
            else:
                matrix = M(z=-dive * 12 - 4 * sweep) @ matrix
            window(s, matrix, "dashboard", 5, (102 + 265.6 * col, 198 + 225.6 * row, 250, 211), 0.185, 0.26)
    if t < 7.4:
        slide = ease(t, 7, 7.4)
        s.draw(plate(24, 22, 0.2, 0.04, 0.012), M(-15 * slide, 0, 16, rz=-13), 4, (0.064, 0.37, 0.993))


def enter(s, t):
    dt = t - 10.5
    p = arrive(dt, 0, 1.74)
    hit = ease(dt, 1.10, 1.18) * (1 - ease(dt, 1.24, 1.38))
    launch = accelerate(dt, 1.24, 1.5)
    s.begin(t, DARK, light=-1.3 + dt * 1.37, focus=22, aperture=2.22 * (1 - launch), bloom=0.14 + hit * 0.4)
    board = M(
        -4.8 * (1 - p),
        0.57 * (1 - p) - 0.26,
        18 * launch,
        -56 + 31 * p,
        -22 + 14 * p,
        27 - 14 * p,
        2.07 - 0.33 * p,
    )
    s.draw(plate(22, 19, 0.4, 0.22, 0.1), board @ M(z=-0.7), 1, (0.056, 0.068, 0.105))
    for row in range(-2, 3):
        for i in range(-3, 4):
            hero = row == 0 and i == 0
            x = i * 3.05 + (0.93 if i > 0 else -0.93 if i < 0 else 0) if row == 0 else (i + 0.13 * row) * 3.05
            m = board @ M(x, row * 2.97, -0.48 * hit if hero else -0.1)
            w = 4.77 if hero else 2.69
            s.draw(
                plate(w + 0.085, 2.77, 0.38, 1.04, 0.15),
                m @ M(z=-0.11),
                1,
                (0.16, 0.23, 0.42) if hero else (0.052, 0.06, 0.08),
            )
            if hero:
                s.draw(plate(w, 2.69, 0.34, 0.36, 0.146), m @ M(z=0.51), 7, (1.0 + hit, 1.0, 1.0))
            else:
                s.draw(plate(w, 2.69, 0.34, 0.36, 0.146), m @ M(z=0.51), 8, (0.16, 0.17, 0.2))


def pulse(s, t):
    dt = t - 12
    p = arrive(dt, 0, 1.25)
    s.begin(t, DARK, light=t, bloom=0.4)
    if dt < 1.5:
        s.threads(
            1.28 * dt,
            M(0, -2.2 + 2 * p, 4.0 - 5 * p, 21 * (1 - p), -26 + 18 * p, 26 - 18 * p, 1.85 - 0.69 * p),
            1.3,
            True,
        )
        s.threads(0.28 + 1.28 * dt, M(0, 0, -1, 21, -3, 7, 1.1), 0.4, True)
    else:
        d = dt - 1.5
        dive = accelerate(d, 0.84, 2.0)
        s.threads(
            d,
            M(
                4 * (1 - arrive(d, 0, 0.91)),
                0,
                -3 + 23 * dive,
                36 - 18 * d,
                27 - 14 * d,
                32 * d,
                1.04 + 0.75 * exp(-3 * d),
            ),
            1.13,
        )
        s.threads(d + 0.48, M(0, 0, -4 + 23 * dive, -22, 25, -15 * d + 19, 0.71 + 1.3 * exp(-2 * d)), 0.74)


def shell(s, t):
    if t < 17:
        p = progress(t, 15.5, 17)
        v = arrive(t, 15.5, 16.79)
        s.begin(t, DARK, light=-1 + p, focus=23.6, aperture=1.58 - p, bloom=0.18)
        window(
            s,
            M(
                5.65 - 4.3 * v,
                -3.08 + 2.2 * v + 2.82 * p,
                0,
                -29 + 23 * p,
                -17 + 13 * v,
                13 - 12 * v,
                1.58 - 0.57 * v,
            ),
            "ai-approval",
            19,
            (2, 45, 650, 432),
        )
    else:
        p = arrive(t, 17, 17.52)
        zoom = accelerate(t, 18.08, 18.5)
        s.begin(t, DARK, bloom=0.5)
        z = 1 + 0.14 * (1 - p) + zoom * 3.0
        x = -2.74 * (1 - zoom)
        # Enlarge the connection indicator until it fills the lens.
        s.draw(
            plate(0.66, 0.66, 0.329, 0.095, 0.037),
            M(x, 0, 0, size=0.7 + 0.3 * p + 47 * zoom**3),
            4,
            (0.13, 0.97, 0.52),
        )
        s.title(
            "已连接",
            x + 3.44 * z,
            0,
            4.99 * z,
            WHITE,
            p * (1 - ease(t, 18.12, 18.39)),
            690,
            tracking=-0.04,
            blur=3 * (1 - p) + 3 * zoom,
        )


def tide(s, t):
    dt = t - 18.5
    p = arrive(dt, 0, 1.35)
    orbit = ease(dt, 0.93, 3.46)
    front = arrive(dt, 1.18, 3.76)
    zoom = 1 + 2.5 * (1 - front) + 2.81 * (1 - p)
    light = ease(dt, 3.45, 4.0)
    bg = tuple(lerp(a, b, light) for a, b in zip(DARK, PAPER))
    s.begin(t, bg, light=22.5, focus=24, aperture=1.33 * (1 - orbit), bloom=0.27 * (1 - orbit) + 0.14)
    field = M(
        0.8 * (1 - front),
        -0.9 * (1 - p),
        0,
        -73 + 14 * p + 59 * orbit,
        16 * (1 - front),
        -18 + 34 * p - 16 * orbit,
        zoom,
    ) @ M(x=-2.1 * (1 - front))
    if dt < 3.45:
        s.particles(dt, field)
    s.mark(0, 0, 5.18, ease(dt, 2.98, 3.45))


def signature(s, t):
    p = arrive(t, 22.5, 23.45)
    q = arrive(t, 22.72, 23.6)
    s.begin(t, PAPER, bloom=0)
    s.title("Hatoba", 1.25 + 2.4 * (1 - q), 0.62, 6.58, INK, q, 800, 125, -0.046, blur=3 * (1 - q))
    s.mark(-3.46 * p, 0.62 * p, 2.09 + 3.09 * (1 - p))
    s.title("开源 SSH 客户端", 0, -1.26 - 0.5 * (1 - q), 3.75, INK, q, 640, tracking=0.026)
    s.title("hatoba.fog.moe", 0, -3.32, 3.12, (0.16, 0.29, 0.62), arrive(t, 23, 23.78), 560, tracking=-0.015)


def draw(s, t):
    if t < 5.25:
        debut(s, t)
    elif t < 7:
        prompt(s, t)
    elif t < 10.5:
        hosts(s, t)
    elif t < 12:
        enter(s, t)
    elif t < 15.5:
        pulse(s, t)
    elif t < 18.5:
        shell(s, t)
    elif t < 22.5:
        tide(s, t)
    else:
        signature(s, t)
