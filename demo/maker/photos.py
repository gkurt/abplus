"""Maya's photos, each with a camera, a date and a place."""

import io
from pathlib import Path

import numpy as np
from PIL import Image
from PIL.TiffImagePlugin import IFDRational

from . import core
from .core import DT, place, stamp
from .places import Alps, Coast, Dunes, Fjord, Light
from .scene import rgb

# Pictures from an image model, for what can't be computed well. A photo without a scene names one of them.
GENERATED = Path(__file__).parent.parent / "photos"

CAMERA = ("Vesper", "Vesper V3", "Vesper 23mm f/2", 23)
PHONE = ("Halden", "Halden 9", "Halden 9 back camera 5.7mm f/1.6", 26)
DRONE = ("Kestrel", "Kestrel Air 2", "Kestrel 24mm f/2.8", 24)

RED, OXBLOOD, OCHRE, WHITE = "8c3a30", "843430", "c09a52", "efe8da"
VILLAGE = [(38, 150, 11, 8, 4, RED), (56, 165, 12, 8, 4.2, "96423a"), (74, 152, 10, 8, 3.8, OCHRE), (94, 176, 13, 9, 4.4, OXBLOOD), (118, 170, 11, 8, 4, WHITE), (30, 185, 10, 8, 3.8, "7a3632"), (140, 200, 12, 8, 4, RED)]
HARBOUR = [(-14 + 12.7 * i, 192 + 1.2 * (i % 3), 12.6, 10, 6.0 + 1.7 * ((i * 7) % 3), c) for i, c in enumerate([RED, WHITE, OCHRE, "5f7f86", "a9643c", WHITE, OXBLOOD, "7c8f6a", OCHRE, RED, WHITE, "5f7f86"])]

DUSK = dict(sun=(-0.35, 0.03), lights_on=1.0, sky_low=rgb("e8a27a") * 0.8, sky_high=rgb("33507f") * 0.7, glow=rgb("ff8a50") * 0.7, sun_colour=rgb("ff9a5a") * 0.9, ambient=rgb("6f86b8") * 0.45, haze_colour=rgb("8f86a0") * 0.7, cloud_colour=rgb("ffb48c") * 0.8, cloud_shade=rgb("5d6590") * 0.6)
BLUE = dict(sun=(0.6, 0.01), lights_on=1.0, sky_low=rgb("8fa3c4") * 0.42, sky_high=rgb("1f3566") * 0.5, glow=rgb("e0906a") * 0.22, sun_colour=rgb("404a66") * 0.2, ambient=rgb("5f7cb8") * 0.30, haze_colour=rgb("5d7096") * 0.45, cloud_colour=rgb("a4aac8") * 0.40, cloud_shade=rgb("3a4668") * 0.35, exposure=1.35)
NIGHT = dict(cloud=0, sun=(1.0, -0.3), sun_colour=rgb("000000"), glow=rgb("000000"), sky_low=rgb("16324a") * 0.5, sky_high=rgb("060d1f") * 0.5, ambient=rgb("5a86a0") * 0.16, haze_colour=rgb("16324a") * 0.5, stars=1.0, exposure=1.5)
RAIN = dict(sun=(0.2, 0.7), cloud=1.5, sun_colour=rgb("c8d0d8") * 0.7, sky_low=rgb("c2c9cf"), sky_high=rgb("7d8a96"), glow=rgb("d8dce0") * 0.15, ambient=rgb("a9b6c4") * 0.62, haze_colour=rgb("b4bcc3"), haze=1 / 2600, cloud_colour=rgb("d2d6da"), cloud_shade=rgb("77818c") * 0.9)
DAWN = dict(sun=(0.30, 0.10), sky_low=rgb("f3cfae"), sky_high=rgb("6f8fbd"), glow=rgb("ffb37a"), sun_colour=rgb("ffc68f") * 2.6, haze_colour=rgb("e0c3b0"))
NOON = dict(sun=(-0.9, 0.75), sky_low=rgb("c3d5e4"), sky_high=rgb("3f74b4"), glow=rgb("fff0dc") * 0.35, sun_colour=rgb("fff2de") * 3.0, haze_colour=rgb("b7cadb"), cloud_colour=rgb("ffffff") * 1.2)

LOFOTEN = "Pictures/{{2024-06-10|%Y-%m}} Lofoten/"
KELDA = "Pictures/{{2025-09-18|%Y-%m}} Kelda Point/"
NAMIBIA = "Pictures/{{2026-04-11|%Y-%m}} Namib/"
DOLOMITES = "Pictures/{{2026-07-04|%Y-%m}} Dolomites/"
AUTUMN = "Pictures/{{2026-10-17|%Y-%m}} Autumn walk/"

NIKON = dict(size=(2400, 1600))
# Path, scene, its settings, when, latitude and longitude, height, camera, seconds of light, and size
PHOTOS = [
    (LOFOTEN + "DSC_0412.jpg", Fjord, dict(seed=11, houses=VILLAGE, fine=(130, 215, 0.12), sun=(-1.0, 0.35), cloud=0.5), "2024-06-10 10:42:17", (68.0896, 13.2322), 9, CAMERA, 1 / 640, "Red cabins across the water"),
    (LOFOTEN + "DSC_0438.jpg", Fjord, dict(seed=33, cloud=0.35, snow=300.0, **NOON), "2024-06-11 13:05:51", (68.2312, 14.4381), 9, CAMERA, 1 / 800, ""),
    (LOFOTEN + "DSC_0467 midnight sun.jpg", Fjord, dict(seed=52, houses=VILLAGE, fine=(130, 215, 0.12), **{**DUSK, "lights_on": 0.0, "sun": (-0.42, 0.05)}, cloud=0.45), "2024-06-12 00:18:04", (68.1031, 13.2914), 6, CAMERA, 1 / 60, "Eighteen minutes past midnight"),
    (LOFOTEN + "DSC_0503.jpg", Fjord, dict(seed=47, eye=160.0, pitch=0.16, cloud=0.55, sun=(0.9, 0.5), shore_w=1.0), "2024-06-13 16:27:33", (67.9322, 13.0888), 448, CAMERA, 1 / 500, "From the top, legs like jelly"),
    (LOFOTEN + "IMG_2207.HEIC", Coast, dict(seed=8, sun=(0.5, 0.22), head=(-260.0, 130.0)), "2024-06-13 21:14:40", (68.2801, 13.8950), 4, PHONE, 1 / 1200, ""),
    (LOFOTEN + "DSC_0521 rain.jpg", Fjord, dict(seed=64, houses=VILLAGE[:4], fine=(130, 200, 0.12), **RAIN), "2024-06-14 11:52:09", (68.0880, 13.2340), 6, CAMERA, 1 / 200, ""),
    (KELDA + "KP_0007 lighthouse.jpg", Light, dict(seed=9, beam=1.0, cloud=0.45, **{**DUSK, "sun": (-0.5, 0.04)}), "2025-09-18 19:58:22", None, 7, CAMERA, 1 / 15, "Kelda Point light, first evening of the survey"),
    (KELDA + "KP_0015.jpg", Light, dict(seed=15, **DAWN), "2025-09-19 06:51:48", None, 7, CAMERA, 1 / 160, ""),
    (KELDA + "KP_0031 stacks.jpg", Coast, dict(seed=26, cloud=0.6, stacks=((70, 330, 26, 62), (118, 420, 15, 40), (20, 560, 20, 30)), **{**DAWN, "sun": (0.55, 0.16)}), "2025-09-19 07:20:13", None, 5, CAMERA, 1 / 250, ""),
    (KELDA + "KP_0044 aurora.jpg", Fjord, dict(seed=21, aurora=1.3, snow=2000.0, peak=420.0, **NIGHT), "2025-09-20 23:41:02", None, 10, CAMERA, 8.0, "Kp 6! Nobody slept"),
    (KELDA + "KP_0052.HEIC", Coast, dict(seed=31, eye=34.0, pitch=0.14, head=(-120.0, 80.0), **RAIN), "2025-09-21 12:09:27", None, 34, PHONE, 1 / 320, ""),
    (KELDA + "KP_0058 puffin.jpg", None, "puffin", "2025-09-21 17:48:05", None, 52, CAMERA, 1 / 800, "The last one of the year"),
    (KELDA + "KP_0061 sheep.jpg", None, "sheep", "2025-09-22 10:15:37", None, 41, CAMERA, 1 / 500, "They own the place"),
    (NAMIBIA + "NAM_0113.jpg", None, "dune", "2026-04-11 17:22:36", (-24.7302, 15.3410), 580, CAMERA, 1 / 800, ""),
    (NAMIBIA + "NAM_0120.jpg", None, "oryx", "2026-04-12 07:02:11", (-24.7611, 15.2890), 612, CAMERA, 1 / 500, "Up before the wind, and not the only one"),
    (NAMIBIA + "NAM_0134.jpg", None, "dunes", "2026-04-12 18:14:55", (-24.7555, 15.2920), 655, DRONE, 1 / 400, ""),
    (NAMIBIA + "NAM_0141 milky way.jpg", Dunes, dict(seed=4, pitch=-0.24, eye=60.0, **{**NIGHT, "stars": 1.8, "ambient": rgb("8a9cc8") * 0.22}), "2026-04-12 22:36:19", (-24.5010, 15.8010), 840, CAMERA, 20.0, ""),
    (DOLOMITES + "DOL_0021.jpg", None, "lake", "2026-07-04 11:08:40", (46.6943, 12.0854), 1496, CAMERA, 1 / 640, "The lake before the buses came"),
    (DOLOMITES + "DOL_0029.jpg", Alps, dict(seed=14, **{**DAWN, "sun": (0.62, 0.17)}), "2026-07-05 05:58:12", (46.6138, 12.2958), 1756, CAMERA, 1 / 125, ""),
    (DOLOMITES + "DOL_0033 marmot.jpg", None, "marmot", "2026-07-05 09:21:46", (46.6152, 12.2990), 2180, CAMERA, 1 / 1000, ""),
    (DOLOMITES + "DOL_0046.jpg", None, "pass", "2026-07-05 13:44:03", (46.6187, 12.3027), 2405, CAMERA, 1 / 1000, ""),
    (DOLOMITES + "IMG_4410.HEIC", Alps, dict(seed=19, cloud=0.7, sun=(0.8, 0.4)), "2026-07-06 17:31:25", (46.5405, 12.1357), 1224, PHONE, 1 / 900, ""),
    (AUTUMN + "IMG_5127.jpg", None, "beeches", "2026-10-17 15:36:08", None, 210, PHONE, 1 / 700, ""),
    (AUTUMN + "IMG_5133.jpg", None, "fog", "2026-10-18 08:12:30", None, 260, PHONE, 1 / 350, "Fog in the valley"),
    (AUTUMN + "IMG_5140.jpg", None, "dog", "2026-10-18 12:20:57", None, 240, PHONE, 1 / 900, ""),
    ("Pictures/Port Averil/Harbour, blue hour.jpg", Fjord, dict(seed=71, houses=HARBOUR, quay=184.0, eye=7.0, at=(26.0, 0.0), shore_w=6.0, fine=(180, 215, 0.1), snow=2500.0, peak=340.0, cloud=0.6, fov=44.0, **BLUE), "2025-12-06 16:49:31", None, 9, CAMERA, 1 / 8, "The quay from the last ferry"),
    ("Pictures/Port Averil/Harbour, July.jpg", Fjord, dict(seed=71, houses=HARBOUR, quay=184.0, eye=7.0, at=(26.0, 0.0), shore_w=6.0, fine=(180, 215, 0.1), snow=2500.0, peak=340.0, cloud=0.35, fov=44.0, **NOON), "2026-07-22 12:31:10", None, 9, CAMERA, 1 / 640, ""),
    ("Pictures/Port Averil/Market, Saturday.jpg", None, "market", "2026-08-15 08:40:19", None, 3, PHONE, 1 / 450, ""),
    ("Pictures/Port Averil/The desk.jpg", None, "desk", "2026-02-18 14:05:52", None, 12, PHONE, 1 / 120, "Sheet 14, third try"),
    ("Pictures/Port Averil/Moonrise.jpg", Coast, dict(seed=44, moon=(0.22, 0.24, 0.045), head=(-300.0, 70.0), **{**NIGHT, "stars": 0.5, "ambient": rgb("7f9cc8") * 0.28, "sky_low": rgb("2b4666") * 0.6}), "2026-11-24 18:20:45", None, 6, CAMERA, 1.0, ""),
]


def exif(camera, when, at, height, seconds, title, size):
    make, model, lens, wide = camera
    e = Image.Exif()
    local = DT(when)
    stamp_ = local.strftime("%Y:%m:%d %H:%M:%S")
    e[0x010F], e[0x0110], e[0x0131] = make, model, "Darkroom 4.2"
    e[0x0132], e[0x013B], e[0x8298] = stamp_, "Maya Halvorsen", f"© {local.year} Maya Halvorsen"
    e[0x0112] = 1
    if title:
        e[0x010E] = title
    r = core.rng(when)
    f = {"Vesper": [2.8, 4.0, 5.6, 8.0], "Halden": [1.6], "Kestrel": [2.8]}[make]
    sub = {
        0x829A: IFDRational(1, round(1 / seconds)) if seconds < 1 else IFDRational(int(seconds), 1),
        0x829D: float(f[int(r.integers(len(f)))]) if seconds < 1 else 2.0,
        0x8822: 3, 0x8827: 3200 if seconds >= 1 else [100, 200, 400][int(r.integers(3))],
        0x9000: b"0232", 0x9003: stamp_, 0x9004: stamp_, 0x9010: "+01:00", 0x9011: "+01:00",
        0x9204: 0.0, 0x9207: 5, 0x9209: 16, 0x920A: float(wide) if make != "Halden" else 5.7,
        0xA001: 1, 0xA002: size[0], 0xA003: size[1], 0xA402: 0, 0xA403: 0, 0xA405: wide, 0xA433: make, 0xA434: lens,
    }
    e.get_ifd(0x8769).update(sub)
    if at:
        gps = e.get_ifd(0x8825)

        def dms(v):
            v = abs(v)
            return (float(int(v)), float(int(v * 60 % 60)), round(v * 3600 % 60, 2))

        gps.update({0: b"\x02\x03\x00\x00", 1: "N" if at[0] >= 0 else "S", 2: dms(at[0]), 3: "E" if at[1] >= 0 else "W", 4: dms(at[1]), 5: b"\x00", 6: float(height), 29: local.strftime("%Y:%m:%d")})
    return e


def make_photo(i, quick=False):
    path, kind, settings, when, at, height, camera, seconds, title = PHOTOS[i]
    if at is None:
        from .isles import lonlat, towns

        town = {"Pictures/{{2025-09-18|%Y-%m}} Kelda Point/": "Kelda Point"}.get(path.rsplit("/", 1)[0] + "/", "Port Averil")
        x, y = next((x, y) for name, x, y, _ in towns() if name == town)
        r = core.rng(path)
        lon, lat = lonlat(x + r.normal(0, 0.4), y + r.normal(0, 0.4))
        at = (lat, lon)
    w, h = (900, 600) if quick else (2400, 1600)
    if kind:
        im = Image.fromarray(kind(**settings).picture(w, h))
    else:
        im = Image.open(GENERATED / f"{settings}.jpg").convert("RGB").resize((w, h), Image.LANCZOS)
    p = place(path)
    data = exif(camera, when, at, height, seconds, title, im.size)
    if p.suffix == ".HEIC":
        import pillow_heif

        pillow_heif.register_heif_opener()
        im.save(p, format="HEIF", quality=82, exif=data.tobytes())
    else:
        im.save(p, quality=93, exif=data, dpi=(300, 300), subsampling=0)
    stamp(p, when)
    return str(p)


def panorama():
    a = Fjord(seed=33, fov=128.0, cloud=0.5, steps=1300, houses=VILLAGE, fine=(130, 215, 0.12), sun=(-0.75, 0.4), sky_high=rgb("3f6da8")).picture(9000, 2250)
    p = place(LOFOTEN + "Reinefjord panorama.jpg")
    Image.fromarray(a).save(p, quality=90, exif=exif(CAMERA, "2024-06-13 16:40:02", (67.9322, 13.0888), 448, 1 / 500, "Nine frames, stitched", (9000, 2250)))
    stamp(p, "2024-06-20 20:15:00")


def make_storm():
    """The cover of the report: rough sea below a dark sky, upright."""
    a = Coast(seed=39, sun=(0.25, 0.28), eye=11.0, pitch=0.10, fov=48.0, ripple=2.6, waterline=2.0, head=(-80.0, 85.0), stacks=((58, 300, 26, 58), (90, 380, 14, 30)), **{k: v for k, v in RAIN.items() if k not in ("sun", "haze")}, haze=1 / 1700).picture(1240, 1754)
    return Image.fromarray(a)


def bytes_of(im, kind, **more):
    out = io.BytesIO()
    im.save(out, kind, **more)
    return out.getvalue()


def as_array(im):
    return np.asarray(im.convert("RGB"))
