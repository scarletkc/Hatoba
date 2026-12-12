"""A 14-bar score in D major. Only the UI cues follow the pointer, off the beat."""
from pathlib import Path

import numpy as np
from scipy.io import wavfile

from promo import sfx

SR = sfx.SR
BEAT = 0.5
# Each chord has a bass note, an electric piano voicing and a marimba phrase.
CHORDS = [
    (31, (54, 59, 62, 69), (78, 81, 83, 81)),
    (33, (55, 59, 61, 64), (76, 73, 74, 76)),
    (30, (57, 61, 64, 69), (78, 76, 73, 69)),
    (35, (57, 61, 62, 66), (74, 73, 69, 66)),
    (38, (54, 57, 61, 64), (69, 73, 76, 78)),
]
FORM = [0, 1, 2, 3, 0, 1, 2, 3, 0, 1, 4, 4, 0, 4]


def keys(midi, length, bass=False):
    t = np.arange(round(SR * length)) / SR
    phase = 2 * np.pi * 440 * 2 ** ((midi - 69) / 12) * t
    wave = np.sin(phase + 0.56 * np.sin(2 * phase) * np.exp(-t * 9))
    wave += (0.4 if bass else 0.16) * np.sin(2.001 * phase) * np.exp(-t * 5)
    wave *= sfx.env(len(t), 0.009, 0.46 if bass else 0.71)
    return wave * np.clip((length - t) * 19, 0, 1)


def music(duration, path):
    track = np.zeros((2, round(duration * SR)))

    def play(at, wave, gain, pan=0):
        i = round(at * SR)
        n = min(track.shape[1] - i, len(wave))
        if n > 0:
            track[:, i:i + n] += wave[:n] * gain * np.sqrt([[1 - pan], [1 + pan]])

    kick = sfx.osc(sfx.glide(16320, 172, 55, 18)) * sfx.env(16320, 0.002, 0.079)
    rim = sfx.bandpass(sfx.noise(6000), 920, 7500) * sfx.env(6000, 0.001, 0.022)
    rim += 0.42 * sfx.osc(np.full(6000, 350)) * sfx.env(6000, 0.001, 0.03)
    for bar, chord in enumerate(FORM):
        start = bar * 4 * BEAT
        bass, harmony, answer = CHORDS[chord]
        for beat in ([0] if bar in (9, 12, 13) else [0, 1.75, 3.25]):
            for j, pitch in enumerate(harmony):
                play(start + beat * BEAT + 0.012 * j, keys(pitch, 1.75), 0.075, (j - 1.5) * 0.42)
        if bar not in (9, 13):
            for beat in [0, 1.5, 2.75]:
                play(start + beat * BEAT, keys(bass, 0.57, bass=True), 0.24)
        if bar not in (4, 9, 10, 12, 13):
            for j, beat in enumerate([0, 0.75, 1.5, 2.5]):
                note = sfx.marimba(440 * 2 ** ((answer[j] - 69) / 12), SR)
                play(start + beat * BEAT, note, 0.15, 0.32 * (-1) ** j)
                play(start + beat * BEAT + 0.375, note, 0.035, -0.5 * (-1) ** j)
        if bar in (0, 9, 13):
            continue
        for beat in [0, 1.5, 2, 3.5]:
            play(start + beat * BEAT, kick, 0.36 if beat % 1 == 0 else 0.21)
        for beat in [1, 3]:
            play(start + beat * BEAT + 0.008, rim, 0.14)
        for j in range(8):
            hat = sfx.highpass(sfx.noise(4200), 7900) * sfx.env(4200, 0.001, 0.014)
            play(start + j * BEAT / 2, hat, 0.045 if j % 2 else 0.018, (-1) ** j * 0.24)

    wave = sfx.reverb(track, seconds=1.05, wet=0.12)
    wavfile.write(path, SR, (wave.T / np.max(np.abs(wave)) * 24000).astype(np.int16))


def soundtrack(info, output: Path):
    score = output.with_name("music.wav")
    music(info["duration"], score)
    cues = [
        {"t": 0, "name": "waves", "dur": info["duration"], "gain": -12},
        {"t": 0.08, "name": "splash", "gain": -17},
        {"t": 2.5, "name": "bubble", "pitch": 2, "gain": -11},
        {"t": 4.31, "name": "whoosh", "dur": 0.91, "gain": -8},
        {"t": 7, "name": "pop", "pitch": -5, "gain": -9},
        {"t": 9.86, "name": "swish", "gain": -11},
        {"t": 11.38, "name": "swish", "gain": -15},
        {"t": 12, "name": "tick", "gain": -9},
        {"t": 14.52, "name": "swish", "gain": -15},
        {"t": 16.9, "name": "swish", "gain": -15},
        {"t": 19, "name": "swish", "gain": -15},
        {"t": 20.77, "name": "success", "gain": -6},
        {"t": 23.4, "name": "splash", "gain": -15},
        {"t": 24, "name": "chime", "gain": -6},
    ]
    for t in info["clicks"].values():
        cues.append({"t": t, "name": "click", "gain": -4})
    sfx.mix(cues, info["duration"], output, music=score, sfx_gain=-3)
