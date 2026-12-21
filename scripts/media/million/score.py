"""The score and every sound of the film, synthesized from nothing but numbers."""

import argparse
from pathlib import Path

import numpy as np
import soundfile
from scipy import signal
from scipy.ndimage import gaussian_filter1d, maximum_filter1d

from film import BOUNCES, FIRST_STEP, FREEZE, OUT, STEP, Pier

RATE = 48000
END = 62.4
BEAT = 0.6
RESUME = 46.8
# Where the orange ball leaves the pier and lands on it, twice, at the very end.
HOPS = [60.3, 60.86, 61.14]
rng = np.random.default_rng(808)

# Notes, as semitones above D.
MINOR = [0, 3, 5, 7, 10]


def note(semitones):
    """Hertz, from semitones above the D below middle C."""
    return 146.832 * 2 ** (semitones / 12)


def times(seconds):
    return np.arange(int(seconds * RATE)) / RATE


def curve(*points, length=END):
    """Straight lines through (time, value) points."""
    t, v = zip(*points)
    return np.interp(times(length), t, v)


def band(x, low=None, high=None, order=2):
    if low and high:
        sos = signal.butter(order, [low, high], "bandpass", fs=RATE, output="sos")
    elif low:
        sos = signal.butter(order, low, "highpass", fs=RATE, output="sos")
    else:
        sos = signal.butter(order, high, "lowpass", fs=RATE, output="sos")
    return signal.sosfilt(sos, x, axis=0)


def sweep(x, cutoff):
    """A lowpass whose cutoff moves: a crossfade between fixed filters an octave apart."""
    cutoff = np.clip(cutoff, 45, 18000)
    at = np.log2(cutoff / 45)
    out = np.zeros_like(x)
    for k in range(int(np.ceil(at.max())) + 1):
        weight = np.clip(1 - np.abs(at - k), 0, 1)
        if weight.any():
            wet = band(x, high=min(45 * 2.0**k, 21000))
            out += wet * (weight if x.ndim == 1 else weight[:, None])
    return out


def noise(seconds, channels=2, tilt=0.5):
    """White at tilt 0, pink at 0.5, brown at 1."""
    n = int(seconds * RATE)
    f = np.fft.rfftfreq(n, 1 / RATE)
    f[0] = f[1]
    shape = np.maximum(f, 20) ** -tilt
    raw = np.fft.rfft(rng.normal(size=(n, channels)), axis=0) * shape[:, None]
    x = np.fft.irfft(raw, n, axis=0)
    return x / x.std()


class Bus:
    def __init__(self):
        self.x = np.zeros((int(END * RATE), 2))

    def add(self, sound, at, gain=1.0, pan=0.0):
        """Mix a mono or stereo sound in at a time in seconds."""
        if sound.ndim == 1:
            a = (pan + 1) * np.pi / 4
            sound = sound[:, None] * [np.cos(a) * 1.414, np.sin(a) * 1.414]
        i = int(round(at * RATE))
        if i < 0:
            sound, i = sound[-i:], 0
        sound = sound[: len(self.x) - i]
        self.x[i : i + len(sound)] += sound * gain


# --- instruments ------------------------------------------------------------------------------


def ring(partials, seconds):
    """A struck thing: decaying sines given as (hertz, amplitude, decay in seconds)."""
    t = times(seconds)
    out = sum(a * np.exp(-t / d) * np.sin(2 * np.pi * f * t + rng.uniform(0, 0.4)) for f, a, d in partials)
    return out * np.minimum(t / 0.0008, 1)


def click(seconds, low, high, decay):
    t = times(seconds)
    return band(rng.normal(size=len(t)), low, high) * np.exp(-t / decay)


def tock(force=1.0):
    """The orange ball on a hard floor. The film starts and ends on it."""
    body = ring([(523, 0.8, 0.07), (1174, 1, 0.045), (2210, 0.5 * force, 0.02), (3790, 0.35 * force, 0.011)], 0.5)
    low = ring([(147, 0.9, 0.05)], 0.5)
    body[: int(0.02 * RATE)] += click(0.02, 1500, 9000, 0.002) * 0.5 * force
    return (body + low) * force**0.8


def mallet(f, bright=0.5, seconds=1.6):
    """Between a marimba and a kalimba."""
    long = 0.75 * (220 / f) ** 0.45
    x = ring([(f, 1, long), (f * 3.98, 0.35 * bright, long * 0.3), (f * 9.6, 0.2 * bright, long * 0.1)], seconds)
    x[: int(0.01 * RATE)] += click(0.01, 1200, 7000, 0.002) * 0.3 * bright
    return x


def chime(f, seconds=5.0):
    """A small bright bell."""
    parts = [(1, 1, 1.6), (2.76, 0.5, 0.9), (5.4, 0.28, 0.45), (8.93, 0.14, 0.2)]
    return ring([(f * r, a, d) for r, a, d in parts], seconds)


def rin(f, seconds=9.0):
    """A temple bowl: each partial is a close pair, so it beats."""
    out = np.zeros(int(seconds * RATE))
    for r, a, d in [(1, 1, 4.2), (2.72, 0.7, 2.6), (5.1, 0.35, 1.4), (8.1, 0.18, 0.7), (11.6, 0.08, 0.3)]:
        out += ring([(f * r - 0.45, a / 2, d), (f * r + 0.45, a / 2, d)], seconds)
    return out


def koto(f, seconds=3.5, bend=0.0, bright=0.6):
    """A plucked silk string, by Karplus and Strong, with a pressed bend after the pluck."""
    n = int(seconds * RATE)
    delay = RATE / f - 0.5
    whole = int(delay)
    part = delay - whole
    burst = rng.uniform(-1, 1, whole + 2)
    burst = band(burst, high=2500 + 9000 * bright)
    x = np.zeros(n)
    x[: len(burst)] = burst
    # Plucked near the bridge.
    near = max(int(delay * 0.13), 1)
    x[near:] -= 0.8 * x[:-near].copy()
    loss = 0.5 ** (1 / (f * 0.95 * (180 / f) ** 0.35))
    a = np.zeros(whole + 3)
    a[0] = 1
    a[whole] -= loss * 0.5 * (1 - part)
    a[whole + 1] -= loss * 0.5
    a[whole + 2] -= loss * 0.5 * part
    y = signal.lfilter([1], a, x)
    if bend:
        t = times(seconds)
        up = bend * np.interp(t, [0, 0.22, 0.42, 0.8, 1.2], [0, 0, 1, 1, 0.0])
        y = np.interp(np.cumsum(2 ** (up / 12)) - 1, np.arange(n), y)
    body = y + 0.5 * band(y, 180, 420) + 0.3 * band(y, 900, 1500)
    body *= np.minimum(1, (seconds - times(seconds)) / 0.3)
    return body / np.abs(body).max()


def taiko(size=1.0, force=1.0, seconds=None):
    """From a shime (0.25) to a drum as big as a house (2)."""
    f = 80 / size**0.8
    seconds = seconds or 0.7 + 1.5 * size
    t = times(seconds)
    fall = 1 + (0.55 + 0.25 * force) * np.exp(-t / (0.03 * size**0.5))
    phase = 2 * np.pi * f * np.cumsum(fall) / RATE
    out = np.zeros(len(t))
    for r, a, d in [(1, 1, 0.42), (1.59, 0.55, 0.22), (2.14, 0.4, 0.15), (2.65, 0.25, 0.1), (3.5, 0.18, 0.06)]:
        out += a * np.exp(-t / (d * size**0.7)) * np.sin(phase * r)
    skin = click(0.12, 250 / size**0.4, 3200 / size**0.4, 0.016 * size**0.5)
    out[: len(skin)] += skin * 1.1 * force
    stick = click(0.02, 2000, 9000, 0.0025)
    out[: len(stick)] += stick * 0.5 * force
    return np.tanh(out * 1.5 * force**0.6) * force * np.minimum(1, (seconds - t) / 0.05)


def boom(seconds=6.0, depth=1.0):
    """A million balls hitting the floor at once."""
    t = times(seconds)
    f = 41 + 75 * np.exp(-t / 0.12)
    sub = np.sin(2 * np.pi * np.cumsum(f) / RATE) * np.exp(-t / (1.1 * depth))
    # Small speakers have no bass, so its overtones have to carry it.
    sub = np.tanh(sub * 3.2) * 0.75
    blast = noise(seconds, 2, 0.4)
    blast = sweep(blast, 120 + 9000 * np.exp(-t / 0.09) + 900 * np.exp(-t / 0.7))
    blast *= (np.exp(-t / 0.12) + 0.4 * np.exp(-t / 0.9))[:, None]
    crack = click(0.08, 900, 8000, 0.012)
    out = sub[:, None] + blast * 0.62
    out[: len(crack)] += crack[:, None] * 0.9
    out[: int(2.4 * RATE)] += np.tile(taiko(2.0, 1.0, 2.4)[:, None], 2) * 0.8
    return np.tanh(out * 1.2) * np.minimum(1, (seconds - t) / 0.4)[:, None]


def saws(f, seconds, players=6, spread=0.09, wobble=0.12):
    """Several players on one note, in stereo."""
    t = times(seconds)
    out = np.zeros((len(t), 2))
    for p in range(players):
        rate, start = rng.uniform(4.6, 6.1), rng.uniform(0, 6.28)
        cents = rng.normal(0, spread) + wobble * np.sin(2 * np.pi * rate * t + start) * np.minimum(t / 0.5, 1)
        cents += 0.04 * gaussian_filter1d(rng.normal(size=len(t) // 480 + 2), 6).repeat(480)[: len(t)] * 3
        step = f * 2 ** (cents / 12) / RATE
        phase = (rng.random() + np.cumsum(step)) % 1
        wave = 2 * phase - 1
        # Round off the jump, so that it doesn't alias.
        near = phase < step
        u = phase[near] / step[near]
        wave[near] -= 2 * u - u * u - 1
        near = phase > 1 - step
        u = (phase[near] - 1) / step[near]
        wave[near] -= u * u + 2 * u + 1
        pan = (p + 0.5) / players * 1.5 - 0.75
        a = (pan + 1) * np.pi / 4
        out += wave[:, None] * [np.cos(a), np.sin(a)]
    return out / players**0.5


def envelope(seconds, attack, release, sustain=1.0):
    t = times(seconds)
    up = np.minimum(t / attack, 1) ** 1.3
    down = np.clip((seconds - t) / release, 0, 1) ** 1.3
    return (up * down * sustain)[:, None]


def strings(f, seconds, attack=0.25, release=0.4, bright=2600.0, grow=None):
    t = times(seconds)
    x = saws(f, seconds)
    loud = envelope(seconds, attack, release)
    if grow:
        loud = loud * np.interp(t, [0, seconds], grow)[:, None]
    cut = bright * (0.35 + 0.65 * loud[:, 0]) + f
    x = sweep(x, cut)
    x += band(x, 350, 700) * 0.5 + band(noise(seconds, 2, 0.3), 2500, 7000) * 0.02
    return x * loud


def stab(f, seconds=0.32, bright=3200.0):
    """A short, hard bow stroke."""
    t = times(seconds)
    x = sweep(saws(f, seconds, 5, wobble=0.0), f + bright * np.exp(-t / 0.09) + 300)
    return x * (np.minimum(t / 0.006, 1) * np.exp(-t / (seconds * 0.38)) * np.clip((seconds - t) / 0.03, 0, 1))[:, None]


def horn(f, seconds, attack=0.09, release=0.35, blare=1.0):
    """Low brass that opens as it gets louder."""
    t = times(seconds)
    loud = envelope(seconds, attack, release)
    x = saws(f, seconds, 5, spread=0.05, wobble=0.05)
    x = sweep(x, f * 1.5 + 2600 * blare * loud[:, 0] ** 2)
    return np.tanh(x * 1.6) * loud


def choir(f, seconds, attack=0.9, release=1.0):
    """Voices on "ah"."""
    x = saws(f, seconds, 8, spread=0.12, wobble=0.2)
    out = band(x, high=500) * 0.35
    for centre, width, a in [(730, 130, 1.0), (1090, 160, 0.7), (2440, 260, 0.28), (3400, 400, 0.12)]:
        out += band(x, centre - width, centre + width, 1) * a
    out += band(noise(seconds, 2, 0.3), 1800, 6000) * 0.012
    return out * envelope(seconds, attack, release)


KERNELS = [
    ring([(f, 1, 0.0035), (f * rng.uniform(1.6, 1.9), 0.6, 0.0025), (f * rng.uniform(2.6, 3.2), 0.35, 0.0015)], 0.03)
    for f in 560 * 2 ** (np.arange(28) / 9.5 + rng.uniform(0, 0.08, 28))
]


def hail(density, tone=0.0):
    """Balls hitting balls, at this many a second along a curve. Tone from -1, low, to 1, high."""
    out = np.zeros((len(density), 2))
    busy = np.flatnonzero(density > 0)
    here = slice(busy[0], min(busy[-1] + RATE // 10, len(density)))
    rates = np.clip(density[here], 0, 3e5) / RATE / len(KERNELS)
    for k, kernel in enumerate(KERNELS):
        weight = np.exp(tone * (k / 27 * 6 - 3) * 0.5)
        for side in (0, 1):
            hits = rng.poisson(rates) * rng.exponential(1.0, len(rates)) ** 1.6
            out[here, side] += signal.oaconvolve(hits, kernel)[: len(rates)] * weight
    return out


def hall(x, seconds=3.2, warm=5200.0, ahead=0.018, key=1):
    """The sound of a big room, from noise that dies away, the highs first."""
    local = np.random.default_rng(key)
    n = int(seconds * 1.4 * RATE)
    t = np.arange(n) / RATE
    tail = np.zeros((n, 2))
    edges = [(None, 250, 1.1), (250, 1000, 1.0), (1000, 3500, 0.8), (3500, 9000, 0.45)]
    for low, high, long in edges:
        raw = band(local.normal(size=(n, 2)), low, high)
        tail += raw * np.exp(-6.9 * t / (seconds * long))[:, None]
    tail *= np.minimum(t / 0.03, 1)[:, None]
    tail = band(tail, high=warm)
    lead = np.zeros((int(ahead * RATE), 2))
    tail = np.concatenate([lead, tail])
    tail /= np.sqrt((tail**2).sum(0))
    return np.stack([signal.oaconvolve(x[:, s], tail[:, s])[: len(x)] for s in (0, 1)], -1)


# --- the film ---------------------------------------------------------------------------------


def bounces(bus, at, gain):
    """The first ball falls in, or the last one lands: the same five touches and a rest."""
    for n, (when, length) in enumerate([*BOUNCES, (2.05, 0.06)]):
        force = min(length / 0.62, 1) ** 0.8
        bus.add(tock(force), at + when - BOUNCES[0][0], gain * (0.45 + 0.55 * force), 0.06 * (-1) ** n)


def run(step, k):
    """Pitch of the nth of nine drops: up the minor pentatonic."""
    return MINOR[k % 5] + 12 * (k // 5)


def count(dry, wet, low):
    """Nine drops a step, each step ten times as heavy."""
    # The bass under each step.
    roots = [0, -2, -4, -7, -5, -5]
    for s in range(6):
        begin = FIRST_STEP + STEP * s
        for k in range(9):
            at = begin + STEP / 10 * k
            pan = (k - 4) / 6 * (0.5 if s < 5 else 0.3)
            up = run(s, k)
            rise = 0.75 + 0.25 * k / 8
            if s == 0:
                dry.add(tock(0.8), at, 0.32, pan)
                wet.add(mallet(note(up + 12), 0.6), at, 0.34 * rise, pan)
            elif s == 1:
                wet.add(mallet(note(up + 12), 0.8), at, 0.36 * rise, pan)
                wet.add(chime(note(up + 24), 1.5), at, 0.05 * rise, -pan)
                dry.add(taiko(0.25, 0.4), at, 0.12 * rise, pan)
            elif s == 2:
                wet.add(mallet(note(up), 1.0), at, 0.36 * rise, pan)
                wet.add(mallet(note(up + 12), 1.0), at, 0.22 * rise, -pan)
                dry.add(taiko(0.32, 0.7), at, 0.3 * rise, pan)
            elif s == 3:
                wet.add(mallet(note(up), 1.0), at, 0.3 * rise, pan)
                wet.add(stab(note(up - 12)), at, 0.26 * rise)
                dry.add(taiko(0.62, 0.8), at, 0.5 * rise, pan)
            elif s == 4:
                wet.add(stab(note(up - 12), 0.4), at, 0.26 * rise)
                wet.add(stab(note(up), 0.4), at, 0.22 * rise)
                wet.add(horn(note(up - 24), 0.26, 0.02, 0.1), at, 0.15 * rise)
                low.add(taiko(1.0, 0.9), at, 0.62 * rise, pan)
            else:
                wet.add(stab(note(up - 12), 0.5, 5000), at, 0.3 * rise)
                wet.add(stab(note(up + 12), 0.4, 5000), at, 0.18 * rise)
                wet.add(horn(note(up - 24), 0.3, 0.02, 0.1, 1.4), at, 0.22 * rise)
                low.add(taiko(1.7, 1.0), at, 0.85 * rise, pan)
        bass = note(roots[s] - 12)
        if s >= 1:
            wet.add(strings(bass, 1.35, 0.03, 0.25, 500 + 420 * s), begin, 0.05 + 0.045 * s)
        if s >= 3:
            low.add(horn(bass / 2, 1.3, 0.04, 0.3, 0.3 * s), begin, 0.05 * s)
    # The balls themselves, more of them each time.
    density = np.zeros(int(END * RATE))
    t = times(END)
    for s, (many, spread) in enumerate([(0, 1), (300, 0.03), (2200, 0.04), (9000, 0.05), (24000, 0.07), (60000, 0.15)]):
        for k in range(9):
            at = FIRST_STEP + STEP * s + STEP / 10 * k
            i, j = int(at * RATE), int((at + spread * 5) * RATE)
            density[i:j] += many * np.exp(-(t[i:j] - at) / spread)
    dry.x += hail(density, -0.1) * curve((0, 0.05), (4.8, 0.034), (7.2, 0.017), (8.4, 0.012), (9.6, 0.009), (11, 0.009))[:, None]
    # A million.
    top = FIRST_STEP + 6 * STEP
    low.add(boom(3.6, 0.7), top - 0.02, 0.62)
    for s in (-24, -12, -5, 0, 7, 12):
        wet.add(horn(note(s), 1.9, 0.03, 1.2, 1.1), top, 0.12)
        wet.add(strings(note(s + 12), 2.2, 0.03, 1.4, 4200), top, 0.09)
    for s in (24, 31, 36):
        wet.add(chime(note(s), 3), top, 0.08)


def lift(dry, wet, low):
    """The whole weight goes up, and then there is nothing."""
    span = 3.3
    t = times(span)
    swell = np.interp(t, [0, 0.5, 2.2, 2.9, span], [0, 0.5, 1, 0.7, 0]) ** 1.2
    shake = 1 + 0.35 * np.sin(2 * np.pi * 11.3 * t)
    f = 33 + 13 * (t / span)
    sub = np.tanh(np.sin(2 * np.pi * np.cumsum(f) / RATE) * 2.6) * shake * swell
    low.add(sub, 10.8, 0.26)
    groan = noise(span, 2, 0.8)
    low.add(band(groan, 50, 420) * (swell * shake)[:, None], 10.8, 0.11)
    # Clusters that climb with it.
    for k, s in enumerate((-12, -11, -5, 0, 1, 7)):
        x = saws(note(s), span, 4, 0.1, 0.1)
        bent = 5 * np.clip((t - 0.4) / 2.6, 0, 1) ** 1.5
        at = np.cumsum(2 ** (bent / 12)) / 2 ** (5 / 12)
        x = np.stack([np.interp(at, np.arange(len(t)), x[:, c]) for c in (0, 1)], -1)
        wet.add(sweep(x, 200 + 2400 * swell) * swell[:, None], 10.8, 0.07)
    # A few stray balls drop off.
    density = curve((10.8, 0), (10.9, 900), (11.6, 1500), (12.8, 160), (13.6, 12), (14.0, 0))
    dry.x += hail(density, 0.2) * 0.03
    # A heartbeat, and one very high string.
    for at in (13.8, 14.04, 14.6, 14.84):
        low.add(taiko(1.5, 0.35), at, 0.36 if at in (13.8, 14.6) else 0.24)
    wet.add(strings(note(36), 1.45, 0.7, 0.03, 5000, (0.4, 1.4)), 13.55, 0.03)


def fall(dry, wet, low):
    """Three times the same impact: from outside, from above, and coming at you."""
    span = 1.2
    t = times(span)
    rush = noise(span, 2, 0.5)
    rush = sweep(rush, 200 + 7000 * (t / span) ** 3) * ((t / span) ** 2.6)[:, None]
    rush *= np.minimum(1, (span - 0.05 - t).clip(0) / 0.02)[:, None]
    dry.add(rush, 15.0, 0.34)
    whine = signal.sawtooth(2 * np.pi * np.cumsum(620 * 2 ** (-2.2 * (t / span) ** 1.6)) / RATE)
    wet.add(band(whine, 200, 2500) * (t / span) ** 1.5 * np.minimum(1, (span - 0.05 - t).clip(0) / 0.02), 15.0, 0.035)
    low.add(boom(6.0, 1.3), 16.2, 1.0)
    low.add(boom(5.0, 1.0), 17.64, 0.8)
    low.add(boom(6.0, 1.5), 20.13, 0.9)
    # Air drawn in before the second and the third.
    for at, long in ((17.64, 0.5), (20.13, 0.85)):
        t = times(long)
        x = sweep(noise(long, 2, 0.4), 300 + 6000 * (t / long) ** 2) * ((t / long) ** 3)[:, None]
        dry.add(x, at - long, 0.2)
    # Hail, faster as more of the million is on the floor.
    density = curve((16.19, 0), (16.2, 9e4), (16.5, 1.1e5), (17.39, 1.6e5), (17.4, 1e3), (17.63, 1e3), (17.64, 8e4),
                    (18.0, 1.2e5), (19.19, 1.7e5), (19.2, 0), (20.12, 0), (20.13, 2e4), (21.2, 9e4), (22.1, 2.6e5),
                    (22.8, 3e5), (22.9, 0))  # fmt: skip
    loud = curve((16.2, 1), (17.4, 0.7), (17.64, 0.8), (19.2, 0.62), (20.13, 0.35), (21.2, 0.6), (22.0, 1.25),
                 (22.4, 1.4), (22.8, 0.5), (22.9, 0))  # fmt: skip
    dry.x += hail(density, -0.35) * (loud * 0.0062)[:, None]
    roar = noise(3.0, 2, 0.75)
    t = times(3.0)
    low.add(band(roar, 45, 900) * np.interp(t, [0, 0.6, 1.9, 2.4, 3], [0, 0.35, 1, 0.9, 0])[:, None] ** 1.4, 19.95, 0.34)
    # Drums and brass on the first two, then only the ball and the hush before the third.
    for at, size in ((16.8, 1.0), (17.1, 0.8), (18.24, 1.0), (18.54, 0.8), (18.84, 1.0), (18.99, 0.8)):
        low.add(taiko(size, 0.9), at, 0.5)
    for s in (-24, -17, -12, 0):
        wet.add(horn(note(s), 1.5, 0.03, 0.6, 1.3), 16.2, 0.16)
        wet.add(horn(note(s - 2 if s != -17 else s), 1.5, 0.03, 0.4, 1.3), 17.64, 0.15)
        wet.add(horn(note(s + 1), 2.4, 1.6, 0.3, 1.2), 20.2, 0.13)
    wet.add(strings(note(36), 0.95, 0.05, 0.04, 5000), 19.2, 0.035)
    wet.add(strings(note(37), 0.95, 0.05, 0.04, 5000), 19.2, 0.02)


def sea(dry, wet, low):
    """Drums and strings, from the first swell to the moment the great wave stops."""
    begin, stop = 22.8, FREEZE
    # Chords by beat: length in beats, bass, and the notes above it.
    chords = [
        (4, -24, (0, 7, 12)),
        (3, -24, (0, 5, 8)),
        (3, -29, (1, 7, 10)),
        (4, -28, (-4, 3, 8, 10)),
        (3, -26, (-2, 5, 10, 14)),
        (2, -24, (0, 7, 12, 15)),
        (2, -26, (0, 5, 10, 15)),
        (2, -28, (-4, 3, 8, 15)),
        (2, -31, (-7, 5, 8, 17)),
        (2, -29, (-5, 4, 7, 13)),
    ]
    at = begin
    for n, (beats, bass, above) in enumerate(chords):
        long = beats * BEAT
        inside, great = 3 <= n <= 4, n >= 5
        power = 0.55 + 0.05 * n
        weight = 0.2 if n >= 3 else 0.12
        low.add(strings(note(bass), long + 0.15, 0.04, 0.2, 900), at, weight * power)
        low.add(horn(note(bass), long + 0.05, 0.05, 0.2, 0.4 + 0.12 * n), at, weight * power * (0.35 if inside else 1))
        for s in above:
            if inside:
                wet.add(choir(note(s), long + 0.7, 0.35, 0.8), at, 0.15)
                wet.add(choir(note(s + 12), long + 0.7, 0.5, 0.8), at, 0.07)
                wet.add(strings(note(s + 12), long + 0.5, 0.3, 0.5, 3200), at, 0.04)
            else:
                wet.add(strings(note(s), long + 0.2, 0.08, 0.25, 2400 + 200 * n), at, 0.085 * power)
            if great:
                wet.add(horn(note(s - 12), long + 0.05, 0.05, 0.2, 1.1), at, 0.085)
                wet.add(choir(note(s + 12), long + 0.2, 0.15, 0.3), at, 0.07)
        # Bows in sixteenths.
        figure = [0, 7, 8, 7, 0, 5, 7, 1]
        for k in range(beats * 4):
            when = at + k * BEAT / 4
            accent = 1.0 if k % 4 == 0 else 0.6
            s = figure[k % 8]
            if n >= 3:
                s = [*above, above[1] + 12][k % (len(above) + 1)] % 12
            if inside:
                wet.add(chime(note(s + 24 + 12 * (k % 3 == 2)), 1.6), when, 0.03 * accent, 0.8 * np.sin(k * 1.9))
            else:
                wet.add(stab(note(s - 12), 0.22, 2600 + 220 * n), when, 0.2 * accent * power * 1.3)
                wet.add(stab(note(s), 0.2, 3000 + 220 * n), when, 0.13 * accent * power * 1.3)
                if n in (1, 2):
                    wet.add(stab(note(s + 12), 0.18, 4200), when, 0.05 * n * accent, 0.5 * (-1) ** k)
        at += long
    # Taiko: a pattern of eight sixteenths, with more players as the wave grows.
    total = round((stop - begin) / BEAT * 4)
    for k in range(total):
        when = begin + k * BEAT / 4
        beat = k / 4
        inside = 10 <= beat < 17
        great = beat >= 17
        big = k % 8 in (0, 3, 6)
        if inside:
            if k % 8 == 0:
                low.add(taiko(1.9, 0.9), when, 0.6)
            continue
        push = 0.7 + 0.3 * (beat / 10 if beat < 10 else (beat - 17) / 10)
        if big:
            low.add(taiko(1.25 if k % 8 else 1.8, 0.95), when, 0.6 * push)
        side = 0.45 * (-1) ** k
        dry.add(taiko(0.5, 0.75), when, (0.3 if k % 2 == 0 else 0.17) * push, side)
        if great:
            dry.add(taiko(0.72, 0.9), when, 0.32 * push, -side)
            dry.add(taiko(0.3, 0.9), when, 0.15 * push, side)
            if beat >= 25:
                # Thirty-seconds into the stop.
                more = 0.6 + 0.4 * (beat - 25) / 2
                low.add(taiko(1.2, 0.95), when, 0.5 * more)
                dry.add(taiko(0.6, 0.9), when + BEAT / 8, 0.36 * more, side)
                dry.add(taiko(0.3, 0.9), when + BEAT / 8, 0.2 * more, -side)
    # The tune, over the great wave: it only ever goes up.
    line = [(17, 2, 12), (19, 1, 15), (20, 1, 17), (21, 1, 20), (22, 1, 22), (23, 2, 24), (25, 1, 25), (26, 1.05, 28)]
    for beat, long, s in line:
        when = begin + beat * BEAT
        wet.add(strings(note(s), long * BEAT + 0.12, 0.05, 0.12, 5200), when, 0.24)
        wet.add(strings(note(s + 12), long * BEAT + 0.12, 0.05, 0.12, 6500), when, 0.13)
        wet.add(horn(note(s - 12), long * BEAT + 0.08, 0.04, 0.12, 1.5), when, 0.24)
    # Into the barrel and into the great wave.
    for when, power in ((28.8, 0.5), (33.0, 0.75)):
        low.add(boom(4.0, 0.8), when, power)
    for when, long in ((28.8, 1.2), (33.0, 1.5), (39.0, 2.4)):
        t = times(long)
        x = sweep(noise(long, 2, 0.4), 250 + 9000 * (t / long) ** 2.5) * ((t / long) ** 3.2)[:, None]
        dry.add(x, when - long, 0.26)


def surf(dry):
    """Water made of balls, as loud as the simulated sea is wild."""
    loud = np.zeros(int(END * RATE))
    t = times(END)
    for name, begin, finish in (("swell", 22.8, 28.8), ("great", 33.0, 39.0), ("calm", 46.8, 50.4)):
        speed = np.load(OUT / "bake" / f"{name}.noise.npy")[:, 0]
        here = (t >= begin) & (t < finish)
        level = np.interp(t[here], np.linspace(begin, finish, len(speed)), speed)
        if name == "calm":
            level *= np.interp(t[here], [46.8, 46.95, 50.4], [0.4, 1.9, 1.0])
        loud[here] = (level / 24) ** 0.7
    loud[(t >= 28.8) & (t < 33.0)] = 1.15
    after = t >= 50.4
    lap = 0.5 + 0.5 * np.sin(2 * np.pi * (t[after] - 50.4) / 4.1 + 1)
    loud[after] = (0.07 + 0.1 * lap**2) * np.interp(t[after], [50.4, 57.5, 61], [1, 0.8, 0])
    loud = gaussian_filter1d(loud, 0.04 * RATE)
    loud[(t >= FREEZE) & (t < RESUME)] = 0
    wash = noise(END, 2, 0.5)
    slow = gaussian_filter1d(rng.normal(size=(int(END * 100) + 1, 2)), 28, axis=0)
    slow = np.stack([np.interp(t * 100, np.arange(len(slow)), slow[:, c] / slow.std()) for c in (0, 1)], -1)
    shape = loud[:, None] * (1 + 0.35 * np.clip(slow, -2, 2))
    body = sweep(wash, 300 + 4200 * np.clip(loud, 0, 1.2) ** 1.2)
    # The barrel is a pipe.
    pipe = sum(band(wash, f * 0.94, f * 1.06, 1) for f in (92, 184, 277, 465)) * 1.6
    inside = gaussian_filter1d(((t >= 28.8) & (t < 33.0)).astype(float), 0.03 * RATE)[:, None]
    dry.x += (body * (1 - 0.55 * inside) + pipe * inside) * shape * 0.085
    dry.x += hail(4.5e4 * np.clip(loud, 0, 1.2) ** 1.5, 0.3) * np.clip(shape, 0, None) * 0.0032


def frozen(wet, before):
    """The stopped moment: what was sounding, held still, a bell, and a few plucked strings."""
    # The spectrum of the last instant, stretched over the whole pause.
    i = int(FREEZE * RATE)
    window = before[i - RATE // 3 : i]
    long = RESUME - FREEZE - 0.6
    n = int(long * RATE)
    sizes = np.abs(np.fft.rfft(window * np.hanning(len(window))[:, None], axis=0))
    f = np.fft.rfftfreq(n, 1 / RATE)
    own = np.fft.rfftfreq(len(window), 1 / RATE)
    shape = np.stack([np.interp(f, own, sizes[:, c]) for c in (0, 1)], -1)
    shape *= (np.clip(f / 500, 0, 1) ** 2 * np.clip(2400 / np.maximum(f, 1), 0, 1) ** 1.5)[:, None]
    held = np.fft.irfft(shape * np.exp(2j * np.pi * rng.random(shape.shape)), n, axis=0)
    held /= held.std()
    t = times(long)
    held *= np.interp(t, [0, 2.4, 5, long - 0.1, long], [0, 0.6, 1, 0.8, 0])[: len(held), None]
    wet.add(held, FREEZE + 0.9, 0.011)
    wet.add(rin(note(24)), 39.9, 0.3, 0.1)
    wet.add(rin(note(12), 7), 39.9, 0.16, -0.1)
    plucks = [(41.4, 7, 0, 0.5), (42.3, 8, 0, 0.42), (42.6, 7, 0, 0.4), (43.8, 0, 0, 0.5), (43.83, -12, 0, 0.35)]
    plucks += [(45.0, 13, -1, 0.42), (45.6, 12, 0, 0.34)]
    for at, s, bend, gain in plucks:
        wet.add(koto(note(s + 12), 3.4, bend), at, gain, rng.uniform(-0.3, 0.3))
    # Breathing in, before time goes on.
    t = times(1.1)
    x = sweep(noise(1.1, 2, 0.5), 200 + 3500 * (t / 1.1) ** 2) * ((t / 1.1) ** 3)[:, None]
    wet.add(x, RESUME - 1.1, 0.1)


def calm(wet, low):
    """The wave lies down, and everything settles on an open fifth."""
    low.add(boom(4.5, 1.2), RESUME, 0.5)
    for s, gain in ((-24, 0.16), (-12, 0.12), (-5, 0.1), (0, 0.08), (7, 0.05)):
        wet.add(strings(note(s), 5.2, 0.5, 2.4, 1500, (1.2, 0.4)), RESUME, gain)
        wet.add(choir(note(s + 12), 4.6, 0.8, 2.6), RESUME, gain * 0.45)


def pier(dry, wet, low):
    """The ball lands, and it all falls into place, in major at last."""
    land = Pier.LAND
    chords = [
        (0.0, 2.6, (-24, -12, -5, 4, 7, 14)),
        (2.4, 2.6, (-27, -15, -8, 2, 7, 11)),
        (4.8, 2.5, (-31, -19, -7, 2, 9, 16)),
        (7.2, 3.9, (-24, -12, -5, 4, 11, 14)),
    ]
    for n, (after, long, tones) in enumerate(chords):
        at = land + after
        power = (0.6, 0.8, 1.05, 1.15)[n]
        for k, s in enumerate(tones):
            soft = 0.12 if k < 2 else 0.075
            release = 3.0 if n == 3 else 0.9
            wet.add(strings(note(s), long + 0.4, 0.7 if n < 3 else 0.12, release, 1500 + 500 * n), at, soft * power)
            if k >= 2:
                wet.add(choir(note(s + 12), long + 0.4, 0.8 if n < 3 else 0.2, release), at, 0.05 * power)
    # Bells and strings climb with the rings on the water.
    climb = [0, 7, 14, 16, 19, 23, 26, 28]
    for k in range(48):
        at = land + 0.15 * k
        if at > land + 7.05:
            break
        chord = min(int((at - land) / 2.4), 2)
        s = climb[k % 8] + (0, -3, -7)[chord] + (12 if k >= 32 else 0)
        # Keep to D major.
        while s % 12 not in (0, 2, 4, 6, 7, 9, 11):
            s += 1
        fade = np.interp(k, [0, 8, 44], [0.25, 0.7, 1.0])
        wet.add(koto(note(s), 2.2, 0, 0.5), at, 0.085 * fade, 0.6 * np.sin(k * 0.8))
        if k % 2 == 0:
            wet.add(chime(note(s + 24), 2.5), at, 0.028 * fade, -0.7 * np.sin(k * 0.8))
    final = land + 7.2
    t = times(1.8)
    x = sweep(noise(1.8, 2, 0.45), 300 + 7000 * (t / 1.8) ** 2) * ((t / 1.8) ** 3)[:, None]
    dry.add(x, final - 1.8, 0.09)
    low.add(taiko(1.9, 0.8), final, 0.55)
    low.add(boom(3.6, 0.8), final, 0.3)
    wet.add(rin(note(24), 4), final, 0.2)
    wet.add(chime(note(36), 4), final, 0.09, 0.3)
    wet.add(chime(note(43), 4), final + 0.15, 0.06, -0.3)
    wet.add(chime(note(48), 4), final + 0.3, 0.05, 0.2)


def weigh(x):
    """Weighted for the ear, as loudness meters do."""
    import pyloudnorm

    for f in pyloudnorm.Meter(RATE)._filters.values():
        x = np.stack([f.apply_filter(x[:, c]) for c in (0, 1)], -1)
    return x


def ride(x, *levels):
    """Set how loud each stretch is: (begin, end, LUFS), with the fader moving in between."""
    power = (weigh(x) ** 2).sum(1)
    at, gains = [], []
    for begin, end, want in levels:
        here = power[int(begin * RATE) : int(end * RATE)]
        have = -0.691 + 10 * np.log10(here.mean() + 1e-12)
        edge = min(0.03, (end - begin) / 4)
        at += [begin + edge, end - edge]
        gains += [want - have] * 2
    return x * 10 ** (np.interp(times(END), at, gains) / 20)[:, None]


def mixed(dry, wet, low, room=0.42, long=3.2, warm=5200.0):
    """One part of the film with its echo, and less of what only a cinema could play."""
    x = dry.x + wet.x + low.x + room * hall(wet.x + 0.1 * dry.x, long, warm) + 0.14 * hall(low.x, 2.2, 2400, key=2)
    deep = band(x, high=80, order=1)
    return band(x - 0.82 * deep, low=32, order=2)


def glue(x, over=-13.0, ratio=1.5, attack=0.02, release=0.25):
    """A gentle compressor over the whole mix."""
    level = np.sqrt(signal.sosfilt(signal.butter(1, 12, fs=RATE, output="sos"), (x**2).mean(1)).clip(1e-9))
    db = 20 * np.log10(level + 1e-6)
    cut = np.maximum(db - over, 0) * (1 / ratio - 1)
    cut = -gaussian_filter1d(maximum_filter1d(-cut, int(attack * RATE)), release * RATE / 5)
    return x * 10 ** (cut / 20)[:, None]


def limit(x, ceiling=-1.3):
    """Look ahead and keep every peak, between samples too, under the ceiling."""
    top = 10 ** (ceiling / 20)
    peak = np.abs(signal.resample_poly(x, 4, 1, axis=0)).max(1).reshape(-1, 4).max(1)
    need = np.minimum(1, top / np.maximum(peak, 1e-9))
    reach = int(0.004 * RATE)
    need = -maximum_filter1d(-need, 2 * reach + 1)
    need = signal.oaconvolve(need, np.hanning(2 * reach + 1) / np.hanning(2 * reach + 1).sum(), "same")
    return x * np.minimum(need, 1)[:, None]


def loudness(x):
    import pyloudnorm

    return pyloudnorm.Meter(RATE).integrated_loudness(x)


def compose():
    t = times(END)

    def part(play, *levels, **room):
        buses = Bus(), Bus(), Bus()
        play(*buses)
        return ride(mixed(*buses, **room), *levels)

    def touch(at):
        dry, wet = Bus(), Bus()
        bounces(dry, at, 0.62)
        bounces(wet, at, 0.62)
        return dry.x + 0.22 * hall(wet.x, 1.6)

    steps = [FIRST_STEP + STEP * s for s in range(7)]
    before = touch(BOUNCES[0][0])
    before += part(
        count,
        *((a, a + STEP, level) for a, level in zip(steps, (-21.5, -19.5, -17.5, -15.5, -13.5, -11.5))),
        (steps[-1], steps[-1] + 0.8, -9),
    )
    before += part(lift, (11.0, 13.4, -17), (13.8, 14.9, -31))
    before += part(
        fall, (15.3, 16.15, -17), (16.2, 16.7, -7), (17.0, 17.4, -12), (17.64, 18.1, -8), (18.5, 19.15, -12.5),
        (19.25, 19.8, -27), (20.13, 20.6, -9.5), (21.0, 21.4, -14), (21.9, 22.4, -9.5)
    )  # fmt: skip
    before += part(
        sea, (22.8, 25.2, -17.5), (25.2, 27.0, -16), (27.0, 28.7, -14), (28.9, 30.6, -15.5), (31.2, 32.6, -15),
        (33.0, 35.4, -11.5), (35.4, 37.2, -10.5), (37.8, 38.9, -8.5)
    )  # fmt: skip
    water = Bus()
    surf(water)
    before += ride(water.x, (23, 28.7, -24), (29.0, 32.8, -19), (33.2, 38.8, -20))
    # The lift ends in a hush, so the echo of the count has to be gone by then.
    hush = curve((0, 1), (13.5, 1), (14.0, 0.6), (14.97, 0.45), (15.0, 1), (END, 1))
    # The flood goes over the camera, and it all sounds as if under water.
    under = curve((21.95, 18000), (22.35, 420), (22.75, 260), (22.8, 18000))
    here = slice(int(21.5 * RATE), int(22.8 * RATE))
    before *= hush[:, None]
    before[here] = sweep(before[here], under[here]) * curve((22.7, 1), (22.8, 0.1))[here, None]
    # Everything up to the stop, which cuts even the echoes, and everything after it.
    before *= np.clip((FREEZE - t) / 0.006, 0, 1)[:, None]
    after = part(
        lambda dry, wet, low: frozen(wet, before), (39.9, 41.3, -23), (41.4, 43.7, -23.5), (43.8, 46.0, -22.5),
        room=0.75, long=4.5, warm=7000,
    )  # fmt: skip
    after += part(lambda dry, wet, low: calm(wet, low), (46.8, 47.4, -12.5), (48.0, 49.0, -20), (50.0, 51.2, -27))
    after += part(
        pier, (51.3, 53.0, -24.5), (53.7, 55.5, -20.5), (56.1, 58.0, -17), (58.5, 59.5, -13.5), (60.0, 61.0, -18),
        room=0.6, long=4.0,
    )  # fmt: skip
    last = Bus()
    last.add(tock(0.7), HOPS[1], 0.3)
    last.add(tock(0.4), HOPS[2], 0.16)
    after += touch(Pier.LAND) + last.x + 0.22 * hall(last.x, 1.6)
    awake = (t >= RESUME)[:, None]
    after += ride(water.x * awake, (46.85, 47.5, -13), (48.5, 49.5, -22), (50.8, 57, -34), (59, 60, -40))
    mix = glue(before + after)
    mix *= np.clip((END - t) / 1.1, 0, 1)[:, None] ** 1.5
    for _ in range(4):
        mix = limit(mix * 10 ** ((-14 - loudness(mix)) / 20))
    return mix


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=OUT / "score.wav")
    args = parser.parse_args()
    args.out.parent.mkdir(exist_ok=True)
    mix = compose()
    soundfile.write(args.out, mix, RATE, subtype="PCM_24")
    peak = np.abs(signal.resample_poly(mix, 4, 1, axis=0)).max()
    print(f"{args.out.name}: {loudness(mix):.1f} LUFS, true peak {20 * np.log10(peak):.1f} dB")


if __name__ == "__main__":
    main()
