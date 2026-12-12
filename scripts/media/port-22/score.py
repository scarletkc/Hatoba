"""Port 22. Stereo orchestra, hydrophone calls, breaking waves and mechanical effects."""

import numpy as np
from scipy import signal
from scipy.io import wavfile

RATE = 48000
TAU = np.pi * 2


def hz(note):
    return 440 * 2 ** ((note - 69) / 12)


def clock(length):
    return np.arange(round(length * RATE)) / RATE


def taper(t, rise, fall):
    return np.minimum(1, t / rise) * np.minimum(1, (t[-1] - t) / fall)


class Score:
    def __init__(self, duration):
        self.out = np.zeros((round(RATE * duration), 2))
        self.send = np.zeros_like(self.out)
        self.rng = np.random.default_rng(22)

    def air(self, t, low, high):
        band = signal.butter(2, [low, high], fs=RATE, btype="bandpass", output="sos")
        x = signal.sosfilt(band, self.rng.normal(size=len(t)))
        return x / np.std(x)

    def play(self, start, x, level, pan=0, room=0.23):
        i = round(start * RATE)
        count = min(len(x), len(self.out) - i)
        if count <= 0:
            return
        phase = np.pi * (0.25 + 0.25 * pan)
        stereo = np.column_stack((x * np.cos(phase), x * np.sin(phase)))[:count] * level
        self.out[i : i + count] += stereo
        self.send[i : i + count] += stereo * room

    def surf(self, start, length, level, impact=0.4):
        t = clock(length)
        for side in [-1, 1]:
            lapping = np.sin(t * 3.11 + side * 0.74) + np.sin(t * 2.3 - 0.8 * side)
            spray = self.air(t, 2500, 8900) * (0.19 + 0.042 * lapping)
            wind = self.air(t, 110, 1440) * (0.54 + 0.18 * lapping)
            surf = self.air(t, 36, 129) * (0.88 + 0.14 * lapping)
            env = taper(t, impact, length - impact) ** 1.31
            self.play(start, (spray + wind + surf) * env, level * 0.23, side * 0.78, 0.32)

    def surge(self, end, length, level, sign=1):
        t = clock(length + 0.67)
        u = t - length
        env = np.exp(-abs(u) * np.where(u < 0, 3.91 / length, 8)) * taper(t, 0.035, 0.11)
        foosh = self.air(t, 66, 590) + (0.11 + env * 0.16) * self.air(t, 710, 7600)
        tone = np.sin(TAU * (163 * t - 21 * np.logaddexp(0, 5 * u)))
        self.play(end - length, (foosh + 0.72 * tone) * env, 0.23 * level, sign * 0.88 * np.tanh(4 * u), 0.55)

    def impact(self, start, note, level, length=1.75):
        t = clock(length)
        phase = TAU * (hz(note) * t + 2.2 * (1 - np.exp(-38 * t)) + 0.9 * (1 - np.exp(-202 * t)))
        cone = np.sin(phase) + 0.46 * np.sin(phase * 2) + 0.22 * np.sin(phase * 3)
        ring = self.air(t, 62, 186) * 0.32 * np.exp(-4.7 * t) + self.air(t, 130, 2840) * 0.29 * np.exp(
            -43 * t
        )
        sound = np.tanh(cone * 1.7) * np.exp(-4.26 * t / length) + ring
        self.play(start, sound * taper(t, 0.002, 0.087), level * 0.91, room=0.19)

    def keys(self, start, pitch, level, pan=0):
        t = clock(0.21)
        for delay, factor in [(0, 1), (0.073, 0.38)]:
            noise = self.air(t, 900, 6100) * np.exp(-208 * t)
            wood = self.air(t, 230, 980) * np.exp(-79 * t)
            a = TAU * t * pitch
            switch = np.sin(a) + 0.52 * np.sin(2.46 * a) + 0.63 * np.sin(3.14 * a)
            click = noise + 0.64 * wood + 0.85 * switch * np.exp(-69 * t)
            self.play(start + delay, click * taper(t, 0.0007, 0.04), level * factor, pan, 0.29)

    def horn(self, start, note, length, volume):
        t = clock(length)
        for side in (1, -1):
            phase = TAU * (
                hz(note) * (1 + side * 0.0022) * t - 0.046 * np.sin(6 * t) + 0.62 * (1 - np.exp(-4 * t))
            )
            metal = 0.26 * np.sin(phase * 2.005) + 0.31 * np.sin(phase * 3.97) + 0.19 * np.sin(phase * 5.98)
            a = phase + metal * (0.81 + 0.1 * np.sin(t * 11)) + 0.023 * self.air(t, 85, 750)
            x = np.sin(a) + 0.48 * np.sin(2 * a) + 0.27 * np.sin(3 * a) + 0.17 * np.sin(4 * a)
            x = np.tanh(x * (1 + 0.35 * np.cos(t * 3.1)))
            env = taper(t, 0.16, length * 0.64)
            self.play(start, x * env, 0.328 * volume, 0.49 * side, 0.48)

    def strings(self, start, notes, length, level, attack):
        t = clock(length)
        for j, note in enumerate(notes):
            for side in (-1, 1):
                d = self.rng.uniform(0, TAU)
                pitch = hz(note) * (1 + side * self.rng.uniform(0.0009, 0.0027))
                a = TAU * (pitch * t + 0.024 * np.sin(28 * t + d) + 0.013 * np.sin(19 * t - 0.6 * d))
                growth = taper(t, attack, min(1.21, length * 0.52))
                core = np.sin(a) * 0.79 + 0.4 * np.sin(2 * a) + 0.23 * np.sin(3 * a)
                sheen = (
                    0.17 * np.sin(4 * a) + 0.12 * np.sin(5 * a) + 0.095 * np.sin(6 * a) + 0.07 * np.sin(7 * a)
                )
                x = (core + growth * sheen) * (0.86 + 0.14 * np.cos(t * 4 + d))
                self.play(start, x * growth, 0.082 * level, side * (0.42 + 0.12 * (j % 4)), 0.81)

    def felt(self, start, note, level, length=3, pan=0):
        t = clock(length)
        phase = TAU * hz(note) * t
        sound = np.sin(phase) + 0.38 * np.sin(2.001 * phase) * np.exp(-1.1 * t)
        sound += 0.19 * np.sin(3.004 * phase) * np.exp(-2.4 * t) + 0.105 * np.sin(4.013 * phase) * np.exp(
            -4 * t
        )
        attack = 0.08 * self.air(t, 440, 2600) * np.exp(-46 * t)
        x = (sound + attack) * np.exp(-4.1 * t / length) * taper(t, 0.004, 0.17)
        self.play(start, x, 0.32 * level, pan, 0.75)
        self.play(start + 0.376, x, 0.042 * level, -pan, 0.82)

    def song(self, start, length, level, scale):
        t = clock(length)
        f = np.interp(t / length, [0, 0.22, 0.4, 0.57, 0.77, 1], [157, 232, 241, 219, 130, 108]) * scale
        a = TAU * np.cumsum(f + 2 * np.sin(27 * t) + 0.8 * self.air(t, 7, 41)) / RATE
        tone = np.sin(a) + 0.34 * np.sin(a * 2.01) + 0.19 * np.sin(3 * a + 0.23 * np.sin(t * 13))
        env = np.sin(np.pi * t / length) ** 1.64
        self.play(start, tone * env, 0.266 * level, 0.37 * np.sin(t * 3.4), 1.05)

    def write(self, path):
        t = clock(3.7)
        for i in [0, 1]:
            room = self.air(t, 156, 5400) * np.exp(-2.06 * t) * taper(t, 0.078, 0.15)
            room[:1180] = 0
            room *= 0.88 / np.linalg.norm(room)
            self.out[:, i] += signal.fftconvolve(self.send[:, i], room)[: len(self.out)]
        sound = signal.sosfilt(signal.butter(2, 30, "highpass", fs=RATE, output="sos"), self.out, axis=0)
        sound = 0.94 * np.tanh(sound * 0.84)
        sound[-RATE:] *= np.linspace(1, 0, RATE)[:, None] ** 1.8
        wavfile.write(path, RATE, np.round(sound * 32767).astype("<i2"))


def compose(path):
    mix = Score(28)
    mix.surf(0, 4.5, 0.36, 1.12)
    mix.horn(0, 30, 3.36, 0.53)
    mix.strings(0.23, [49, 56, 57, 64], 3.43, 0.56, 1.65)
    mix.felt(0.03, 73, 0.57, 3.25, 0.15)
    for i, t in enumerate([0.966, 1.13, 1.28, 1.394, 1.5, 1.62, 1.75, 1.882, 2.048]):
        mix.keys(t, 365 + 51 * np.sin(i * 3.84), 0.19 + 0.074 * np.sin(i * 2.2), -0.38 + 0.093 * i)
    mix.felt(2.125, 76, 0.48, 1.64, -0.18)
    mix.surge(3.5, 0.69, 0.88)
    mix.impact(3.5, 30, 1.04)
    mix.keys(3.52, 121, 0.52)
    mix.horn(3.52, 42, 2.24, 0.89)
    mix.strings(3.56, [49, 56, 61, 68], 2.44, 0.74, 1.24)
    mix.surge(5.24, 0.73, 0.56, -1)
    mix.impact(5.25, 26, 0.84)
    mix.horn(5.48, 38, 2.63, 0.92)
    mix.strings(5.31, [45, 54, 61, 64], 2.75, 0.86, 1.34)
    for i in range(9):
        mix.keys(5.96 + 0.179 * i, 135 - 3 * i, 0.2 - 0.015 * i, 0.23 * (-1) ** i)
    mix.surf(5.35, 2.98, 0.73, 1.98)
    mix.surge(7.96, 1.49, 1.25)
    mix.strings(7.86, [47, 54, 57, 61, 66], 3.76, 0.88, 0.43)
    for i in range(7):
        mix.impact(8 + 0.5 * i, [35, 35, 35, 35, 30, 30, 30][i], 0.78 if i % 2 == 0 else 0.54, 0.39)
    for i in range(28):
        n = [59, 66, 73, 71, 69, 78, 76, 73][i % 8]
        mix.felt(8 + i * 0.125, n, 0.29 + 0.08 * np.cos(i * 1.65), 0.39, 0.67 * np.sin(i * 0.74))
    mix.surge(9.78, 0.79, 0.6, -1)
    mix.surge(11.4, 1.14, 1.04)
    mix.impact(11.5, 30, 0.79, 1.28)
    mix.song(11.38, 2.82, 1.06, 1.15)
    mix.felt(12.4, 85, 0.24, 2, 0.31)
    mix.surf(13.68, 4.71, 0.59, 1.09)
    mix.surge(14.04, 0.69, 0.76, -1)
    mix.impact(14, 26, 0.79, 1.95)
    mix.horn(14, 38, 3.27, 0.91)
    mix.strings(13.46, [50, 57, 61, 64, 69, 78], 3.75, 1.29, 0.86)
    mix.strings(15.94, [45, 52, 57, 61, 66, 76], 3.27, 1.22, 0.94)
    mix.horn(16.38, 33, 2.72, 0.8)
    mix.surf(17.52, 4.66, 0.71, 1.36)
    mix.strings(18.22, [47, 54, 57, 61, 66, 73], 3.38, 1.03, 0.61)
    mix.horn(18.44, 35, 2.66, 0.7)
    mix.impact(18.23, 35, 0.72, 1.32)
    for i, n in enumerate([78, 81, 85, 88, 85, 81, 76]):
        mix.felt(14.26 + 0.75 * i, n, 0.59 if i % 3 == 0 else 0.38, 2.62, 0.45 * np.sin(i))
    mix.song(17.88, 3.56, 0.53, 0.78)
    mix.impact(20.46, 28, 0.99, 1.54)
    mix.surf(20.02, 4.75, 0.78, 0.54)
    mix.surge(21.5, 0.72, 0.66)
    mix.horn(21.55, 30, 3.06, 0.7)
    mix.strings(21.4, [42, 49, 57, 64, 68], 3.32, 0.93, 1.26)
    mix.surge(23.27, 1.21, 0.6, -1)
    mix.strings(23.94, [45, 52, 56, 61, 66], 3.85, 0.71, 0.77)
    mix.impact(24.6, 33, 0.67, 1.5)
    for i, n in enumerate([73, 76, 81]):
        mix.felt(24.56 + i * 0.375, n, 0.84 - 0.04 * i, 2.81, 0.2 * (i - 1))
    mix.write(path)
