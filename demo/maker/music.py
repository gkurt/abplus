"""Music and sounds, made from numbers. The band is invented and the songs are ours."""

import wave

import numpy as np

from . import core
from .core import T, ffmpeg, place, put, rng, stamp

RATE = 44100
F = np.float32
SCALES = {"minor": [0, 2, 3, 5, 7, 8, 10], "major": [0, 2, 4, 5, 7, 9, 11], "dorian": [0, 2, 3, 5, 7, 9, 10], "lydian": [0, 2, 4, 6, 7, 9, 11]}


def hz(note):
    return 440.0 * 2 ** ((note - 69) / 12)


def times(seconds):
    return np.arange(int(seconds * RATE), dtype=F) / RATE


def swell(n, up, down):
    e = np.ones(n, F)
    a, b = min(int(up * RATE), n), min(int(down * RATE), n)
    e[:a] *= np.linspace(0, 1, a, dtype=F) ** 1.5
    e[n - b :] *= np.linspace(1, 0, b, dtype=F) ** 1.5
    return e


def pluck(note, seconds, r, bright=0.5):
    """A string: a short noise that goes round and loses its edges."""
    period = RATE / hz(note)
    p = int(period)
    n = int(seconds * RATE)
    ring = r.uniform(-1, 1, p + 1).astype(F)
    for _ in range(int(6 * (1 - bright)) + 1):
        ring = (ring + np.roll(ring, 1)) / 2
    out, keep = np.empty(n + p, F), 0.9965
    at = 0
    while at < n:
        out[at : at + p] = ring[:p]
        ring[:p] = keep * (0.5 * ring[:p] + 0.5 * np.roll(ring[:p], 1))
        at += p
    x = np.arange(n) * (p / period)
    i = np.minimum(x.astype(int), n - 2)
    tone = out[i] + (out[i + 1] - out[i]) * (x - i).astype(F)
    return tone * swell(n, 0.002, 0.08)


def pad(note, seconds, r):
    t = times(seconds)
    out = np.zeros((len(t), 2), F)
    for k in range(1, 9):
        for side, cents in ((0, -5), (1, 5), (0, 2), (1, -3)):
            f = hz(note) * k * 2 ** (cents / 1200)
            if f < 7000:
                wob = 1 + 0.25 * np.sin(2 * np.pi * (0.11 + 0.03 * k) * t + r.random() * 6)
                out[:, side] += np.sin(2 * np.pi * f * t + r.random() * 6.28).astype(F) * wob / k**1.7
    return out * swell(len(t), seconds * 0.35, seconds * 0.4)[:, None] * 0.25


def bell(note, seconds):
    t = times(seconds)
    f = hz(note)
    return (np.sin(2 * np.pi * f * t + 2.2 * np.exp(-t * 3.5) * np.sin(2 * np.pi * f * 3.51 * t)) * np.exp(-t * 2.2)).astype(F) * swell(len(t), 0.002, 0.1)


def bass(note, seconds):
    t = times(seconds)
    f = hz(note)
    return (np.sin(2 * np.pi * f * t) + 0.35 * np.sin(4 * np.pi * f * t) + 0.1 * np.sin(6 * np.pi * f * t)).astype(F) * np.exp(-t * 0.9) * swell(len(t), 0.012, 0.12)


def kick():
    t = times(0.42)
    return (np.sin(2 * np.pi * (46 * t + 26 * (1 - np.exp(-t * 28)) / 28 * 4)) * np.exp(-t * 9)).astype(F)


def brush(r, seconds=0.12):
    t = times(seconds)
    x = r.normal(0, 1, len(t)).astype(F)
    return np.diff(x, prepend=0) * np.exp(-t * 38) * 0.35


def add(mix, sound, at, gain=1.0, pan=0.0):
    i = max(int(at * RATE), 0)
    if i >= len(mix):
        return
    s = sound if sound.ndim == 2 else np.stack([sound * (1 - pan) ** 0.5, sound * (1 + pan) ** 0.5], 1)
    n = min(len(s), len(mix) - i)
    mix[i : i + n] += s[:n] * gain


def room(mix, r, seconds=2.6, wet=0.28):
    """Echoes of a large room, by multiplying spectra."""
    n = int(seconds * RATE)
    t = np.arange(n) / RATE
    tail = r.normal(0, 1, (n, 2)) * np.exp(-t * 6.9 / seconds)[:, None]
    tail = np.cumsum(tail, axis=0) * 0.12 + tail * 0.25
    tail -= np.linspace(tail[0], tail[-1], n)
    tail /= np.sqrt((tail**2).sum(axis=0))
    size = 1 << int(np.ceil(np.log2(len(mix) + n)))
    echo = np.fft.irfft(np.fft.rfft(mix, size, axis=0) * np.fft.rfft(tail, size, axis=0), size, axis=0)[: len(mix)]
    return mix + echo.astype(F) * wet


def master(mix, fade=3.0):
    mix = mix - mix.mean(axis=0)
    mix = mix / (np.quantile(np.abs(mix), 0.9995) + 1e-6) * 0.86
    mix = np.tanh(mix * 1.15) / np.tanh(1.15) * 0.9
    return mix * swell(len(mix), 0.02, fade)[:, None]


def song(name, seconds, key, scale, chords, speed, drums=0.5, strings=1.0, bells=0.5, low=1.0):
    """Four bars of chords that go round, with a tune on top that comes and goes."""
    r = rng("song" + name)
    steps = SCALES[scale]
    note = lambda degree: key + 12 * (degree // 7) + steps[degree % 7]
    beat = 60 / speed
    bar = 4 * beat
    mix = np.zeros((int(seconds * RATE), 2), F)
    k, bars = kick(), int(np.ceil(seconds / bar))
    pattern = [0, 2, 4, 7, 4, 2, 9, 4]
    tune = 7
    for b in range(bars):
        at, root = b * bar, chords[b % len(chords)]
        part = b / bars
        full = 0.35 if b < 2 else 1.0 if part < 0.8 else 0.6
        for d in (0, 2, 4):
            add(mix, pad(note(root + d), bar * 1.25, r), at, 0.55)
        if low and b >= 2:
            add(mix, bass(note(root) - 24, bar * 0.62), at, 0.6 * low)
            add(mix, bass(note(root + 4) - 24, bar * 0.3), at + 2.5 * beat, 0.35 * low)
        if strings:
            for i, p in enumerate(pattern):
                if r.random() < 0.88:
                    late = float(r.normal(0, 0.008)) + 0.01
                    add(mix, pluck(note(root + p), 1.9, r, 0.45 + 0.3 * r.random()), at + i * beat / 2 + late, 0.34 * strings * full * (1.15 if i % 4 == 0 else 0.85), 0.35 * np.sin(b + i))
        if bells and b >= 4 and b % 8 < 6:
            for i in range(4):
                if r.random() < 0.62:
                    tune = int(np.clip(tune + r.integers(-2, 3), 4, 13))
                    if i == 0:
                        tune = root + 7 + 2 * int(r.integers(0, 3))
                    add(mix, bell(note(tune) + 12 * (tune < 7), 2.6), at + i * beat + (beat / 2 if r.random() < 0.25 else 0), 0.20 * bells, -0.3 + 0.2 * i)
        if drums and b >= 4 and part < 0.9:
            for i in range(4):
                if i in (0, 2):
                    add(mix, k, at + i * beat, 0.65 * drums)
                add(mix, brush(r), at + i * beat + beat / 2, 0.30 * drums, 0.3)
                if i in (1, 3):
                    add(mix, brush(r, 0.2), at + i * beat, 0.6 * drums, -0.2)
    return master(room(mix, r))


def low_pass(x, k):
    """Takes off what is high, with a running mean of `k` samples, three times."""
    for _ in range(3):
        c = np.cumsum(np.concatenate([np.zeros((1, 2)), x]), axis=0)
        x = np.concatenate([(c[k:] - c[:-k]) / k, np.zeros((k - 1, 2))])
    return x.astype(F)


def sea(seconds, name, birds=True, wind=0.3, buoy=False):
    """Waves that break and run back, gulls, and a bell buoy."""
    r = rng("sea" + name)
    n = int(seconds * RATE)
    t = np.arange(n) / RATE
    white = r.normal(0, 1, (n, 2)).astype(F)
    deep, mid = low_pass(white, 60) * 7, low_pass(white, 9) * 2.4
    out = deep * (0.35 + 0.15 * np.sin(2 * np.pi * t / 23))[:, None]
    at = 0.5
    while at < seconds:
        long = 5 + 3 * r.random()
        x = np.clip((t - at) / long, 0, 1)
        shape = (np.clip(x / 0.28, 0, 1) ** 2 * np.exp(-np.clip(x - 0.28, 0, 1) * 5.0)).astype(F)
        pan = r.uniform(-0.5, 0.5)
        crest = (np.exp(-(((x - 0.30) / 0.10) ** 2)) * 0.8).astype(F)
        for side, g in ((0, 1 - pan), (1, 1 + pan)):
            out[:, side] += (mid[:, side] * shape * 0.8 + white[:, side] * crest * 0.10) * g
        at += long * (0.62 + 0.4 * r.random())
    out += low_pass(white, 200) * 20 * wind * (0.5 + 0.5 * np.sin(2 * np.pi * t / 17 + 1))[:, None]
    if birds:
        at = 2.0 + 3 * r.random()
        while at < seconds - 2:
            pan, far = r.uniform(-0.8, 0.8), r.uniform(0.25, 1)
            for i in range(int(r.integers(2, 6))):
                q = times(0.34)
                f = 1500 + 700 * np.sin(np.pi * q / 0.34) ** 0.7 - 600 * q / 0.34
                phase = 2 * np.pi * np.cumsum(f) / RATE
                cry = (np.sin(phase) + 0.5 * np.sin(2 * phase) + 0.3 * np.sin(3 * phase)) * np.sin(np.pi * q / 0.34) ** 0.6
                add(out, cry.astype(F), at + i * 0.43, 0.10 * far, pan)
            at += 4 + 9 * r.random()
    if buoy:
        at = 1.4
        while at < seconds:
            for f, g in ((587, 1.0), (1423, 0.5), (2310, 0.25)):
                q = times(3.4)
                add(out, (np.sin(2 * np.pi * f * q) * np.exp(-q * (1.3 + f / 1500))).astype(F), at, 0.13 * g, 0.4)
            at += 3.1 + 2.2 * r.random()
    return master(room(out, r, 1.6, 0.12), 2.0)


def wav(path, mix):
    data = (np.clip(mix, -1, 1) * 32767).astype("<i2")
    with wave.open(str(path), "wb") as w:
        w.setnchannels(2)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes(data.tobytes())


N, L, K = "Music/The Slow Ferry/Night Crossing ({{2024-09-01|%Y}})/", "Music/Marram/Low Water ({{2025-05-01|%Y}})/", "Music/Field recordings/"
SONGS = [  # file, title, artist, record, number, year, cover, how to make it
    (N + "01 Leaving Port Averil.mp3", "Leaving Port Averil", "The Slow Ferry", "Night Crossing", 1, "2024-09-01", 0, dict(seconds=94, key=57, scale="dorian", chords=[0, 5, 2, 6], speed=84, drums=0.6)),
    (N + "02 The Lights of Brannoch.mp3", "The Lights of Brannoch", "The Slow Ferry", "Night Crossing", 2, "2024-09-01", 0, dict(seconds=102, key=60, scale="major", chords=[0, 4, 5, 3], speed=96, drums=0.8, bells=0.8)),
    (N + "03 Deck Three, Nobody There.flac", "Deck Three, Nobody There", "The Slow Ferry", "Night Crossing", 3, "2024-09-01", 0, dict(seconds=88, key=53, scale="minor", chords=[0, 3, 5, 4], speed=66, drums=0.0, strings=0.8, bells=0.9)),
    (N + "04 Engine Room Waltz.m4a", "Engine Room Waltz", "The Slow Ferry", "Night Crossing", 4, "2024-09-01", 0, dict(seconds=86, key=55, scale="minor", chords=[0, 6, 5, 4], speed=108, drums=1.0, low=1.2)),
    (N + "05 Fog, Slow Ahead.mp3", "Fog, Slow Ahead", "The Slow Ferry", "Night Crossing", 5, "2024-09-01", 0, dict(seconds=110, key=50, scale="lydian", chords=[0, 1, 4, 0], speed=58, drums=0.0, strings=0.45, bells=0.7)),
    (L + "1 Dunes.m4a", "Dunes", "Marram", "Low Water", 1, "2025-05-01", 1, dict(seconds=92, key=62, scale="lydian", chords=[0, 4, 1, 5], speed=112, drums=0.9, bells=0.4)),
    (L + "2 Salt on the Window.ogg", "Salt on the Window", "Marram", "Low Water", 2, "2025-05-01", 1, dict(seconds=84, key=58, scale="dorian", chords=[0, 2, 3, 6], speed=76, drums=0.4)),
]


def tags(title, artist, record, number, year, genre="Folk"):
    out = []
    for k, v in dict(title=title, artist=artist, album=record, track=number, date=core.D(year).year, genre=genre, album_artist=artist).items():
        out += ["-metadata", f"{k}={v}"]
    return out


def make_song(i):
    import tempfile

    from .pictures import album

    path, title, artist, record, number, year, art, how = SONGS[i]
    mix = song(title, **how)
    when = {0: "2024-09-20 19:12", 1: "2025-06-02 20:31"}[art]
    if not core.FFMPEG:
        p = place(path.rsplit(".", 1)[0] + ".wav")
        wav(p, mix)
        return stamp(p, when)
    with tempfile.TemporaryDirectory() as t:
        wav(f"{t}/a.wav", mix)
        album(art, 1000).save(f"{t}/c.jpg", quality=88)
        p = place(path)
        kind = p.suffix
        codec = {".mp3": ["-c:a", "libmp3lame", "-b:a", "192k", "-id3v2_version", "3"], ".flac": ["-c:a", "flac"], ".m4a": ["-c:a", "aac", "-b:a", "192k"], ".ogg": ["-c:a", "libopus", "-b:a", "128k"]}[kind]
        cover = [] if kind == ".ogg" else ["-i", f"{t}/c.jpg", "-map", "0:a", "-map", "1:v", "-c:v", "copy", "-disposition:v", "attached_pic", "-metadata:s:v", "title=Cover", "-metadata:s:v", "comment=Cover (front)"]
        ffmpeg("-i", f"{t}/a.wav", *cover, *codec, *tags(title, artist, record, number, year), "-fflags", "+bitexact", p)
        album(art, 1000).save(place(path.rsplit("/", 1)[0] + "/cover.jpg"), quality=90)
        stamp(place(path.rsplit("/", 1)[0] + "/cover.jpg"), when)
    stamp(p, when)


def recordings():
    a = place(K + "Kelda Point, waves below the lighthouse.wav")
    wav(a, sea(42, "kelda", True, 0.2))
    stamp(a, "2025-09-19 07:44")
    b = sea(30, "buoy", False, 0.5, True)
    if core.FFMPEG:
        import tempfile

        with tempfile.TemporaryDirectory() as t:
            wav(f"{t}/a.wav", b)
            p = place(K + "Bell buoy off Tern Bank.aiff")
            ffmpeg("-i", f"{t}/a.wav", *tags("Bell buoy off Tern Bank", "Maya Halvorsen", "Field recordings", 2, "2025-09-20", "Field recording"), "-write_id3v2", "1", "-fflags", "+bitexact", p)
            stamp(p, "2025-09-20 11:20")
            r = rng("whistle")
            mix, at = np.zeros((14 * RATE, 2), F), 0.6
            for n, long in ((69, 0.5), (72, 0.5), (76, 1.0), (74, 0.5), (72, 0.5), (69, 1.4), (67, 0.5), (69, 0.5), (72, 1.0), (71, 0.5), (67, 0.5), (69, 2.2)):
                q = times(long * 0.95)
                tone = np.sin(2 * np.pi * hz(n + 12) * (q + 0.0009 * np.sin(2 * np.pi * 5.6 * q))) + 0.05 * r.normal(0, 1, len(q))
                add(mix, tone.astype(F) * swell(len(q), 0.04, 0.08), at, 0.3)
                at += long
            wav(f"{t}/b.wav", master(room(mix, r, 0.6, 0.2) + 0.004 * r.normal(0, 1, mix.shape).astype(F), 0.4))
            p = place("Documents/Notes/Ideas/Tune for the film, whistled.m4a")
            ffmpeg("-i", f"{t}/b.wav", "-ac", "1", "-c:a", "aac", "-b:a", "96k", "-metadata", "title=Tune for the film, whistled", "-fflags", "+bitexact", p)
            stamp(p, "2025-10-01 08:09")
    listed = "#EXTM3U\n" + "".join(f"#EXTINF:{s[7]['seconds']},{s[2]} - {s[1]}\n{T(s[0]).removeprefix('Music/')}\n" for s in (SONGS[1], SONGS[5], SONGS[2], SONGS[6]))
    put("Music/For drawing maps.m3u", listed, "2026-01-11 14:15")
