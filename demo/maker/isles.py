"""The Skerrow Isles, which don't exist: their shape, places and maps."""

import math
from contextlib import contextmanager
from functools import cache

import contourpy
import numpy as np
from PIL import Image, ImageDraw, ImageFilter

from .letters import font
from .scene import Noise, smooth

# The map is 66 by 44 km. x goes east and y south.
WIDE, HIGH = 66.0, 44.0
WEST, NORTH = -10.92, 60.24  # open sea in the North Atlantic
LON, LAT = 1.19 / WIDE, 0.395 / HIGH

ISLANDS = [  # name, x, y, half its width and height in km, turn, height in m
    ("Averil", 24, 21, 11.5, 7.6, -0.35, 640),
    ("Brannoch", 45.5, 12.5, 7.4, 5.0, 0.5, 420),
    ("Sorrel", 43, 30.5, 6.2, 3.9, -0.2, 210),
    ("Kelda", 57.5, 25, 3.0, 4.3, 0.2, 330),
    ("Ternholm", 11.5, 34.5, 2.8, 1.8, 0.4, 120),
    ("The Hen", 33.2, 35.6, 1.15, 0.85, 0.0, 70),
    ("The Chicks", 35.8, 37.4, 0.75, 0.5, 0.6, 35),
    ("Gannet Stack", 8.5, 10.2, 0.8, 0.95, 0.2, 140),
    ("Low Skerries", 52.5, 38, 1.5, 0.5, -0.3, 18),
]
PLACES = [  # name, x, y, people
    ("Port Averil", 31.6, 23.4, 8420), ("Brannoch", 41.6, 15.6, 3150), ("Little Sorrel", 41.0, 28.4, 1240), ("Kelda Point", 58.6, 28.0, 86),
    ("Northwick", 27.0, 14.4, 610), ("Saltgarth", 15.6, 23.4, 940), ("Eider Bay", 49.8, 10.2, 420), ("Quern", 21.4, 26.7, 280),
    ("Hollin", 46.8, 31.8, 190),
]
GAUGES = [("PAV", "Port Averil"), ("BRN", "Brannoch"), ("LSR", "Little Sorrel"), ("KEL", "Kelda Point")]
FERRIES = [("Port Averil", "Brannoch", [(35.0, 25.4), (39.0, 21.0)]), ("Port Averil", "Little Sorrel", [(36, 25.8)]), ("Little Sorrel", "Kelda Point", [(43.0, 25.4), (50, 24.6), (54, 30.6)]), ("Brannoch", "Kelda Point", [(43, 19.2), (52, 19.6), (53.2, 28)])]
TOPS = [("Ben Averil", 22.2, 20.4), ("The Anvil", 46.4, 12.2), ("Kelda Fell", 57.4, 23.6), ("Sorrel Down", 43.8, 30.6)]


def lonlat(x, y):
    return round(WEST + x * LON, 6), round(NORTH - y * LAT, 6)


@cache
def heights(n=1200):
    """Metres above the sea on a grid `n` wide, below zero under water."""
    m = int(n * HIGH / WIDE)
    x, y = np.meshgrid(np.linspace(0, WIDE, n, dtype=np.float32), np.linspace(0, HIGH, m, dtype=np.float32))
    noise = Noise(1894)
    wx = x + 4.6 * noise.fbm(x / 7.5, y / 7.5, 8, 0.56)
    wy = y + 4.6 * noise.fbm(x / 7.5 + 9, y / 7.5 + 4, 8, 0.56)
    ridge = noise.fbm(x / 9 + 3, y / 9, 9, 0.5, ridged=True)
    h = np.full_like(x, -90)
    for _, cx, cy, rx, ry, turn, top in ISLANDS:
        c, s = math.cos(turn), math.sin(turn)
        dx, dy = wx - cx, wy - cy
        q = np.sqrt(((dx * c + dy * s) / rx) ** 2 + ((dy * c - dx * s) / ry) ** 2)
        inside = np.clip(1 - q, -2.4, 1)
        up = np.where(inside > 0, np.clip(inside, 0, 1) ** 1.05 * top * np.maximum(1.0 + 1.35 * ridge, 0.10 + 0.10 * ridge) + 9 * smooth(0, 0.05, inside), inside * 52)
        h = np.maximum(h, up)
    return h


@contextmanager
def without(islands, line):
    """The islands as an older map had them."""
    forget = (heights, contours, towns, peaks)
    kept = ISLANDS[:], FERRIES[:]
    ISLANDS[:] = [i for i in ISLANDS if i[0] not in islands]
    del FERRIES[line]
    for f in forget:
        f.cache_clear()
    yield
    ISLANDS[:], FERRIES[:] = kept
    for f in forget:
        f.cache_clear()


def sample(grid, x, y):
    m, n = grid.shape
    return float(grid[min(int(y / HIGH * (m - 1)), m - 1), min(int(x / WIDE * (n - 1)), n - 1)])


@cache
def contours(level, n=900):
    """Lines at one height, as lists of points in km."""
    h = heights(n)
    m = h.shape[0]
    lines = contourpy.contour_generator(np.linspace(0, WIDE, n), np.linspace(0, HIGH, m), h).lines(level)
    return [ln for ln in lines if len(ln) > 7]


@cache
def towns():
    """The places, moved to the shore, which is not known before the islands are made."""
    shore = np.concatenate(contours(0))
    h, out = heights(), []
    for name, x, y, people in PLACES:
        near = shore[np.argmin(np.hypot(shore[:, 0] - x, shore[:, 1] - y))]
        for a in np.linspace(0, 2 * math.pi, 48):
            p = near + 0.35 * np.array([math.cos(a), math.sin(a)])
            if sample(h, *near) < 4 < sample(h, *p):
                near = p
        out.append((name, float(near[0]), float(near[1]), people))
    return out


@cache
def peaks():
    h, out = heights(), []
    m, n = h.shape
    for name, x, y in TOPS:
        i, j = int(y / HIGH * m), int(x / WIDE * n)
        r = int(n * 3.0 / WIDE)
        part = h[i - r : i + r, j - r : j + r]
        a, b = np.unravel_index(np.argmax(part), part.shape)
        out.append((name, (j - r + b) / n * WIDE, (i - r + a) / m * HIGH, int(part.max())))
    return out


def curve(points, n=40):
    """A smooth line through points (Catmull-Rom)."""
    p = [points[0], *points, points[-1]]
    out = []
    for i in range(1, len(p) - 2):
        for t in np.linspace(0, 1, n, endpoint=False):
            a, b, c, d = (np.array(q, float) for q in p[i - 1 : i + 3])
            out.append(tuple(0.5 * (2 * b + (c - a) * t + (2 * a - 5 * b + 4 * c - d) * t * t + (3 * b - a - 3 * c + d) * t**3)))
    return [*out, tuple(map(float, points[-1]))]


def ferries():
    at = {t[0]: (t[1], t[2]) for t in towns()}
    return [(a, b, curve([at[a], *via, at[b]])) for a, b, via in FERRIES]


ROADS = [["Port Averil", (28.6, 21.0), "Northwick"], ["Port Averil", (27.5, 25.3), "Quern", (18, 25.8), "Saltgarth"], ["Saltgarth", (17.0, 18.0), (22, 15.6), "Northwick"], ["Brannoch", (45.0, 14.6), "Eider Bay"], ["Little Sorrel", (44, 29.2), "Hollin"]]


def roads():
    at = {t[0]: (t[1], t[2]) for t in towns()}
    return [curve([at.get(p, p) if isinstance(p, str) else p for p in r]) for r in ROADS]


def relief(w, palette="day"):
    """The land and the sea in colour, lit from the north-west."""
    h = heights(w)
    cell = WIDE * 1000 / w
    gy, gx = np.gradient(h, cell)
    k = 3.2
    shade = (1 + k * gx * 0.62 + k * gy * 0.62) / np.sqrt(1 + (k * gx) ** 2 + (k * gy) ** 2)
    shade = np.clip(shade, 0.25, 1.5)
    if palette == "day":
        stops = [(-90, "9cc3d3"), (-45, "b1d2dc"), (-12, "c9e1e4"), (-0.01, "dcecea"), (0, "e6e3c6"), (30, "d5dcb0"), (150, "dcd3a4"), (320, "cdb384"), (520, "b99a76"), (760, "f0ebe4")]
    else:
        stops = [(-90, "101a2b"), (-45, "14233a"), (-12, "1a3049"), (-0.01, "234259"), (0, "2e4a43"), (30, "34543f"), (150, "4d5f45"), (320, "6f6a50"), (520, "8d7f69"), (760, "cfc6ba")]
    xs = [s[0] for s in stops]
    cs = np.array([[int(s[1][i : i + 2], 16) for i in (0, 2, 4)] for s in stops], float)
    rgb = np.stack([np.interp(h, xs, cs[:, i]) for i in range(3)], -1)
    land = (h > 0)[..., None]
    rgb = np.where(land, rgb * (0.40 + 0.60 * shade)[..., None], rgb * (0.985 + 0.015 * shade)[..., None])
    return np.clip(rgb, 0, 255).astype(np.uint8), h


def label(d, xy, text, f, fill, halo=None, anchor="mm", spacing=0, width=4):
    if not spacing:
        d.text(xy, text, font=f, fill=fill, anchor=anchor, stroke_width=width if halo else 0, stroke_fill=halo)
        return
    total = sum(d.textlength(c, font=f) + spacing for c in text) - spacing
    x = xy[0] - (total / 2 if anchor[0] == "m" else 0)
    for c in text:
        d.text((x, xy[1]), c, font=f, fill=fill, anchor="l" + anchor[1], stroke_width=width if halo else 0, stroke_fill=halo)
        x += d.textlength(c, font=f) + spacing


def dashes(d, pts, fill, width, on, off):
    run, draw, last = 0.0, True, pts[0]
    for p in pts[1:]:
        step = math.dist(last, p)
        if draw:
            d.line([last, p], fill=fill, width=width)
        run += step
        if run > (on if draw else off):
            run, draw = 0.0, not draw
        last = p


def sheet(w=3300, palette="day", title="The Skerrow Isles", under="Ternhollow  ·  1 : 200 000", border=True, labels=True, ferry=True):
    """The wall map as a picture."""
    img, _ = relief(w, palette)
    im = Image.fromarray(img)
    d = ImageDraw.Draw(im, "RGBA")
    k = w / WIDE
    u = w / 3300
    day = palette == "day"
    ink, halo, sea = ((58, 50, 42), (250, 247, 236, 210), (62, 110, 132)) if day else ((236, 230, 214), (18, 28, 40, 200), (138, 180, 200))
    to = lambda pts: [(p[0] * k, p[1] * k) for p in pts]
    for depth, a in ((-10, 60), (-30, 45), (-60, 34)):
        for ln in contours(depth):
            d.line(to(ln), fill=(*sea, a), width=max(int(2 * u), 1))
    for level in range(40, 760, 40):
        for ln in contours(level):
            main = level % 200 == 0
            d.line(to(ln), fill=(*((132, 92, 58) if day else (222, 196, 160)), 150 if main else 78), width=max(int((3 if main else 1.6) * u), 1))
    for ln in contours(0):
        d.line(to(ln), fill=(*((58, 92, 104) if day else (160, 200, 214)), 255), width=max(int(4 * u), 1))
    for i in range(1, 6):
        x, y = i * w / 6, i * im.height / 6
        d.line([(x, 0), (x, im.height)], fill=(*sea, 46), width=max(int(1.5 * u), 1))
        if i < 6:
            d.line([(0, y), (w, y)], fill=(*sea, 46), width=max(int(1.5 * u), 1))
    for r in roads():
        d.line(to(r), fill=(*((250, 244, 226) if day else (20, 30, 40)), 255), width=int(13 * u), joint="curve")
        d.line(to(r), fill=(*((190, 92, 62) if day else (226, 140, 96)), 255), width=max(int(7 * u), 1), joint="curve")
    if ferry:
        dry, sheet_ = Image.fromarray(((heights(w) > 0) * 255).astype(np.uint8)), im.copy()
        for _, _, pts in ferries():
            dashes(ImageDraw.Draw(sheet_, "RGBA"), to(pts), (*((38, 84, 124) if day else (150, 200, 235)), 235), max(int(6 * u), 1), 26 * u, 17 * u)
        im.paste(sheet_, mask=dry.point(lambda v: 255 - v))
        d = ImageDraw.Draw(im, "RGBA")
    if labels:
        for name, x, y, people in towns():
            r = (15 if people > 3000 else 11 if people > 500 else 8) * u
            d.ellipse((x * k - r, y * k - r, x * k + r, y * k + r), fill=(255, 255, 255, 255), outline=(*ink, 255), width=max(int(5 * u), 1))
            f = font("medium" if people > 900 else "sans", int((58 if people > 3000 else 46 if people > 900 else 38) * u))
            label(d, (x * k + 26 * u, y * k - 30 * u), name, f, ink, halo, "lm", width=int(6 * u))
        for name, cx, cy, rx, ry, _, _ in ISLANDS:
            if rx < 2.5:
                label(d, (cx * k, (cy + ry + 0.9) * k), name, font("italic", int(34 * u)), sea, halo, "mm", width=int(4 * u))
        for name, x, y, top in peaks():
            s = 13 * u
            d.polygon([(x * k, y * k - s), (x * k + s, y * k + s * 0.8), (x * k - s, y * k + s * 0.8)], fill=(*ink, 255))
            label(d, (x * k, y * k + 40 * u), f"{name}  {top}", font("italic", int(33 * u)), ink, halo, "mm", width=int(5 * u))
        for name, x, y, size in (("AVERIL SOUND", 38.6, 23.3, 38), ("THE NARROWS", 50.5, 21.6, 34), ("SORREL BAY", 31.0, 30.4, 38), ("NORTH  DEEP", 37.0, 4.4, 54), ("TERN BANK", 21.5, 37.4, 40)):
            label(d, (x * k, y * k), name, font("italic", int(size * u)), sea, None, "mm", spacing=int(9 * u))
    if title:
        x, y = 4.4 * k, 2.4 * k
        d.text((x, y), title, font=font("title", int(150 * u)), fill=(*ink, 255), anchor="lt")
        d.text((x + 6 * u, y + 176 * u), under, font=font("sans", int(44 * u)), fill=(*ink, 230), anchor="lt")
        sx, sy = 4.5 * k, 40.8 * k
        for i in range(5):
            d.rectangle((sx + i * 2 * k, sy, sx + (i + 1) * 2 * k, sy + 14 * u), fill=(*ink, 255) if i % 2 == 0 else (255, 255, 255, 255), outline=(*ink, 255), width=max(int(3 * u), 1))
        for i in range(6):
            d.text((sx + i * 2 * k, sy - 12 * u), str(i * 2) + (" km" if i == 5 else ""), font=font("sans", int(30 * u)), fill=(*ink, 255), anchor="ms")
        rose(d, 61.4 * k, 6.6 * k, 150 * u, ink)
    if border:
        for inset, line in ((26, 8), (44, 3)):
            d.rectangle((inset * u, inset * u, w - inset * u, im.height - inset * u), outline=(*ink, 255), width=max(int(line * u), 1))
    return im


def rose(d, x, y, r, ink):
    for i in range(16):
        a = i * math.pi / 8 - math.pi / 2
        n = r * (1.0 if i % 4 == 0 else 0.68 if i % 2 == 0 else 0.4)
        for side in (-1, 1):
            b = a + side * 0.20
            tone = (*ink, 255) if side > 0 else (255, 250, 238, 255)
            d.polygon([(x, y), (x + math.cos(a) * n, y + math.sin(a) * n), (x + math.cos(b) * r * 0.24, y + math.sin(b) * r * 0.24)], fill=tone, outline=(*ink, 255))
    d.text((x, y - r * 1.10), "N", font=font("title", int(r * 0.42)), fill=(*ink, 255), anchor="ms")


def svg(w=1400):
    """The same map in lines, which stays sharp."""
    k = w / WIDE
    h = int(HIGH * k)
    path = lambda pts, shut=False: "M" + "L".join(f"{x * k:.1f} {y * k:.1f}" for x, y in pts) + ("Z" if shut else "")
    thin = lambda ln, n: ln[:: max(1, len(ln) // n)]
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" font-family="Avenir Next, Inter, Helvetica, sans-serif">',
        "<title>The Skerrow Isles</title>",
        "<style>.coast{fill:#eee7cd;stroke:#3a5c68;stroke-width:1.6}.high{fill:#dcc79b;fill-opacity:.42;stroke:#845c3a;stroke-opacity:.45;stroke-width:.6}"
        ".sea{fill:none;stroke:#8fb9c8;stroke-width:.8}.road{fill:none;stroke:#be5c3e;stroke-width:3;stroke-linecap:round}"
        ".ferry{fill:none;stroke:#26547c;stroke-width:2.2;stroke-dasharray:9 6}.town{fill:#fff;stroke:#3a322a;stroke-width:2.2}"
        ".name{font-size:20px;font-weight:600;fill:#3a322a;paint-order:stroke;stroke:#faf7ec;stroke-width:4px}</style>",
        f'<rect width="{w}" height="{h}" fill="#c4dde4"/>',
    ]
    for depth in (-60, -30, -10):
        out.append(f'<g class="sea"><path d="{"".join(path(thin(ln, 300)) for ln in contours(depth))}"/></g>')
    out.append(f'<path class="coast" fill-rule="evenodd" d="{"".join(path(thin(ln, 900), True) for ln in contours(0))}"/>')
    for level in (60, 120, 200, 300, 400, 500):
        out.append(f'<path class="high" fill-rule="evenodd" d="{"".join(path(thin(ln, 260), True) for ln in contours(level))}"/>')
    out += [f'<path class="road" d="{path(r)}"/>' for r in roads()]
    for a, b, pts in ferries():
        out.append(f'<path class="ferry" d="{path(pts)}"><title>{a} – {b}</title><animate attributeName="stroke-dashoffset" from="30" to="0" dur="1.6s" repeatCount="indefinite"/></path>')
    for name, x, y, people in towns():
        out.append(f'<circle class="town" cx="{x * k:.1f}" cy="{y * k:.1f}" r="{6 if people > 900 else 4}"/><text class="name" x="{x * k + 10:.1f}" y="{y * k - 8:.1f}">{name}</text>')
    out.append(f'<text x="{w * 0.066:.0f}" y="{h * 0.105:.0f}" font-size="54" font-family="Baskerville, Georgia, serif" fill="#3a322a">The Skerrow Isles</text></svg>')
    return "\n".join(out) + "\n"


def geojson():
    """The coasts, places and ferry lines."""
    features = []
    for ln in contours(0):
        ring = [list(lonlat(*p)) for p in ln[:: max(1, len(ln) // 400)]]
        if ring[0] != ring[-1]:
            ring.append(ring[0])
        cx, cy = ln[:, 0].mean(), ln[:, 1].mean()
        near = min(ISLANDS, key=lambda i: math.dist((cx, cy), i[1:3]))
        own = math.dist((cx, cy), near[1:3]) < max(near[3], 1.5)
        area = abs(np.dot(ln[:-1, 0], ln[1:, 1]) - np.dot(ln[1:, 0], ln[:-1, 1])) / 2
        features.append({"type": "Feature", "properties": {"kind": "island", "name": near[0] if own else None, "area_km2": round(float(area), 2)}, "geometry": {"type": "Polygon", "coordinates": [ring]}})
    for name, x, y, people in towns():
        features.append({"type": "Feature", "properties": {"kind": "town", "name": name, "population": people}, "geometry": {"type": "Point", "coordinates": list(lonlat(x, y))}})
    for a, b, pts in ferries():
        features.append({"type": "Feature", "properties": {"kind": "ferry", "from": a, "to": b, "operator": "Skerrow Ferries"}, "geometry": {"type": "LineString", "coordinates": [list(lonlat(*p)) for p in pts[::4]]}})
    return {"type": "FeatureCollection", "name": "skerrow-isles", "features": features}


def paper(im, seed=2, tone=(1.0, 0.985, 0.95)):
    """A sheet of paper: a little grain and light from one side."""
    a = np.asarray(im.convert("RGB"), np.float32)
    r = np.random.default_rng(seed)
    h, w = a.shape[:2]
    grain = np.asarray(Image.fromarray((r.random((h // 2 + 1, w // 2 + 1)) * 255).astype(np.uint8)).resize((w, h)).filter(ImageFilter.GaussianBlur(1)), np.float32)
    light = np.linspace(1.02, 0.94, w)[None, :, None] * np.linspace(1.01, 0.97, h)[:, None, None]
    return Image.fromarray(np.clip(a * light * np.array(tone) + (grain[..., None] - 127) * 0.05, 0, 255).astype(np.uint8))
