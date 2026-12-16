"""Additional sound cues for the camera moves and pier lights."""

import numpy as np
from scipy.io import wavfile
from scipy.signal import butter, sosfilt

from score import RATE, score


def soundtrack(path, seconds, keys):
    score(path, seconds, keys)
    _, original = wavfile.read(path)
    mix = original.astype(np.float64) / 32768
    rng = np.random.default_rng(22)

    def layer(at, sound, pan=0):
        start = round(at * RATE)
        stereo = np.column_stack((np.sqrt(1 - pan), np.sqrt(1 + pan)))
        mix[start : start + len(sound)] += sound[:, None] * stereo

    # Follow the rotating beam across the stereo field.
    t = np.arange(-RATE, RATE) / RATE
    air = butter(2, (140, 1650), btype="bandpass", fs=RATE, output="sos")
    for center in (10.23, 16.65):
        wind = sosfilt(air, rng.normal(size=len(t)))
        sweep = np.exp(-(t**2) * 8) * np.cos(t * np.pi / 2)
        layer(center - 1, wind * sweep * 0.16, 0.82 * np.tanh(3.8 * t))

    t = np.arange(3 * RATE) / RATE
    for start, midi in [(2.5, 38), (8, 35), (13, 38), (18, 31), (21, 38)]:
        f = 440 * 2 ** ((midi - 69) / 12)
        phase = 2 * np.pi * f * t + 3.2 * (1 - np.exp(-t * 18))
        body = np.sin(phase) + 0.31 * np.sin(2 * phase)
        envelope = (1 - np.exp(-t * 35)) * np.exp(-t * 2.1)
        layer(start, body * envelope * 0.115)

    # The two rows switch on in pairs, one pair every 180 ms.
    for i, midi in enumerate((74, 81, 86, 88, 90, 93, 98, 100)):
        phase = 2 * np.pi * 440 * 2 ** ((midi - 69) / 12) * t
        chime = np.sin(phase) + 0.23 * np.sin(2.71 * phase) * np.exp(-t * 15)
        envelope = (1 - np.exp(-t * 125)) * np.exp(-t * 3.6)
        layer(13.53 + 0.18 * i, chime * envelope * 0.032, (-1) ** i * 0.44)

    mix *= 0.84 / np.abs(mix).max()
    wavfile.write(path, RATE, (mix * 32767).astype(np.int16))
