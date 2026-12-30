"""The places in Maya's photos."""

import numpy as np
from PIL import Image, ImageDraw

from .scene import F, Scene, mix, rgb, smooth


def forest(scene, x, z, h, mask, size=9.0, tall=13.0):
    """Conifers: a cone in each cell of two grids. Returns the higher ground, and how much of a tree each place is."""
    n, best = scene.noise, np.zeros_like(h)
    rough = 0.9 * n(x / 0.9, z / 0.9 + h * 0.8) + 0.5 * n(x / 0.31, z / 0.31)
    for salt, off in ((1, 0.0), (2, 0.5), (3, 0.27)):
        gx, gz = x / size + off, z / size + off * 1.7
        ix, iz = np.floor(gx), np.floor(gz)
        ox = 0.35 + 0.3 * n.cell(ix, iz, salt)
        oz = 0.35 + 0.3 * n.cell(ix, iz, salt + 3)
        r = np.sqrt((gx - ix - ox) ** 2 + (gz - iz - oz) ** 2)
        top = tall * (0.55 + 0.6 * n.cell(ix, iz, salt + 6))
        there = n.cell(ix, iz, salt + 9) < mask
        best = np.maximum(best, np.clip(1 - r / 0.42 * (1 + rough), 0, 1) ** 0.9 * top * there)
    return h + best, best


class Fjord(Scene):
    """Steep mountains out of the sea, with houses on a low shore."""

    water, far, eye, pitch = 0.0, 16000.0, 9.0, 0.03
    snow = 420.0
    peak = 950.0
    houses = ()
    shore_z = 130.0
    grass, rock = rgb("5c6340"), rgb("6b6660")
    bay = 2600.0
    lights_on = 0.0

    def ground(self, x, z, fp):
        n = self.noise
        fp = np.asarray(fp, F)
        r = n.fbm(x / 2900 + 3.1, z / 2900 + 1.7, 10, 0.47, fp / 2900, ridged=True)
        big = n(x / 5200 + 9.7, z / 5200 + 4.2)
        away = smooth(self.bay * 0.45, self.bay * 1.6, z + 700 * n(x / 1500, 3.3))
        h = (0.38 + r * 0.75 + big * 0.75) * self.peak * away - 26 + 24 * n(x / 700, z / 700)
        # The near shore, on the left or the right.
        side = np.abs(x + 60 * n(z / 160, 7.0) - self.shore_x(z))
        low = 7.5 * smooth(self.shore_w, self.shore_w * 0.25, side) * smooth(420, 260, z) * smooth(6, 30, z)
        low = low + low * 0.35 * n.fbm(x / 14, z / 14, 6, 0.55, fp / 14)
        if self.quay:
            # Stones set by hand: a straight edge with the houses on it.
            far = np.where((z > self.quay) & (z < self.quay + 70) & (x > -26 + 5 * n(z / 60, 2.0)), 2.3 + smooth(16, 70, z - self.quay) * 14, -5)
            return np.maximum(np.maximum(h, low * 0.45 - 1.2), far)
        return np.maximum(h, low - 1.2)

    def shore_x(self, z):
        return 62 + z * 0.10

    shore_w = 62.0
    quay = 0.0

    def paint(self, x, z, h, slope, fp):
        n = self.noise
        a = n.fbm(x / 90, z / 90, 5, 0.6)
        b = n.fbm(x / 7, z / 7, 4, 0.6) * smooth(3.0, 0.4, fp)
        c = mix(self.rock * 0.8, self.rock * 1.35, np.clip(0.5 + a + b * 0.8, 0, 1)[:, None])
        green = smooth(0.85, 0.45, slope + a * 0.3) * smooth(self.snow * 1.15, self.snow * 0.4, h + a * 160)
        c = mix(c, self.grass * (0.55 + 0.55 * (a + b + 0.35))[:, None], green[:, None])
        white = smooth(self.snow * 0.8, self.snow * 1.35, h + a * 260) * smooth(1.25, 0.75, slope + a * 0.25)
        c = mix(c, rgb("f2f5fa") * 0.95, white[:, None])
        wet = smooth(1.3, 0.2, h) * smooth(600, 300, z)
        return mix(c, rgb("35332f") * (0.8 + b)[:, None], wet[:, None])

    def things(self, x, z, h):
        ids = np.zeros(h.shape, np.int16)
        for i, (hx, hz, w, d, wall, colour) in enumerate(self.houses, 1):
            inside = (np.abs(x - hx) < w / 2) & (np.abs(z - hz) < d / 2)
            if not inside.any():
                continue
            floor = float(h[inside].min()) + 0.8
            roof = floor + wall + (d / 2 - np.abs(z - hz)) * 0.85
            h = np.where(inside, roof, h)
            ids = np.where(inside, i, ids)
        return h, ids

    def dress(self, lit, who, edge, x, z, y, d, light):
        n = self.noise
        for i, (hx, hz, w, dd, wall, colour) in enumerate(self.houses, 1):
            me = who == i
            if not me.any():
                continue
            X, Y, Z = x[me], y[me], z[me]
            floor = np.quantile(Y, 0.02)
            up = Y - floor
            front = edge[me] | (Z < hz - dd / 2 + 0.12)
            paint = rgb(colour) * (0.92 + 0.12 * (np.sin(X * 26) > 0.86))[:, None]
            glow = np.clip(np.dot(paint, np.ones(3)) * 0, 0, 1)
            shade = self.ambient * 0.95 + self.sun_colour * (0.30 * light[me])[:, None] + self.glow * 0.12
            wallc = paint * shade
            lx = (X - hx + w / 2) / w * max(2, round(w / 2.6))
            fx = lx - np.floor(lx)
            level = np.floor(np.clip(up, 0, None) / 2.9) if wall > 5 else np.zeros_like(up)
            at = up - level * 2.9
            room = up < wall - 0.4
            pane = (fx > 0.3) & (fx < 0.7) & (at > 1.1) & (at < 2.4) & room
            frame = (fx > 0.25) & (fx < 0.75) & (at > 0.95) & (at < 2.55) & room
            wallc = np.where(frame[:, None], rgb("f4f1ea") * shade, wallc)
            warm = 0.55 + 0.45 * n.cell(np.floor(lx) + i * 7, i + level * 5)
            lamp = (warm > 0.68) * self.lights_on
            dark = rgb("1c2733") * shade + self.sky_low * 0.12
            wallc = np.where(pane[:, None], mix(dark, rgb("ffc06a") * 2.6, lamp[:, None]), wallc)
            corner = (np.abs(X - hx) > w / 2 - 0.16) | (up > wall - 0.05) & (up < wall + 0.12)
            wallc = np.where((corner & front)[:, None], rgb("efece4") * shade, wallc)
            roofc = rgb("4a4a4e") * (0.85 + 0.2 * (np.sin(Z * 14) > 0.6))[:, None] * (
                self.ambient + self.sun_colour * (0.75 * light[me])[:, None] + self.glow * 0.1
            )
            lit[me] = np.where(front[:, None], wallc, roofc) + glow[:, None]
        return lit


class Hills(Scene):
    """Rolling land with a forest, one ridge behind the other."""

    eye, far, pitch, haze = 38.0, 15000.0, 0.05, 1 / 3300.0
    trees = 0.75
    grass, needle, leaf = rgb("6f7846"), rgb("2c4230"), rgb("46583a")
    relief = 380.0
    tall = 14.0
    autumn = False

    def ground(self, x, z, fp):
        n, fp = self.noise, np.asarray(fp, F)
        h = n.fbm(x / 2300 + 1.3, z / 1500 + 2.1, 9, 0.44, fp / 2300) * self.relief
        h = h + smooth(300, 6000, z) * self.relief * 0.5 - smooth(500, 60, z) * 55
        return h

    def things(self, x, z, h):
        if not self.trees:
            return h, None
        mask = smooth(-0.25, 0.25, self.noise(x / 420, z / 420) + (self.trees - 0.5) * 1.6)
        h, tree = forest(self, x, z, h, mask * 0.95, 8.0, self.tall)
        return h, None

    def paint(self, x, z, h, slope, fp):
        n = self.noise
        a = n.fbm(x / 130, z / 130, 5, 0.6)
        b = n.fbm(x / 5, z / 5, 4, 0.6) * smooth(2.0, 0.2, fp)
        meadow = self.grass * (0.85 + 0.6 * a + 0.5 * b)[:, None]
        cell = n.cell(np.floor(x / 8), np.floor(z / 8), 4)
        wood = mix(self.needle, self.leaf, (cell * 0.9)[:, None]) * (0.75 + 0.5 * a + 0.5 * b)[:, None]
        if self.autumn:
            gold = mix(rgb("a87f3c"), rgb("8a4a34"), n.cell(np.floor(x / 8), np.floor(z / 8), 8)[:, None])
            wood = mix(wood, gold * 0.9, (cell > 0.45)[:, None] * 0.85)
        mask = smooth(-0.25, 0.25, n(x / 420, z / 420) + (self.trees - 0.5) * 1.6) if self.trees else np.zeros_like(a)
        return np.clip(mix(meadow, wood, (mask * smooth(0.15, 0.6, slope + 0.25))[:, None]), 0.002, 1)


class Dunes(Scene):
    eye, far, pitch, haze = 34.0, 9000.0, 0.14, 1 / 9000.0
    sand = rgb("c08a5c")
    cloud = 0.12
    sky_low, sky_high, glow = rgb("e9c9a0"), rgb("4b7fb8"), rgb("ffbb78") * 0.8
    sun, sun_colour = (1.05, 0.30), rgb("ffd3a0") * 3.3

    def ground(self, x, z, fp):
        n, fp = self.noise, np.asarray(fp, F)
        wx = x + 190 * n(x / 700, z / 700 + 4)
        t = (wx * 0.80 + z * 0.55) / 330 + 0.9 * n(x / 900 + 2, z / 900)
        f = t - np.floor(t)
        ridge = np.where(f < 0.72, smooth(0, 0.72, f) ** 1.1, 1 - (f - 0.72) / 0.28)
        size = 0.35 + 1.1 * (n(x / 1300 + 5, z / 1300) + 0.45)
        h = ridge * 62 * np.clip(size, 0.12, 1.5) + 55 * n(x / 2400, z / 2400 + 8)
        h = h - smooth(90, 10, z) * 6
        fine = smooth(0.25, 0.05, fp)
        fine = fine[:, None] if fine.ndim and np.ndim(h) == 2 and fine.shape[0] == np.shape(h)[0] else fine
        return h + 0.055 * np.sin((x * 0.5 + z + 7 * n(x / 9, z / 9)) * 5.2) * fine

    def paint(self, x, z, h, slope, fp):
        a = self.noise.fbm(x / 60, z / 60, 4, 0.5)
        return self.sand * (0.95 + 0.22 * a)[:, None]


class Coast(Scene):
    """A beach or cliffs with rocks in the surf."""

    water, eye, far, pitch, haze = 0.0, 7.0, 12000.0, 0.06, 1 / 7000.0
    sand, stone, turf = rgb("cbb691"), rgb("4b4744"), rgb("5d6e36")
    stacks = ((70, 330, 26, 62), (118, 420, 15, 40), (20, 560, 20, 30))
    slope_of_beach = 0.045
    waterline = 34.0
    head = (-230.0, 95.0)  # where the headland starts, and its height

    def edge(self, x):
        return self.waterline + 13 * self.noise(x / 60, 1.5) + x * 0.09

    def ground(self, x, z, fp):
        n, fp = self.noise, np.asarray(fp, F)
        beach = (self.edge(x) - z) * self.slope_of_beach
        beach = np.where(beach < 0, beach * 3, beach) + 0.06 * n.fbm(x / 5, z / 5, 4, 0.5, fp / 5)
        rough = n.fbm(x / 36, z / 36, 8, 0.52, fp / 36)
        hx, tall = self.head
        cliff = smooth(0, 60, hx + z * 0.32 + 46 * n(z / 170, 9.0) + 17 * rough - x) * tall
        cliff = cliff * (0.75 + 0.5 * n(x / 330, z / 330)) + rough * 7
        cliff = np.where(cliff > 2, cliff, -5)
        h = np.maximum(beach, np.where(x < hx + z * 0.32 + 110, cliff, -9))
        for sx, sz, r, t in self.stacks:
            q = np.sqrt((x - sx) ** 2 + ((z - sz) * 0.8) ** 2) / r + rough * 0.55
            h = np.maximum(h, smooth(1.0, 0.55, q) * t * (0.8 + 0.45 * n(x / 11, z / 11)) - 4)
        return h

    def paint(self, x, z, h, slope, fp):
        n = self.noise
        a, b = n.fbm(x / 24, z / 24, 5, 0.6), n.fbm(x / 1.7, z / 1.7, 3, 0.6) * smooth(0.8, 0.08, fp)
        bands = 0.12 * np.sin(h * 1.1 + a * 5)
        c = self.stone * (0.95 + 0.9 * a + 0.5 * b + bands)[:, None]
        top = smooth(0.95, 0.4, slope + a * 0.3) * smooth(9, 20, h)
        c = mix(c, self.turf * (0.9 + 0.8 * a + 0.4 * b)[:, None], top[:, None])
        flat = smooth(0.5, 0.2, slope) * smooth(6, 3, h)
        damp = smooth(0.95, 0.12, h)
        sand = self.sand * (0.97 + 0.14 * a + 0.22 * b)[:, None] * (1 - 0.52 * damp)[:, None]
        return np.clip(mix(c, sand, flat[:, None]), 0.002, 1)

    def foam(self, x, z, fp):
        n = self.noise
        off = z - self.edge(x)
        lace = n.fbm(x / 3.5, z / 2.2, 5, 0.62) + 0.25
        out = np.zeros_like(x)
        for at, wide in ((1.0, 2.2), (9.5, 1.5), (21, 1.8), (38, 2.0)):
            line = off - at - 3.2 * n(x / 22 + at, at) + self.drift * 60 % 6
            out += np.exp(-((line / wide) ** 2)) * np.clip(lace * 1.7 + 0.35, 0, 1) * smooth(-0.35, 0.2, n(x / 30 + at * 3, 2.0))
        for sx, sz, r, t in self.stacks:
            q = np.sqrt((x - sx) ** 2 + ((z - sz) * 0.8) ** 2) / r
            out += np.exp(-(((q - 0.95) / 0.10) ** 2)) * np.clip(lace + 0.3, 0, 1)
        return np.clip(out, 0, 0.95)


class Alps(Scene):
    """High mountains above a lake or a valley, with woods below."""

    eye, far, pitch, haze = 40.0, 20000.0, 0.0, 1 / 15000.0
    water = 0.0
    snow, peak, trees = 1250.0, 2100.0, 0.9
    lake = 1500.0
    rock, grass = rgb("7d756c"), rgb("6c7646")
    near_shore = 60.0
    deep, ripple = rgb("0f4a50"), 0.35

    def ground(self, x, z, fp):
        n, fp = self.noise, np.asarray(fp, F)
        r = n.fbm(x / 4300 + 6.1, z / 4300 + 0.4, 10, 0.48, fp / 4300, ridged=True)
        big = n(x / 6900 + 2.2, z / 6900 + 5.1)
        side = np.abs(x + 260 * n(z / 900, 4.0)) - 160 - z * 0.23
        wall = smooth(0, 1900, side)
        back = smooth(self.lake * 0.9, self.lake * 3.6, z + 260 * n(x / 700, 1.0))
        rise = np.maximum(back, wall * smooth(-100, 900, z + 400))
        h = (0.30 + 0.62 * r + 0.6 * big) * self.peak * rise + rise * 130 - 9 + 7 * n(x / 200, z / 200)
        front = 15 * smooth(self.near_shore, self.near_shore * 0.3, z + 9 * n(x / 22, 2.0)) + 1.6 * n.fbm(x / 6, z / 6, 5, 0.5, fp / 6)
        return np.maximum(h, front - 5)

    def wood(self, x, z, h):
        n = self.noise
        line = smooth(self.snow * 0.62, self.snow * 0.30, h + 260 * n(x / 500, z / 500)) * smooth(2, 9, h)
        return line * smooth(-0.42, 0.05, n(x / 330, z / 330)) * self.trees * smooth(150, 320, z)

    def things(self, x, z, h):
        return forest(self, x, z, h, self.wood(x, z, h), 11.0, 19.0)[0], None

    def paint(self, x, z, h, slope, fp):
        n = self.noise
        a = n.fbm(x / 240, z / 240, 6, 0.6)
        b = n.fbm(x / 9, z / 9, 4, 0.6) * smooth(4, 0.5, fp)
        layers = 0.10 * np.sin(h / 26 + a * 4)
        c = self.rock * (0.95 + 0.7 * a + 0.4 * b + layers)[:, None]
        green = smooth(1.0, 0.5, slope + a * 0.3) * smooth(self.snow * 0.95, self.snow * 0.5, h + a * 300)
        c = mix(c, self.grass * (0.85 + 0.6 * a + 0.7 * b)[:, None], green[:, None])
        wood = self.wood(x, z, h)
        cell = n.cell(np.floor(x / 11), np.floor(z / 11), 5)
        c = mix(c, mix(rgb("24402a"), rgb("41582e"), cell[:, None]) * (0.8 + b)[:, None], np.clip(wood * 1.3, 0, 1)[:, None])
        white = smooth(self.snow * 0.85, self.snow * 1.2, h + a * 420) * smooth(1.35, 0.8, slope + a * 0.3)
        return np.clip(mix(c, rgb("f3f6fb") * 0.95, white[:, None]), 0.002, 1)


def stamp(img, depth, view, x, z, size, draw):
    """Puts a drawn thing (a function of a canvas and its scale) into the picture at a place, behind what is nearer."""
    s = view["scene"]
    k = view["focal"] / z
    px = view["w"] / 2 + (x - s.at[0]) * k
    py = view["horizon"] + (s.eye - size[2]) * k
    w, h = size[0] * k, size[1] * k
    W, H = max(int(w * 3), 3), max(int(h * 3), 3)
    art = Image.new("RGBA", (W, H))
    draw(ImageDraw.Draw(art), W, H)
    art = art.resize((max(int(w), 1), max(int(h), 1)), Image.LANCZOS)
    a = np.asarray(art, F) / 255
    x0, y0 = int(px - w / 2), int(py - h)
    ax, ay = max(-x0, 0), max(-y0, 0)
    x1, y1 = min(x0 + a.shape[1], view["w"]), min(y0 + a.shape[0], view["h"])
    if x1 <= x0 + ax or y1 <= y0 + ay:
        return img
    a = a[ay : y1 - y0, ax : x1 - x0]
    there = (slice(y0 + ay, y1), slice(x0 + ax, x1))
    cover = a[..., 3:] * (depth[there] > z)[..., None]
    img[there] = mix(img[there], a[..., :3] ** 2.2 * s.lamp, cover)
    return img


def lighthouse(d, w, h):
    cx = w / 2
    for i in range(int(w)):
        t = i / w * 2 - 1
        light = int(255 * (0.62 + 0.38 * (1 - t) / 2))
        for y0, y1, red in ((0.24, 0.42, 0), (0.42, 0.60, 1), (0.60, 0.80, 0), (0.80, 1.0, 1)):
            for y in range(int(y0 * h), int(y1 * h)):
                half = (0.20 + 0.17 * (y / h)) * w
                if abs(i - cx) < half:
                    q = (i - cx) / half
                    k = light / 255 * (0.62 + 0.38 * (1 - q * q) ** 0.5)
                    c = (176, 52, 40) if red else (240, 234, 224)
                    d.point((i, y), tuple(int(v * k) for v in c) + (255,))
    d.rectangle((cx - w * 0.30, h * 0.215, cx + w * 0.30, h * 0.245), (52, 50, 52, 255))
    d.rectangle((cx - w * 0.17, h * 0.10, cx + w * 0.17, h * 0.215), (255, 226, 150, 255))
    for i in range(5):
        x = cx - w * 0.17 + w * 0.34 * i / 4
        d.line((x, h * 0.10, x, h * 0.215), (50, 46, 46, 255), max(int(w / 60), 1))
    d.pieslice((cx - w * 0.21, h * 0.035, cx + w * 0.21, h * 0.17), 180, 360, (150, 44, 36, 255))
    d.rectangle((cx - w * 0.015, 0, cx + w * 0.015, h * 0.05), (60, 56, 56, 255))
    d.rectangle((cx - w * 0.05, h * 0.93, cx + w * 0.05, h), (44, 38, 38, 255))


def boat(d, w, h, hull=(188, 60, 44)):
    d.polygon([(0, h * 0.62), (w, h * 0.55), (w * 0.88, h), (w * 0.10, h)], hull + (255,))
    d.polygon([(0, h * 0.62), (w, h * 0.55), (w * 0.99, h * 0.64), (w * 0.02, h * 0.70)], (238, 232, 220, 255))
    d.rectangle((w * 0.22, h * 0.30, w * 0.48, h * 0.62), (236, 232, 224, 255))
    d.rectangle((w * 0.25, h * 0.36, w * 0.45, h * 0.47), (44, 60, 74, 255))
    d.rectangle((w * 0.20, h * 0.26, w * 0.50, h * 0.31), (120, 60, 46, 255))
    d.line((w * 0.60, h * 0.57, w * 0.60, 0), (70, 62, 56, 255), max(int(w / 50), 1))
    d.line((w * 0.60, h * 0.03, w * 0.97, h * 0.55), (70, 62, 56, 255), max(int(w / 90), 1))


Scene.lamp = 1.0


class Light(Coast):
    """The lighthouse at Kelda Point."""

    head, stacks = (-420.0, 60.0), ((46, 210, 38, 17), (18, 225, 25, 9), (150, 600, 20, 22))
    beam = 0.0

    def sprites(self, view, img, depth):
        img = stamp(img, depth, view, 46, 208, (9.5, 25, 12.0), lighthouse)
        return img

    def after(self, view, img, depth):
        if not self.beam:
            return img
        k = view["focal"] / 208
        x, y = view["w"] / 2 + (46 - self.at[0]) * k, view["horizon"] + (self.eye - 12.0 - 25 * 0.845) * k
        yy, xx = np.mgrid[0 : view["h"], 0 : view["w"]].astype(F)
        dx, dy = xx - x, yy - y
        r = np.sqrt(dx * dx + dy * dy) + 1
        lamp = np.exp(-((r / (1.7 * k)) ** 2)) * 2.4 + np.exp(-r / (9 * k)) * 0.35
        ray = np.exp(-(((dy + np.abs(dx) * 0.05) / (0.8 * k + np.abs(dx) * 0.05)) ** 2)) * np.exp(-np.abs(dx) / (70 * k)) * 0.38
        return img + rgb("ffe0a0") * ((lamp + ray) * self.beam)[..., None]
