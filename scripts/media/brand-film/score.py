"""An original stereo score and Foley for the SSH film, timed in seconds at 120 BPM."""

from math import pi

import numpy as np
from scipy import signal
from scipy.io import wavfile

RATE = 48000
TAU = 2 * pi


def seconds(length):
    return np.arange(round(length * RATE)) / RATE


def hz(midi):
    return 440 * 2 ** ((midi - 69) / 12)


def gate(t, attack, release):
    return np.minimum(t / attack, 1) * np.minimum((t[-1] - t) / release, 1)


class Mixer:
    def __init__(self, duration):
        self.rng = np.random.default_rng(269)
        self.dry = np.zeros((duration * RATE, 2))
        self.room = np.zeros_like(self.dry)

    def place(self, start, x, level, pan=0, send=0.24):
        i = round(start * RATE)
        end = min(i + len(x), len(self.dry))
        angle = (pan + 1) * pi / 4
        stereo = level * np.column_stack((x * np.cos(angle), x * np.sin(angle)))
        self.dry[i:end] += stereo[: end - i]
        self.room[i:end] += stereo[: end - i] * send

    def noise(self, t, low, high):
        sos = signal.butter(2, (low, high), "bandpass", fs=RATE, output="sos")
        raw = signal.sosfilt(sos, self.rng.normal(size=len(t)))
        return raw / raw.std()

    def kick(self, at, volume=1, tail=0.46):
        t = seconds(tail)
        phase = TAU * (46.25 * t + 1.78 * (1 - np.exp(-60 * t)) + 0.67 * (1 - np.exp(-380 * t)))
        cone = np.tanh(1.47 * np.sin(phase) + 0.34 * np.sin(2 * phase))
        thud = cone * np.exp(-t * 3.56 / tail) + 0.115 * self.noise(t, 470, 7900) * np.exp(-t * 183)
        self.place(at, thud * gate(t, 0.0007, 0.035), 0.91 * volume, send=0.066)

    def bass(self, at, note, duration, volume=1):
        t = seconds(duration)
        a = TAU * hz(note) * t
        x = np.sin(a) + 0.36 * np.sin(a * 2) + 0.135 * np.sin(a * 3 + 0.23) + 0.047 * np.sin(5 * a)
        x = np.tanh(x * 1.53) * (0.52 + 0.48 * np.exp(-7 * t))
        self.place(at, x * gate(t, 0.022, min(0.14, duration * 0.37)), volume * 0.66, send=0.03)

    def chord(self, at, notes, duration, volume, attack=0.45):
        t = seconds(duration)
        for i, note in enumerate(notes):
            for side in [-1, 1]:
                a = TAU * (hz(note) * (1 + side * 0.0019) * t + 0.036 * np.sin(TAU * 0.72 * t + i))
                k = 0.52 + 0.42 * np.sin(5 * t + 0.83 * i + 0.5 * side)
                x = np.sin(a) + k * (0.42 * np.sin(2 * a) + 0.225 * np.sin(a * 3) + 0.09 * np.sin(4 * a))
                env = gate(t, attack, min(duration * 0.48, 0.91)) ** 1.2
                self.place(at, x * env, 0.071 * volume, side * (0.45 + 0.12 * (i % 4)), 0.6)

    def bell(self, at, note, volume, pan=0, length=1.5):
        t = seconds(length)
        phase = TAU * hz(note) * t
        x = np.sin(phase + 0.86 * np.sin(phase * 2.003) * np.exp(-27 * t))
        x += 0.26 * np.sin(2.001 * phase) * np.exp(-4 * t)
        x += 0.16 * np.sin(3.98 * phase) * np.exp(-9 * t)
        x += 0.09 * np.sin(5.05 * phase) * np.exp(-26 * t)
        x *= np.exp(-4.7 * t / length) * gate(t, 0.003, 0.084)
        self.place(at, x, 0.33 * volume, pan, 0.62)
        for i, delay in enumerate([0.1875, 0.375, 0.75]):
            self.place(at + delay, x, 0.056 * volume * 0.6**i, (-1) ** (i + 1) * 0.68, 0.42)

    def tap(self, at, level, pan=0, pitch=1):
        t = seconds(0.115)
        for offset, gain, transpose in [(0, 1, 1), (0.045, 0.32, 1.48)]:
            a = TAU * (pitch * transpose * 394) * t
            snap = self.noise(t, 1300, 6160) * np.exp(-t * 279)
            wood = np.sin(a) + 0.62 * np.sin(2.5 * a) + 0.37 * np.sin(4.31 * a)
            key = 0.56 * wood * np.exp(-t * 147) + 1.12 * snap + 0.43 * self.noise(t, 430, 2100) * np.exp(-t * 97)
            self.place(at + offset, key * gate(t, 0.0005, 0.008), level * gain * 0.30, pan, 0.17)

    def brush(self, at, level, pan, tail=0.085, clap=False):
        t = seconds(tail)
        x = self.noise(t, 510 if clap else 6200, 11800)
        env = np.exp(-6 * t / tail)
        if clap:
            x += 0.48 * self.noise(t, 900, 2600)
            env *= 1.0 + 0.62 * np.cos(2 * pi * 76 * t) * np.exp(-42 * t)
        self.place(at, x * env * gate(t, 0.0007, 0.013), level * 0.16, pan, 0.32)

    def pass_by(self, hit, before, after, volume, direction=1):
        t = seconds(before + after)
        v = t - before
        env = np.exp(np.where(v < 0, 4 * v / before, -4 * v / after)) * gate(t, 0.035, 0.08)
        pan = direction * 0.93 * np.tanh(4 * v / (before + after))
        pitch = self.rng.uniform(0.53, 1.54)
        wind = self.noise(t, 58 * pitch, 340 * pitch)
        air = self.noise(t, 650 * pitch, 6450 * pitch)
        rush = wind * 0.72 + air * (0.1 + 0.21 * env)
        tone = np.sin(TAU * pitch * (148 * t - 95 * np.logaddexp(0, 13 * v) / 13))
        self.place(hit - before, (rush + 0.59 * tone) * env, 0.245 * volume, pan, 0.47)

    def finish(self, path):
        t = seconds(2.45)
        for i in range(2):
            ir = self.noise(t, 240, 7100) * np.exp(-3.48 * t) * gate(t, 0.042, 0.09)
            ir[: round(0.021 * RATE)] = 0
            ir *= 0.78 / np.linalg.norm(ir)
            self.dry[:, i] += signal.fftconvolve(self.room[:, i], ir)[: len(self.dry)]
        highpass = signal.butter(2, 29, "highpass", fs=RATE, output="sos")
        dry = signal.sosfilt(highpass, self.dry, axis=0)
        wave = 0.94 * np.tanh(1.23 * dry)
        wave[-RATE:] *= np.linspace(1, 0, RATE)[:, None] ** 1.8
        wavfile.write(path, RATE, np.round(wave * 32767).astype("<i2"))


def compose(path, duration):
    m = Mixer(duration)
    m.chord(0, [42, 49, 56, 61], 2.86, 0.71, 1.63)
    m.bass(0, 30, 1.36, 0.78)
    m.kick(0.075, 0.81, 0.94)
    m.pass_by(0.85, 0.78, 0.5, 0.38)
    m.bell(0.51, 73, 0.35, -0.44, 2.01)
    m.pass_by(1.49, 0.25, 0.41, 0.59, -1)
    m.kick(1.5, 0.9, 0.74)
    for i in range(3):
        m.tap(1.51 + i * 0.058, 0.78 - i * 0.13, 0.57 - i * 0.53, 0.73 + 0.25 * i)
    m.bass(1.66, 30, 0.76, 0.62)
    m.pass_by(2.56, 0.8, 0.87, 1.05)
    m.kick(2.5, 0.92, 1.09)
    m.chord(2.51, [45, 52, 56, 61, 66], 2.72, 1.02)
    m.bass(2.64, 33, 2.3, 0.86)
    for i, n in enumerate([73, 76, 81]):
        m.bell(2.875 + 0.25 * i, n, 0.77 - 0.08 * i, 0.38 * (i - 1), 2.58)
    m.pass_by(5.22, 0.58, 0.35, 0.49, -1)
    m.kick(5.25, 1.08, 0.51)
    m.tap(5.27, 0.85, 0, 1.2)
    m.bass(5.37, 30, 0.43, 0.74)
    for i in range(11):
        m.tap(
            5.938 + 0.043 * i + m.rng.uniform(-0.009, 0.009),
            m.rng.uniform(0.46, 0.87),
            -0.54 + 0.102 * i,
            m.rng.uniform(0.82, 1.3),
        )
    m.bass(6.38, 42, 0.23, 0.53)
    m.pass_by(6.98, 0.49, 0.72, 1.03, 1)

    # The host carousel and the fibres share a syncopated ostinato.
    for start, root in [(7, 30), (12, 35)]:
        for dt, level in [(0, 0.96), (0.75, 0.76), (1.25, 0.57), (1.5, 0.84), (2.0, 1.0), (2.75, 0.78)]:
            m.kick(start + dt, level, 0.37)
        for dt, n, tail in [
            (0.084, 0, 0.53),
            (0.78, 12, 0.27),
            (1.29, 0, 0.19),
            (1.58, 0, 0.28),
            (2.09, 3, 0.52),
            (2.84, 3, 0.4),
        ]:
            m.bass(start + dt, root + n, tail, 0.79)
        for i in range(12):
            m.brush(start + 0.181 + 0.25 * i, 0.59 if i % 2 else 0.36, 0.38 * (-1) ** i, 0.09 if i % 4 else 0.19)
        for i in [0.5, 1.5, 2.5]:
            m.brush(start + i, 0.71, 0.05, 0.22, True)
    m.chord(7, [49, 56, 57, 64], 3.31, 0.72, 0.19)
    for i, n in enumerate([66, 73, 76, 81, 80, 73, 69, 76, 78]):
        m.bell(7.125 + i * 0.3125, n, 0.52 if i % 2 else 0.74, 0.55 * np.sin(2 * i), 0.7)
    m.pass_by(8.63, 0.49, 0.49, 0.29, -1)
    m.tap(9.48, 0.97, 0, 0.73)
    m.pass_by(10.48, 0.43, 0.64, 0.84)
    m.kick(10.51, 0.74, 0.62)
    m.chord(10.15, [49, 56, 59, 66], 1.54, 0.73, 0.64)
    m.tap(11.62, 1.94, -0.07, 0.42)
    m.kick(11.65, 1.19, 0.33)
    m.tap(11.82, 0.94, 0.15, 0.85)
    m.pass_by(12.015, 0.29, 1.41, 1.2, -1)

    m.chord(12, [47, 54, 57, 61, 66], 2.24, 0.88, 0.13)
    m.chord(13.93, [50, 57, 61, 64, 69], 1.72, 0.93, 0.14)
    for i, n in enumerate([71, 78, 81, 85, 78, 81, 73, 78, 81, 76, 81, 88, 86, 81]):
        m.bell(12 + i * 0.21875, n, 0.45 if i % 3 else 0.67, 0.72 * np.sin(1.85 * i), 0.86)
    m.pass_by(13.47, 0.36, 0.52, 0.51)
    m.pass_by(15.42, 1.04, 0.4, 1.13, -1)
    m.kick(15.5, 0.94, 0.48)
    for i in range(10):
        m.tap(
            15.57 + 0.093 * i + m.rng.uniform(0, 0.073),
            0.46 - 0.022 * i,
            0.54 - 0.079 * i,
            m.rng.uniform(1.02, 2.08),
        )
    m.bass(15.56, 30, 1, 0.77)
    m.bell(17.0, 81, 0.80, -0.14, 1.44)
    m.bell(17.125, 88, 0.57, 0.16, 1.38)
    m.kick(17.0, 0.83, 0.65)
    m.pass_by(18.48, 0.85, 1.38, 1.12)
    m.chord(17.65, [45, 52, 59, 64], 2.84, 0.99, 1.05)
    m.kick(18.5, 0.92, 0.98)
    m.bass(18.59, 33, 1.82, 0.92)
    m.chord(20.34, [50, 57, 61, 64, 69], 2.45, 1.14, 0.46)
    m.kick(20.5, 0.8, 0.82)
    m.bass(20.61, 38, 1.7, 0.85)
    for i in range(29):
        n = [69, 76, 81, 85, 88, 92, 97][i % 7]
        m.bell(18.52 + i * 0.115, n, 0.18 + 0.23 * (i % 4 == 0), np.sin(i * 2.35) * 0.77, 1.31)
    m.pass_by(21.37, 0.92, 0.62, 0.68, -1)
    m.pass_by(22.48, 0.56, 0.69, 0.24)
    m.kick(22.5, 0.73, 0.79)
    m.chord(22.49, [45, 52, 56, 61, 66], 3.11, 0.73, 0.19)
    m.bass(22.61, 33, 1.84, 0.69)
    for i, n in enumerate([73, 76, 81]):
        m.bell(22.5 + 0.25 * i, n, 0.79 - 0.069 * i, 0.31 * (i - 1), 2.71)
    m.finish(path)
