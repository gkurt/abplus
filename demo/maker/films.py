"""Films: slow flights over the islands, with chapters, subtitles and two sounds."""

import subprocess
import tempfile
from functools import cache
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

from . import core
from .core import place, put, run, stamp
from .letters import font
from .music import sea, song, wav
from .photos import BLUE, DAWN, DUSK, HARBOUR, NIGHT, NOON, VILLAGE
from .places import Alps, Coast, Fjord, Light
from .scene import develop, finish, rgb, smooth

W, H, FPS = 960, 540, 24  # made larger by ffmpeg, which is much faster than drawing more
OVER = 18  # frames in which one scene fades into the next

ease = lambda t: float(smooth(0, 1, np.float32(t)))
SCENES = {  # each makes the scene at a time from 0 to 1
    "harbour": lambda t: Fjord(seed=71, houses=HARBOUR, quay=184.0, eye=5.5 + 5 * ease(t), at=(18.0 + 26 * t, 46 * ease(t)), shore_w=6.0, fine=(130, 215, 0.14), snow=2500.0, peak=340.0, cloud=0.6, fov=46.0, drift=t * 0.35, **BLUE),
    "coast": lambda t: Coast(seed=26, eye=9.0 + 16 * ease(t), at=(-40 + 80 * t, -20.0 + 60 * t), pitch=0.05 + 0.05 * t, yaw=0.10 * t, cloud=0.6, drift=t * 0.3, **{**DAWN, "sun": (0.55 - 0.10 * t, 0.16)}),
    "light": lambda t: Light(seed=9, at=(24 * t, 0.0), beam=0.25 + 0.95 * max(0.0, np.sin(2 * np.pi * t * 3.0)) ** 3, cloud=0.45, drift=t * 0.3, **{**DUSK, "sun": (-0.5, 0.04)}),
    "aurora": lambda t: Fjord(seed=21, at=(30 * t, 40 * t), aurora=0.5 + 0.9 * ease(t), snow=2000.0, peak=420.0, drift=t * 0.55, **NIGHT),
    "lake": lambda t: Alps(seed=8, eye=300.0 + 140 * ease(t), pitch=0.12, at=(-300 + 500 * t, 900 * t), yaw=0.12 * t, drift=t * 0.2, **NOON),
    "fjord": lambda t: Fjord(seed=11, houses=VILLAGE, fine=(80, 215, 0.14), at=(-30 + 40 * t, 50 * t), eye=6.0 + 20 * ease(t), sun=(-1.0 + 0.2 * t, 0.35), cloud=0.5, drift=t * 0.4, sky_high=rgb("41699f")),
}


def frame(job):
    name, t, path = job
    s = SCENES[name](t)
    s.steps = 620
    img = finish(develop(s.draw(W, H), s.exposure, s.warmth), int(t * 1e4) + 7, 0.006)
    Image.fromarray(img).save(path, quality=96, subsampling=0)


def shots(names, seconds, folder):
    """The jobs for all frames of some scenes."""
    n = int(seconds * FPS)
    return [(name, i / (n - 1), f"{folder}/{name}-{i:04}.jpg") for name in names for i in range(n)]


def joined(names, seconds, folder, cards=None):
    """The frames in order, faded into each other, with titles on top."""
    n = int(seconds * FPS)
    at = 0
    for k, name in enumerate(names):
        for i in range(n if k == len(names) - 1 else n - OVER):
            img = np.asarray(Image.open(f"{folder}/{name}-{i:04}.jpg"))
            if k and i < OVER:
                before = np.asarray(Image.open(f"{folder}/{names[k - 1]}-{n - OVER + i:04}.jpg"))
                w = (i + 1) / (OVER + 1)
                img = (before * (1 - w) + img * w).astype(np.uint8)
            s = at / FPS
            for start, end, draw in cards or ():
                if start < s < end:
                    a = min((s - start) / 0.8, (end - s) / 0.8, 1.0)
                    im = Image.fromarray(img).convert("RGBA")
                    top = Image.new("RGBA", im.size)
                    draw(ImageDraw.Draw(top))
                    top.putalpha(top.getchannel("A").point(lambda v, a=a: int(v * a)))
                    img = np.asarray(Image.alpha_composite(im, top).convert("RGB"))
            total = (n - OVER) * len(names) + OVER
            fade = min(at / 16, (total - 1 - at) / 24, 1.0)
            yield (img * fade).astype(np.uint8) if fade < 1 else img
            at += 1


def title(d):
    d.text((W / 2, H * 0.15), "The Long Way to Kelda", font=font("title", 58), fill=(255, 250, 236, 255), anchor="mm")
    d.text((W / 2, H * 0.235), "a short film by Maya Halvorsen", font=font("sans", 20), fill=(255, 250, 236, 230), anchor="mm")


def ending(d):
    d.text((W / 2, H * 0.62), "Thank you, Amara, for the soup", font=font("title", 33), fill=(255, 250, 236, 255), anchor="mm")


SECONDS, SHORT = 9, 6
WORDS = [  # start, end, English, German
    (4.6, 7.9, "The last ferry leaves at five.\nIt has never once left at five.", "Die letzte Fähre geht um fünf.\nUm fünf ist sie noch nie gegangen."),
    (8.8, 11.8, "You can also go around. It takes a day longer,", "Man kann auch außen herum. Das dauert einen Tag länger,"),
    (12.0, 15.8, "and you see <i>this</i>.", "und man sieht <i>das hier</i>."),
    (17.0, 20.2, "Kelda Point has eighty-six people and one lamp.", "Kelda Point hat sechsundachtzig Leute und eine Lampe."),
    (20.6, 24.0, "Somebody has lit it every night since 1868.", "Seit 1868 zündet sie jemand an, jede Nacht."),
    (25.6, 28.2, "On the third night the sky did the work.", "In der dritten Nacht hat der Himmel das übernommen."),
]


def srt(which, vtt=False):
    def clock(s):
        ms = round(s * 1000)
        return f"{ms // 3600000:02}:{ms // 60000 % 60:02}:{ms // 1000 % 60:02}{'.' if vtt else ','}{ms % 1000:03}"

    out = ["WEBVTT\n"] if vtt else []
    out += [f"{i}\n{clock(a)} --> {clock(b)}\n{t[which]}\n" for i, (a, b, *t) in enumerate(WORDS, 1)]
    return "\n".join(out)


FILM = ["harbour", "coast", "light", "aurora"]


def frames_needed(folder):
    return shots(FILM, SECONDS, folder) + shots(["fjord", "lake"], SHORT, folder)


def write(frames, out, *more, before=()):
    cmd = [core.FFMPEG, "-y", "-hide_banner", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{W}x{H}", "-r", str(FPS), "-i", "-", *before, *more, "-fflags", "+bitexact", str(out)]
    p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stderr=subprocess.PIPE)
    try:
        for f in frames:
            p.stdin.write(f.tobytes())
        p.stdin.close()
    except BrokenPipeError:
        pass
    err = p.stderr.read()
    if p.wait():
        raise RuntimeError(err.decode()[-1500:])


LARGE = ["-vf", "scale=1280:720:flags=lanczos"]
H264 = [*LARGE, "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "19", "-preset", "medium"]


def encode(folder):
    M = "Movies/The Long Way to Kelda/"
    length = (SECONDS * FPS - OVER) * 4 / FPS + OVER / FPS
    with tempfile.TemporaryDirectory(dir=folder) as t:
        t = Path(t)
        wav(t / "score.wav", song("film", length, 57, "dorian", [0, 5, 3, 6], 72, drums=0.25, bells=0.8))
        wav(t / "sea.wav", sea(length, "film", True, 0.25, True))
        (t / "en.srt").write_text(srt(0))
        (t / "de.srt").write_text(srt(1))
        step = (SECONDS * FPS - OVER) / FPS
        names = ["Port Averil, ten past five", "The long way", "Kelda Point", "The third night"]
        meta = [";FFMETADATA1", "title=The Long Way to Kelda", "artist=Maya Halvorsen", f"date={core.D('2025-10-12').year}", "comment=Filmed in September, cut in October"]
        for i, n in enumerate(names):
            meta += ["[CHAPTER]", "TIMEBASE=1/1000", f"START={int(i * step * 1000)}", f"END={int(min((i + 1) * step, length) * 1000)}", f"title={n}"]
        (t / "meta.txt").write_text("\n".join(meta) + "\n")
        cards = [(1.0, 4.4, title), (length - 4.9, length - 1.0, ending)]
        film = place(M + "The Long Way to Kelda.mkv")
        write(
            joined(FILM, SECONDS, folder, cards), film,
            "-map", "0:v", "-map", "1:a", "-map", "2:a", "-map", "3:s", "-map", "4:s", "-map_metadata", "5", "-map_chapters", "5", *H264, "-c:a", "aac", "-b:a", "160k", "-c:s", "srt",
            "-metadata:s:a:0", "title=Music", "-metadata:s:a:0", "language=zxx", "-metadata:s:a:1", "title=Only the sea", "-metadata:s:a:1", "language=mis",
            "-metadata:s:s:0", "language=eng", "-metadata:s:s:0", "title=English", "-metadata:s:s:1", "language=ger", "-metadata:s:s:1", "title=Deutsch", "-disposition:a:0", "default", "-disposition:a:1", "0", "-disposition:s:0", "default", "-disposition:s:1", "0",
            before=["-i", t / "score.wav", "-i", t / "sea.wav", "-i", t / "en.srt", "-i", t / "de.srt", "-i", t / "meta.txt"],
        )
        stamp(film, "2025-10-12 22:47")
        put(M + "The Long Way to Kelda.de.srt", srt(1), "2025-10-12 21:30")
        put(M + "The Long Way to Kelda.en.vtt", srt(0, True), "2025-10-12 21:10")
        # The other films are parts of the same work, in the kinds of files that cameras and websites leave behind.
        p = place("Pictures/{{2024-06-10|%Y-%m}} Lofoten/DSC_0415.mov")
        write(joined(["fjord"], SHORT, folder), p, *H264, "-map", "0:v", "-map", "1:a", "-shortest", "-c:a", "aac", "-metadata", "make=Vesper", "-metadata", "model=Vesper V3", "-metadata", f"creation_time={core.DT('2024-06-10 10:49:12').isoformat()}Z", "-metadata", "location=+68.0896+013.2322+009.000/", "-movflags", "use_metadata_tags", before=["-i", t / "sea.wav"])
        stamp(p, "2024-06-10 10:49:20")
        p = place("Pictures/{{2026-07-04|%Y-%m}} Dolomites/DOL_0047 flight.mp4")
        hevc = [*LARGE, "-c:v", "libx265", "-tag:v", "hvc1", "-crf", "23", "-pix_fmt", "yuv420p", "-x265-params", "log-level=error"]
        write(joined(["lake"], SHORT, folder), p, *(hevc if has("libx265") else H264), "-metadata", "title=Above the lake", "-movflags", "+faststart")
        stamp(p, "2026-07-05 13:52")
        if has("libvpx-vp9"):
            p = place("Pictures/For the website/header.webm")
            write(joined(["coast"], SECONDS, folder), p, "-c:v", "libvpx-vp9", "-b:v", "0", "-crf", "36", "-row-mt", "1", "-cpu-used", "4", "-vf", "scale=960:-2", "-pix_fmt", "yuv420p")
            stamp(p, "2026-08-13 15:02")
        p = place("Movies/Old camera/MVI_0031.avi")
        write(joined(["light"], SECONDS, folder), p, "-map", "0:v", "-map", "1:a", "-shortest", "-vf", "scale=640:-2,noise=alls=9:allf=t", "-c:v", "mjpeg", "-q:v", "5", "-pix_fmt", "yuvj420p", "-c:a", "pcm_s16le", "-ar", "22050", "-ac", "1", before=["-i", t / "sea.wav"])
        stamp(p, "2024-08-04 21:02")
    return length


@cache
def encoders():
    return run(core.FFMPEG, "-hide_banner", "-encoders")


def has(codec):
    return codec.encode() in encoders()



def some_frames(jobs):
    for job in jobs:
        frame(job)
