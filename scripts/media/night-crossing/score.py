"""Original stereo score, surf, and keyboard sounds for Night Crossing."""

import numpy as np
from scipy import signal
from scipy.io import wavfile

RATE = 48000


def score(path, seconds, keys):
    rng = np.random.default_rng(1024)
    mix = np.zeros((seconds * RATE, 2))

    def clock(length):
        return np.arange(int(RATE * length)) / RATE

    def place(start, sound, pan):
        offset = round(start * RATE)
        dest = mix[offset : offset + len(sound)]
        dest += sound[: len(dest), None] * np.sqrt([1 - pan, 1 + pan])

    def noise(t, lo, hi):
        band = signal.butter(2, [lo, hi], fs=RATE, btype="bandpass", output="sos")
        return signal.sosfilt(band, rng.normal(size=len(t)))

    def note(start, midi, volume, pan, pad=False):
        t = clock(6 if pad else 4)
        phase = t * 2 * np.pi * 440 * 2 ** ((midi - 69) / 12)
        if pad:
            tone = sum(np.sin(phase * r) for r in [0.997, 1, 1.004]) / 3
            envelope = np.sin(t * np.pi / 6) ** 2
        else:
            tone = sum(
                np.sin(phase * r) * a * np.exp(-t * r)
                for r, a in [(1, 1), (2.001, 0.33), (3.008, 0.14), (5.04, 0.058)]
            )
            envelope = (1 - np.exp(-t * 180)) * np.minimum(1, (4 - t) * 4)
        place(start, volume * tone * envelope, pan)

    for i, chord in enumerate(
        [
            (38, 57, 64, 66),
            (33, 52, 59, 61),
            (35, 54, 62, 69),
            (31, 50, 57, 59),
            (38, 57, 61, 66),
            (33, 52, 59, 64),
            (31, 50, 59, 66),
            (38, 57, 64, 66),
        ]
    ):
        for j, pitch in enumerate(chord):
            note(
                0.45 + 2.64 * i,
                pitch,
                0.17 if j == 0 else 0.085,
                [0, -0.5, 0.45, 0.22][j],
                True,
            )

    for start, melody in [
        (2.5, [62, 69, 76, 78]),
        (5.25, [73, 69, 64]),
        (8, [59, 66, 69, 74, 78, 81]),
        (10.5, [79, 74, 71, 69]),
        (13, [54, 62, 69, 76]),
        (15, [74, 76, 78, 81, 86, 81, 78]),
        (18, [67, 71, 78]),
        (21, [50, 57, 64, 66, 74]),
    ]:
        for i, pitch in enumerate(melody):
            gap = 0.1 if start == 21 else 0.32 if start == 15 else 0.41
            note(
                start + i * gap,
                pitch,
                0.19 if i == 0 else 0.125,
                0.42 * np.sin(i * 4 + start),
            )

    for i, start in enumerate([*keys, 2.44, 18]):
        t = clock(0.13)
        click = noise(t, 420, 6600) * np.exp(-t * 110) + 0.26 * np.sin(
            t * (980 + 67 * i)
        ) * np.exp(-t * 68)
        place(start, click * (0.63 if start == 2.44 else 0.34), rng.uniform(-0.3, 0.3))

    # Different early reflections in each ear keep the plucked notes distinct.
    for ear in range(2):
        t = clock(2.8)
        impulse = noise(t, 190, 5200) * np.exp(-t * 2.3) * (t > 0.029)
        impulse *= 0.42 / np.linalg.norm(impulse)
        mix[:, ear] += signal.fftconvolve(mix[:, ear], impulse)[: len(mix)]
        t = clock(seconds)
        swell = 0.5 + 0.38 * np.sin(t * 1.51 + ear * 0.52) + 0.12 * np.sin(t * 3.4)
        surf = noise(t, 90, 520) * 0.23 + noise(t, 650, 4300) * 0.044
        mix[:, ear] += surf * swell * np.clip((t - 1.8) / 2, 0, 1)
    mix *= np.clip((seconds - t[:, None]) / 2, 0, 1)
    mix *= 0.87 / np.max(np.abs(mix))
    wavfile.write(path, RATE, (mix * 32767).astype(np.int16))
