"""Score and foley for the social film: reads the picture's cue events, writes the mix.

Run from a Lemo-Opuscar checkout with its Python:
    .venv/bin/python <this file> <events.json> <mix.wav>

The score sits on the film's 120 BPM grid, so a cut that moves in film.js moves its bar here too.
The foley and both silences follow the events and need no edit.
"""
import json
import os
import sys

import numpy as np
import soundfile as sf

sys.path.insert(0, os.getcwd())
from core.audio import sampler as S
from core.audio.sfx import SR, add, bp, brown, env_exp, limit, lp, noise, norm, t_

EVENTS, OUT = sys.argv[1], sys.argv[2]
FILM = json.load(open(EVENTS))
DUR, EV = FILM["dur"], FILM["ev"]
N = int(DUR * SR)
rng = np.random.default_rng(502)
S.seed(502)

BEAT = 0.5
EIGHTH = BEAT / 2
BAR = 4 * BEAT


def hz(m):
    return 440 * 2 ** ((m - 69) / 12)


def first(kind, **match):
    return next(e["t"] for e in EV if e["type"] == kind and all(e.get(k) == v for k, v in match.items()))


# ─────────── Timbres ───────────


def tone(f, d, tau):
    return np.sin(2 * np.pi * f * t_(d)) * env_exp(d, tau)


def glide(f, d):
    """A sine whose frequency follows the array f."""
    return np.sin(2 * np.pi * np.cumsum(f) / SR)


def sweep(d, f0, f1, width=0.55, shape=1.5):
    """Noise whose band moves from f0 to f1: camera moves and panels."""
    n = int(d * SR)
    win, hop = 1024, 256
    x = np.concatenate([noise(d), np.zeros(win)])
    out = np.zeros(n + win)
    window = np.hanning(win)
    freqs = np.fft.rfftfreq(win, 1 / SR) + 1
    for s in range(0, n, hop):
        centre = f0 * (f1 / f0) ** (s / n)
        mask = np.exp(-0.5 * (np.log2(freqs / centre) / width) ** 2)
        out[s : s + win] += np.fft.irfft(np.fft.rfft(x[s : s + win] * window) * mask) * window
    return norm(out[:n] * np.sin(np.pi * np.arange(n) / n) ** shape)


def key(soft=False):
    d = 0.06
    p = 1 + rng.uniform(-0.08, 0.08)
    body = tone(170 * p, d, 0.011) * (0.3 if soft else 0.5)
    return norm(bp(noise(d), 1300 * p, 5000 * p) * env_exp(d, 0.0035) + body)


def tick(f=2100):
    d = 0.03
    return norm(bp(noise(d), f * 0.7, f * 1.5) * env_exp(d, 0.0025) + tone(f, d, 0.004) * 0.6)


def felt(f=330):
    d = 0.1
    return norm(tone(f, d, 0.02) + tone(f * 2.01, d, 0.01) * 0.3 + lp(noise(d), 1400) * env_exp(d, 0.006) * 0.7)


def grains(d, rate, notes=None):
    """Glyph noise. Unpitched for a number nobody can read yet, in key once the digits are the right ones."""
    out = np.zeros(int(d * SR) + 2400)
    t = 0.0
    while t < d:
        if notes:
            g = tone(hz(rng.choice(notes)), 0.04, 0.008) * rng.uniform(0.5, 1)
        else:
            g = bp(noise(0.008), 2400, 9000) * env_exp(0.008, 0.0015) * rng.uniform(0.4, 1)
        s = int(t * SR)
        out[s : s + len(g)] += g
        t += rng.uniform(0.6, 1.4) / rate
    return norm(out)


def wrong(i):
    """A digit of the 502 locking: two tones a little under a semitone apart, lower each time."""
    d = 0.55
    f = (233.1, 220.0, 207.7)[i] * 2 ** (rng.uniform(-0.3, 0.3) / 12)
    pair = np.tanh(3 * np.sin(2 * np.pi * f * t_(d))) + np.tanh(3 * np.sin(2 * np.pi * f * 1.055 * t_(d)))
    thud = glide(52 + 30 * np.exp(-t_(d) / 0.03), d) * env_exp(d, 0.11)
    snap = bp(noise(d), 1800, 6000) * env_exp(d, 0.004)
    return norm(lp(pair, 1800) * env_exp(d, 0.1) * 0.5 + thud + snap * 0.5)


def press():
    """The click on Run, the heaviest hit in the film: a felt mallet over a sine that falls an octave to D1."""
    d = 2.4
    f = hz(26) * (1 + np.exp(-t_(d) / 0.25))
    # The octaves above the sub are what a phone speaker plays of it.
    sub = glide(f, d) * env_exp(d, 0.5) + glide(2 * f, d) * env_exp(d, 0.3) * 0.3 + glide(4 * f, d) * env_exp(d, 0.2) * 0.2
    mallet = lp(noise(d), 600) * env_exp(d, 0.012) + tone(hz(50), d, 0.08) * 0.5
    return norm(sub + mallet * 0.9)


def pulse(m):
    """The low pulse, with enough second and third harmonic to survive a phone speaker."""
    d = 0.45
    f = hz(m)
    x = tone(f, d, 0.12) + tone(2 * f, d, 0.1) * 0.4 + tone(3 * f, d, 0.07) * 0.15
    return x * np.minimum(t_(d) / 0.006, 1)


def shimmer(d):
    """The light that reads the screen."""
    x = sweep(d, 3000, 9500) * 0.7
    swell = np.sin(np.pi * t_(d) / d) ** 2
    for m, a in ((93, 0.25), (98, 0.18), (105, 0.12)):
        x = x + np.sin(2 * np.pi * hz(m) * t_(d)) * swell * a * (1 + 0.3 * np.sin(2 * np.pi * 5 * t_(d)))
    return norm(x)


def collapse():
    """The account node closing to a line."""
    d = 0.5
    fall = glide(900 * np.exp(-t_(d) / 0.12) + 120, d) * env_exp(d, 0.15)
    return norm(fall * 0.5 + sweep(d, 3000, 300) * 0.6)


def pad(notes, d, attack=0.8, release=1.6, cutoff=1500):
    """A soft chord under the mallets: three detuned copies of each note, spread left to right."""
    n = int((d + release) * SR)
    t = np.arange(n) / SR
    out = np.zeros((n, 2))
    for m in notes:
        for detune, pan in ((-0.07, -0.7), (0.06, 0.7), (0.0, 0.0)):
            f = hz(m + detune)
            phase = rng.uniform(0, 2 * np.pi)
            voice = sum(np.sin(2 * np.pi * f * h * t + phase * h) / h**1.7 for h in range(1, 7))
            out[:, 0] += voice * (1 - pan) / 2
            out[:, 1] += voice * (1 + pan) / 2
    envelope = np.minimum(t / attack, 1) * np.where(t < d, 1, np.exp(-(t - d) / (release / 4)))
    out = np.stack([lp(out[:, c], cutoff) for c in range(2)], 1) * envelope[:, None]
    return out / np.abs(out).max()


def put(buf, stereo, at, gain):
    s = int(at * SR)
    e = min(len(buf), s + len(stereo))
    buf[s:e] += stereo[: e - s] * gain


# ─────────── Score ───────────
# One bar of D major pentatonic. It is built a note at a time while the assistant works, taken away
# again while the command waits for approval, and played whole once the fix has run. During the sync
# a second marimba plays it two notes late, then one, then together: two devices arriving at the same state.

D2, G2, A2, D3, A3, D4, E4, Fs4, A4, B4, D5, E5, Fs5, A5 = 38, 43, 45, 50, 57, 62, 64, 66, 69, 71, 74, 76, 78, 81
D6, E6, Fs6, A6 = 86, 88, 90, 93
PATTERN = [D4, A4, E4, B4, Fs4, A4, D5, A4]
JOINS = [0, 4, 2, 6, 3, 7, 1, 5]
PENTATONIC = [D6, E6, Fs6, A6, A6 + 2, D6 + 12]

SEND, CARD, HUSH, CLICK = first("send"), first("card"), first("hush"), first("click")
OK, WIDE, LEAVE, PUSH = first("lock_ok", i=2), first("whip", wide=1), first("leave", i=0), first("push")
QUIET, OFF, ICON, WORD, LAST = first("hush", room=1), first("off"), first("icon"), first("word"), first("last")
LINES = [e["t"] for e in EV if e["type"] == "line"]

score = []


def bar(t0, count, vel, pan=0.0, late=0, until=None, gain=1.0):
    sounding = set(JOINS[:count])
    for i in range(8):
        t = t0 + i * EIGHTH
        if i in sounding and (until is None or t < until):
            accent = 1.12 if i % 4 == 0 else 1.0
            score.append((t, "marimba", PATTERN[(i - late) % 8], 0.6, vel * accent, pan, gain))


def bars(t0, t1):
    return np.arange(t0, t1 - 1e-6, BAR)


# The soft velocity layer is far quieter than the one the full pattern plays on, so the build is lifted to sit under it, not out of earshot.
SOFT = 1.6
score.append((SEND, "marimba", D4, 1.0, 0.5, 0, SOFT))
build = bars(np.ceil((SEND + 1) / BAR) * BAR, CARD)
for k, t in enumerate(build):
    bar(t, 2 * (k + 1), 0.4 + 0.06 * k, gain=SOFT)
for k, t in enumerate(bars(CARD, HUSH)):
    bar(t, max(4 - 2 * k, 1), 0.46 - 0.07 * k, until=HUSH - 0.4, gain=SOFT)

# The digits of 200 lock on a rising triad, and the last one is the downbeat of the chord.
for i, (m, top) in enumerate(((D5, D6), (Fs5, Fs6), (A5, A6))):
    t = first("lock_ok", i=i)
    score.append((t, "vibraphone_hard", m, 2.0, 0.62, -0.2 + 0.2 * i))
    score.append((t, "glockenspiel", top, 2.0, 0.34, 0.2 - 0.2 * i))
for m, pan in ((A3, -0.3), (D4, -0.1), (Fs4, 0.1), (E5, 0.3)):
    score.append((OK, "vibraphone", m, 5.0, 0.66, pan))

FULL = np.ceil(OK / BAR) * BAR
UNISON = QUIET - 0.1 - 1.5
for t in bars(FULL, UNISON):
    bar(t, 8, 0.6, pan=-0.35 if t >= LEAVE else 0.0)
    if LEAVE <= t < PUSH:
        bar(t, 8, 0.58, pan=0.4, late=2)
    elif t >= PUSH:
        bar(t, 8, 0.58, pan=0.4, late=1)
bar(UNISON, 6, 0.58, pan=-0.12, gain=0.85)
bar(UNISON, 6, 0.56, pan=0.12, gain=0.85)
for m in (D4, A4, D5):
    score.append((QUIET - 0.1, "marimba", m, 0.08, 0.7, 0, 0.8))

# End card: one chord for the icon, four glockenspiel notes down to the tonic, the last on the typed URL.
for m, pan in ((A3, -0.35), (D4, -0.15), (Fs4, 0.0), (A4, 0.15), (E5, 0.35)):
    score.append((ICON + 0.012 * (m - A3), "vibraphone", m, 7.0, 0.52, pan))
for t, m in zip([WORD, *LINES, LAST], (Fs6, A6, E6, D6)):
    score.append((t, "glockenspiel", m, 4.0, 0.3 if t < LAST else 0.26, 0.1))
score.append((LAST, "vibraphone", D4, 5.0, 0.4, -0.1))

music = S.room(S.render(score, DUR, master=False), size=0.5, mix=0.2).astype(np.float64)

low = np.zeros((N, 2))
for t in np.arange(FULL, QUIET - 0.2, BEAT):
    add(low, pulse(G2 if PUSH <= t < UNISON else D2), t, 0.13)
add(low, pulse(D2), ICON, 0.18)
add(low, pulse(D2), LAST, 0.14)

pads = np.zeros((N, 2))
put(pads, pad([D2, A2, D3, Fs4 - 12, A3, E4], PUSH - OK, attack=0.05), OK, 0.09)
put(pads, pad([G2, D3, Fs4 - 12, A3, B4 - 12], UNISON - PUSH, attack=0.6), PUSH, 0.08)
put(pads, pad([D2, A2, D3, A3, E4], QUIET - UNISON - 0.1, attack=0.3, release=0.2), UNISON, 0.08)
put(pads, pad([D2, A2, D3, Fs4 - 12, A3, E4], LAST - ICON + 1.2, attack=0.4, release=5), ICON, 0.1)

# ─────────── Foley ───────────

fol = np.zeros((N, 2))
SIDE = {"leave": -0.5, "stamp": 0.0, "arrive": 0.5}
ARRIVE = (Fs6, A6, D6 + 12)
ROWS = (E5, Fs5, A5)

for e in EV:
    t, kind = e["t"], e["type"]
    if kind == "lock_bad":
        add(fol, wrong(e["i"]), t, 0.42, (-0.25, 0, 0.25)[e["i"]])
    elif kind == "pull":
        add(fol, sweep(1.7, 2600, 240), t - 0.05, 0.16)
    elif kind == "panel":
        add(fol, sweep(0.32, 700, 4200), t - 0.06, 0.12, 0.4)
        add(fol, felt(300), t + 0.16, 0.1, 0.4)
    elif kind == "key":
        add(fol, key(e.get("soft")), t, 0.12 if e.get("soft") else 0.18, 0.2)
    elif kind == "send":
        add(fol, felt(240), t, 0.15, 0.3)
        add(fol, key(), t, 0.16, 0.3)
    elif kind == "sweep":
        # The shimmer starts a quarter of a second before the light: the sound leads the cut.
        add(fol, shimmer(e["d"] + 0.5), t - 0.25, 0.13, -0.2)
    elif kind == "row":
        add(fol, sweep(0.16, 1200, 3600), t - 0.03, 0.05, 0.4)
        add(fol, tick(1700), t, 0.1, 0.4)
    elif kind == "tick":
        add(fol, tick(2400), t, 0.12, 0.4)
        add(fol, tone(hz(A6), 0.18, 0.04), t, 0.035, 0.4)
    elif kind == "found":
        score_note = S.note("glockenspiel", A6, 2.0, 0.3)
        add(fol, score_note, t, 0.5, 0.3)
        add(fol, felt(420), t, 0.1, 0.3)
    elif kind == "card":
        add(fol, sweep(0.4, 500, 3000), t - 0.08, 0.12, 0.3)
        add(fol, felt(200), t + 0.12, 0.2, 0.3)
        add(fol, sweep(1.6, 2000, 180), t + 0.1, 0.07)
    elif kind == "hover":
        add(fol, tick(2800), t, 0.08, 0.3)
    elif kind == "click":
        add(fol, press(), t, 0.62)
        add(fol, key(), t, 0.3)
    elif kind == "tap":
        add(fol, key(), t, 0.22, 0.3)
        add(fol, felt(260), t, 0.1, 0.3)
    elif kind == "whip":
        wide = e.get("wide")
        gain = 0.2 if wide else 0.09 if e.get("soft") else 0.15
        add(fol, sweep(e["d"] + 0.25, 5200 if wide else 900, 420 if wide else 5200, shape=1.2), t - 0.1, gain)
    elif kind == "lock_ok":
        if e["i"] == 0:
            add(fol, grains(0.3, 60, PENTATONIC), t - 0.24, 0.05)
        add(fol, felt(380 + 40 * e["i"]), t, 0.14)
    elif kind == "dive":
        add(fol, sweep(e["d"] + 0.15, 500, 6500), t - 0.05, 0.14)
        add(fol, press()[: int(0.9 * SR)] * env_exp(0.9, 0.3), t + e["d"], 0.3)
    elif kind == "land":
        add(fol, felt(260), t, 0.2)
        add(fol, S.note("marimba", D3, 1.2, 0.6), t, 0.5)
        add(fol, felt(330), t + 0.3, 0.14, 0.5)
        add(fol, S.note("marimba", A3, 1.0, 0.5), t + 0.3, 0.4, 0.5)
    elif kind == "track":
        add(fol, sweep(e["d"], 600, 1800, shape=1.0), t, 0.06)
    elif kind == "leave":
        add(fol, grains(0.28, 70), t - 0.3, 0.07, SIDE[kind])
        add(fol, sweep(0.45, 900, 4500), t - 0.02, 0.09, SIDE[kind] / 2)
    elif kind == "stamp":
        late = e["i"] >= 3
        add(fol, felt(300 if late else 360), t, 0.16, 0.0)
        add(fol, grains(0.12, 90), t, 0.05, 0.0)
        if late:
            add(fol, S.note("vibraphone", ROWS[e["i"] - 3], 2.0, 0.45), t, 0.4, 0.0)
    elif kind == "arrive":
        add(fol, grains(0.22, 60, PENTATONIC), t - 0.02, 0.045, SIDE[kind])
        add(fol, S.note("glockenspiel", ARRIVE[e["i"]], 2.0, 0.36), t, 0.5, SIDE[kind])
        add(fol, felt(440), t, 0.1, SIDE[kind])
    elif kind == "push":
        add(fol, sweep(e["d"] + 0.3, 400, 5200), t - 0.1, 0.09)
    elif kind == "off":
        add(fol, collapse(), t, 0.26)
        add(fol, tick(1500), t + 0.24, 0.12)
    elif kind == "icon":
        add(fol, shimmer(1.3), t - 0.15, 0.09)
    elif kind == "word":
        add(fol, sweep(0.5, 800, 4200), t - 0.05, 0.07)

# The opening runs inside the unreadable number: glyph noise that thins out as each digit locks.
LOCKS = [e["t"] for e in EV if e["type"] == "lock_bad"]
for i, t in enumerate(LOCKS):
    add(fol, grains(t, 46 - 8 * i), 0, 0.045, (-0.4, 0, 0.4)[i])

# ─────────── Room ───────────

clock = np.arange(N) / SR


def ramp(a, b, rise=0.3, fall=0.3):
    return np.clip((clock - a) / rise, 0, 1) * np.clip((b - clock) / fall, 0, 1)


PULL = first("pull")
PANEL = first("panel")
room = lp(brown(DUR), 220) * 0.01
fan = bp(noise(DUR), 280, 1600) * 0.03
# The machine room is loud inside the 502, backs off behind the conversation, and returns while the command waits.
strain = ramp(0, PULL + 0.6, 0.05, 1.4) + 0.3 * ramp(PULL, CARD, 1.5, 0.5) + 1.6 * np.clip((clock - CARD) / (HUSH - CARD), 0, 1) ** 1.6 * (clock < HUSH)
whine_pitch = 5200 + 1700 * np.clip(clock / LOCKS[-1], 0, 1) + 30 * np.sin(2 * np.pi * 0.7 * clock)
whine = glide(whine_pitch, DUR) * 0.004 * (ramp(0, PULL + 0.3, 1.2, 0.5) + np.clip((clock - CARD) / (HUSH - CARD), 0, 1) ** 2 * (clock < HUSH))
air = lp(noise(DUR), 700) * 0.003 * (clock > CLICK)
bed = room + fan * strain + whine + air
amb = np.stack([bed, np.roll(bed, 37)], 1)
for t in np.arange(0, PANEL - 0.2, BEAT):
    add(amb, pulse(37.6), t, 0.2 * (1 - 0.6 * t / PANEL))

# ─────────── Mix ───────────

mix = music + low + pads + fol + amb


def cut(t0, t1, floor=None):
    """A silence with an edge short enough to read as a cut and long enough not to click."""
    edge = int(0.02 * SR)
    s, e = int(t0 * SR), int(t1 * SR)
    mix[s - edge : s] *= np.linspace(1, 0, edge)[:, None]
    mix[s:e] = 0 if floor is None else floor[s:e, None]


fade = int(0.8 * SR)
mix[-fade:] *= np.linspace(1, 0, fade)[:, None] ** 2
for c in range(2):
    mix[:, c] = limit(mix[:, c], 0.95)
for e in EV:
    if e["type"] == "hush":
        cut(e["t"], e["t"] + e["d"], room * 0.1 if e.get("room") else None)

os.makedirs(os.path.dirname(os.path.abspath(OUT)), exist_ok=True)
sf.write(OUT, mix.astype(np.float32), SR)
print(f"{OUT}: {DUR}s, peak {np.abs(mix).max():.3f}")
