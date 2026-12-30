"""Landscapes that look like photos: a height field, seen by a camera, with sun, haze, clouds and water.

For each column of the picture the ground is sampled at growing distances. The highest projected point so far says at which distance each
pixel meets the ground, so a picture takes seconds instead of the minutes of real ray tracing.
"""

import numpy as np
from PIL import Image, ImageFilter

F = np.float32


def smooth(a, b, x):
    t = np.clip((x - a) / (b - a), 0, 1)
    return t * t * (3 - 2 * t)


def mix(a, b, t):
    return a + (b - a) * t


def rgb(text):
    """A colour such as `d8a25e` in linear light."""
    return (np.array([int(text[i : i + 2], 16) for i in (0, 2, 4)], F) / 255) ** F(2.2)


class Noise:
    def __init__(self, seed):
        r = np.random.default_rng(seed)
        a = r.random((256, 256)).astype(F) * F(2 * np.pi)
        self.gx, self.gy = np.cos(a).ravel(), np.sin(a).ravel()
        self.value = r.random(65536).astype(F)

    def __call__(self, x, y):
        """Gradient noise, about -0.7 to 0.7."""
        x, y = np.broadcast_arrays(np.asarray(x, F), np.asarray(y, F))
        fx, fy = np.floor(x), np.floor(y)
        ix, iy = fx.astype(np.int32), fy.astype(np.int32)
        x, y = x - fx, y - fy
        u, v = x * x * x * (x * (x * 6 - 15) + 10), y * y * y * (y * (y * 6 - 15) + 10)

        def corner(dx, dy):
            i = ((ix + dx) & 255) + (((iy + dy) & 255) << 8)
            return self.gx[i] * (x - dx) + self.gy[i] * (y - dy)

        top = mix(corner(0, 0), corner(1, 0), u)
        return mix(top, mix(corner(0, 1), corner(1, 1), u), v)

    def cell(self, ix, iy, salt=0):
        """A number from 0 to 1 for each cell of a grid."""
        return self.value[((ix.astype(np.int32) + salt * 31) & 255) + (((iy.astype(np.int32) + salt * 57) & 255) << 8)]

    def fbm(self, x, y, octaves=5, gain=0.5, footprint=None, ridged=False):
        """Several octaves. `footprint` (one number for each row) leaves out those finer than what a pixel covers there."""
        total = np.zeros(np.broadcast_shapes(np.shape(x), np.shape(y)), F)
        x, y = np.broadcast_to(np.asarray(x, F), total.shape), np.broadcast_to(np.asarray(y, F), total.shape)
        amplitude, scale, weight = 1.0, 1.0, 1.0
        for o in range(octaves):
            rows = slice(None)
            if footprint is not None:
                n = int(np.searchsorted(footprint, 0.6 / scale))
                if n == 0:
                    break
                rows = slice(0, n)
            n = self(x[rows] * scale + o * 17.3, y[rows] * scale - o * 9.1)
            if ridged:
                n = 1 - np.abs(n) * 2.6
                n = n * n * weight
                weight = np.clip(n * 1.6, 0, 1)
                if footprint is not None and o + 1 < octaves:
                    weight = weight[: int(np.searchsorted(footprint, 0.6 / (scale * 2.03)))]
                n = n - 0.45
            total[rows] += n * F(amplitude)
            amplitude *= gain
            scale *= 2.03
        return total


class Scene:
    """What a kind of place looks like. Subclasses set the numbers and the ground."""

    eye = 12.0
    fov = 62.0
    pitch = 0.02  # how far below the middle the horizon is, as a part of the height
    yaw = 0.0
    at = (0.0, 0.0)
    near, far = 2.0, 14000.0
    steps = 1500
    sun = (0.35, 0.22)  # its direction: right of the view, and up, both in radians
    sun_colour = rgb("ffd9a8") * 3.2
    sky_low, sky_high = rgb("d9c7b0"), rgb("4f7fb5")
    glow = rgb("ffb070") * 1.2
    haze_colour = rgb("b9c4d0")
    haze = 1 / 9000.0
    ambient = rgb("8fb0d8") * 0.55
    cloud = 0.45
    cloud_scale = 1.0
    cloud_colour = rgb("fff3e6") * 1.15
    cloud_shade = rgb("8d9ab0") * 0.8
    water = None  # the height of the sea
    deep = rgb("12303c")
    ripple = 1.0
    exposure = 1.0
    stars = 0.0
    aurora = 0.0
    moon = None
    grain = 0.012
    warmth = 0.0
    seed = 1
    fine = None  # a range of distances to sample more finely, with its step

    def __init__(self, **changes):
        for k, v in changes.items():
            setattr(self, k, v)
        self.noise = Noise(self.seed)

    def ground(self, x, z, fp):
        raise NotImplementedError

    def paint(self, x, z, h, slope, fp):
        raise NotImplementedError

    def things(self, x, z, h):
        """Houses: raises the ground, and says which thing stands where."""
        return h, None

    def sprites(self, view, img, depth):
        return img

    # The sky, for directions `u` (right) and `v` (up) at distance 1.
    def sky(self, u, v, clouds=True):
        n = self.noise
        up = np.clip(v / np.sqrt(1 + u * u), -0.05, None)
        t = np.clip(up / 0.75, 0, 1) ** F(0.55)
        img = self.sky_low + (self.sky_high - self.sky_low) * t[..., None]
        su, sv = np.tan(self.sun[0]), np.tan(self.sun[1])
        d2 = (u - su) ** 2 + (v - sv) ** 2
        img = img + self.glow * (np.exp(-d2 / 0.05) * 0.55 + np.exp(-d2 / 0.4) * 0.45)[..., None]
        if self.stars:
            img = img + self.starry(u, v)
        if self.aurora:
            img = img + self.lights(u, v)
        cover = np.zeros(u.shape, F)
        if clouds and self.cloud > 0:
            height = np.maximum(v, 0.0) + 0.13
            s = 1.9 * self.cloud_scale
            cx, cz = u / height * s + self.at[0] * 1e-4 + self.drift, 1 / height * s
            warp = n(cx * 0.45 + 5, cz * 0.45) * 0.9
            fp = None
            base = n.fbm(cx + warp, cz * 1.15 + warp, 7, 0.55, fp)
            cover = smooth(0.16 - self.cloud * 0.55, 0.62 - self.cloud * 0.5, base)
            toward = n.fbm(cx + warp + su * 0.16, cz * 1.15 + warp - 0.10, 4, 0.52)
            lit = np.clip(0.55 + (base - toward) * 1.7 - cover * 0.18, 0, 1)
            colour = self.cloud_shade + (self.cloud_colour - self.cloud_shade) * lit[..., None]
            colour = colour + self.glow * (np.exp(-d2 / 0.18) * (1 - cover) * 1.2)[..., None]
            cover = cover * smooth(0.0, 0.05, v)
            far = smooth(0.30, 0.02, v)[..., None]
            colour = mix(colour, img, far * 0.55)
            img = mix(img, colour, (cover * 0.93)[..., None])
        if self.sun[1] > -0.02:
            disc = np.exp(-np.clip(d2 - 0.00016, 0, None) / 0.00012) * (1 - cover * 0.85)
            img = img + self.sun_colour * (disc * 6)[..., None]
        if self.moon:
            mu, mv, r = self.moon
            m2 = ((u - mu) ** 2 + (v - mv) ** 2) / r**2
            face = 0.8 + 0.35 * n.fbm((u - mu) / r * 1.6 + 3, (v - mv) / r * 1.6, 4)
            disc = smooth(1.03, 0.97, m2) * face * (1 - cover * 0.7)
            img = img + (rgb("fff4dc") * 1.6) * (disc + np.exp(-m2 / 26) * 0.10 + np.exp(-m2 / 5) * 0.12)[..., None]
        return img

    drift = 0.0

    def starry(self, u, v):
        h, w = u.shape
        r = np.random.default_rng(self.seed + 5)
        img = np.zeros((h, w, 3), F)
        count = int(5200 * self.stars * min(h * w / 9.6e5, 1.6))
        x, y = r.integers(1, w - 1, count), r.integers(1, h - 1, count)
        size = (r.pareto(1.9, count) * 0.16).clip(0.03, 3).astype(F)
        tint = np.stack([1 + r.normal(0, 0.14, count), np.ones(count), 1.05 + r.normal(0, 0.16, count)], 1).astype(F)
        for dx, dy, k in ((0, 0, 1), (1, 0, 0.35), (-1, 0, 0.35), (0, 1, 0.35), (0, -1, 0.35)):
            np.add.at(img, (y + dy, x + dx), tint * (size * k)[:, None])
        band = np.exp(-((v - 0.25 - u * 0.75) ** 2) / 0.035) * (0.55 + 1.1 * self.noise.fbm(u * 3, v * 3, 6, 0.6))
        return img + np.clip(band, 0, None)[..., None] * rgb("a9b4dc") * F(0.10 * self.stars)

    def lights(self, u, v):
        n, img = self.noise, 0
        for i, (base, colour) in enumerate(((0.10, "2fd890"), (0.20, "36c9a0"), (0.30, "7a58cf"))):
            path = base + 0.13 * n(u * 1.3 + i * 7, 0.5 * i + self.drift) + 0.05 * n(u * 4 + i, 3.1 + self.drift)
            up = v - path
            ray = 0.62 + 0.75 * n(u * 26 + i * 3, v * 0.8) + 0.3 * n(u * 70, i + 0.5)
            shape = smooth(-0.012, 0.02, up) * np.exp(-np.clip(up, 0, None) / (0.13 + 0.05 * i)) * np.clip(ray, 0.08, None)
            part = 0.30 + 1.9 * n(u * 1.1 + i * 4.4, 2.2 * i + self.drift)
            img = img + (shape * np.clip(part, 0, None))[..., None] * rgb(colour) * F(0.62 * self.aurora)
        return img

    def shadows(self, x, z):
        """Whether the sun reaches places of the ground, from a coarse map of the heights around."""
        far = min(self.far, 6000.0)
        side = 700
        gx = np.linspace(self.at[0] - far * 0.75, self.at[0] + far * 0.75, side, dtype=F)
        gz = np.linspace(self.at[1] - far * 0.1, self.at[1] + far, side, dtype=F)
        cell = gx[1] - gx[0]
        h = self.ground(gx[None, :], gz[:, None], np.full(side, cell * 0.8, F))
        if self.water is not None:
            h = np.maximum(h, self.water)
        a = self.sun[0] + self.yaw
        climb, light = max(np.tan(self.sun[1]), 0.02), np.ones_like(h)
        ii, jj = np.meshgrid(np.arange(side), np.arange(side), indexing="ij")
        for k in np.unique(np.geomspace(1, 160, 34).astype(int)):
            i = np.clip(ii + int(round(np.cos(a) * k * cell / (gz[1] - gz[0]))), 0, side - 1)
            j = np.clip(jj + int(round(np.sin(a) * k)), 0, side - 1)
            over = h[i, j] - (h + climb * k * cell)
            light = np.minimum(light, 1 - smooth(-0.004 * k * cell, 0.03 * k * cell + 1, over))
        px = np.clip((x - gx[0]) / cell, 0, side - 1.01)
        pz = np.clip((z - gz[0]) / (gz[1] - gz[0]), 0, side - 1.01)
        ix, iz = px.astype(np.int32), pz.astype(np.int32)
        fx, fz = px - ix, pz - iz
        return mix(mix(light[iz, ix], light[iz, ix + 1], fx), mix(light[iz + 1, ix], light[iz + 1, ix + 1], fx), fz)

    stand = 0.0

    def draw(self, w, h):
        """The picture in linear light."""
        if self.water is None:
            around = np.linspace(-30, 30, 9, dtype=F)
            here = self.ground(self.at[0] + around[None, :], self.at[1] + around[:, None], np.full(9, 5.0, F))
            self.stand = float(here.max())
        n = self.noise
        focal = w / 2 / np.tan(np.radians(self.fov) / 2)
        u = ((np.arange(w, dtype=F) + 0.5 - w / 2) / focal)[None, :]
        horizon = h * (0.5 - self.pitch)
        v = ((horizon - np.arange(h, dtype=F) - 0.5) / focal)[:, None]
        U, V = np.broadcast_to(u, (h, w)), np.broadcast_to(v, (h, w))
        img = self.sky(U, V).astype(F)
        dist = np.geomspace(self.near, self.far, self.steps)
        if self.fine:
            a, b, step = self.fine
            dist = np.sort(np.concatenate([dist[(dist < a) | (dist > b)], np.arange(a, b, step)]))
        dist = dist.astype(F)
        c, s = np.cos(self.yaw), np.sin(self.yaw)
        D = dist[:, None]
        X, Z = self.at[0] + D * (u * c + s), self.at[1] + D * (c - u * s)
        fp = np.maximum.accumulate(dist / focal * 1.2)
        H = self.ground(X, Z, fp).astype(F)
        base = float(self.water) if self.water is not None else None
        H, ids = self.things(X, Z, H)
        wet = H <= base if base is not None else np.zeros_like(H, bool)
        if base is not None:
            H = np.maximum(H, base)
        eye = self.eye + self.stand
        P = (H - eye) / D
        M = np.maximum.accumulate(P, axis=0)
        index = np.empty((h, w), np.int32)
        rows = v[:, 0]
        for x in range(w):
            index[:, x] = np.searchsorted(M[:, x], rows)
        hit = index < len(dist)
        i = np.minimum(index, len(dist) - 1)
        cols = np.broadcast_to(np.arange(w), (h, w))
        before = np.maximum(i - 1, 0)
        low, high = M[before, cols], P[i, cols]
        t = np.clip((V - low) / np.maximum(high - low, 1e-7), 0, 1)
        depth = mix(dist[before], dist[i], t)
        depth[~hit] = self.far * 4
        # Slopes of the ground, from the samples beside each other.
        dz = np.gradient(H, axis=0) / np.gradient(dist)[:, None]
        dx = np.gradient(H, axis=1) / (D * (u[0, 1] - u[0, 0]))
        dz = dz - dx * u  # along a ray X changes too
        nx, nz = -(dx * c + dz * s), -(dz * c - dx * s)
        yy, xx = np.nonzero(hit)
        ii, tt = i[yy, xx], t[yy, xx]
        bb = before[yy, xx]
        gx, gz = mix(nx[bb, xx], nx[ii, xx], tt), mix(nz[bb, xx], nz[ii, xx], tt)
        steep = np.sqrt(gx * gx + gz * gz)
        norm = 1 / np.sqrt(1 + steep * steep)
        d = depth[yy, xx]
        px, pz = mix(X[bb, xx], X[ii, xx], tt), mix(Z[bb, xx], Z[ii, xx], tt)
        ph = eye + V[yy, xx] * d
        sea = wet[ii, xx]
        a = self.sun[0] + self.yaw
        ce = np.cos(max(self.sun[1], 0.02))
        sun = np.array([np.sin(a) * ce, np.sin(max(self.sun[1], 0.02)), np.cos(a) * ce], F)
        facing = np.clip((gx * sun[0] + sun[1] + gz * sun[2]) * norm, 0, 1)
        colour = self.paint(px, pz, ph, steep, d / focal)
        light = self.shadows(px, pz) if self.sun[1] > 0 else np.zeros_like(d)
        up = 0.45 + 0.55 * norm
        shade = self.ambient * up[:, None] + self.sun_colour * (facing * light)[:, None]
        # Light that the sky around the sun throws on slopes that face it.
        shade = shade + self.glow * (0.16 * np.clip(0.5 + 0.5 * (gx * sun[0] + gz * sun[2]) * norm, 0, 1))[:, None]
        lit = colour * shade
        if ids is not None:
            who, was = ids[ii, xx], ids[bb, xx]
            lit = self.dress(lit, who, who != was, px, pz, ph, d, light)
        fog = 1 - np.exp(-(d * self.haze) ** 1.15)
        su, sv = np.tan(self.sun[0]), np.tan(self.sun[1])
        near_sun = np.exp(-((U[yy, xx] - su) ** 2 + (V[yy, xx] - sv) ** 2) / 0.35)
        hazy = self.haze_colour + self.glow * (0.45 * near_sun)[:, None]
        lit = mix(lit, hazy, fog[:, None])
        land = img.copy()
        dry = ~sea
        land[yy[dry], xx[dry]] = lit[dry]
        view = dict(focal=focal, horizon=horizon, w=w, h=h, scene=self)
        land = self.sprites(view, land, depth)
        if base is None:
            return land
        wy, wx, wd = yy[sea], xx[sea], d[sea]
        X2, Z2 = px[sea], pz[sea]
        foot = wd / focal
        r = np.zeros_like(wd)
        slope = np.zeros_like(wd)
        for k, (size, amp) in enumerate(((9.0, 0.5), (3.1, 0.4), (1.1, 0.34), (0.42, 0.26))):
            on = smooth(1.0, 0.15, foot * np.maximum(wd / eye, 1) * 0.12 / size)
            r += n(X2 / size + k * 7 + self.drift * 40, Z2 / size * 1.9 + self.drift * 25) * amp * on
            slope += n(X2 / size * 1.3 + k * 3, Z2 / size * 2.1 + 11 + self.drift * 30) * amp * on
        amount = 0.055 * self.ripple
        vy = V[wy, wx]
        mirror = -vy + np.abs(r) * amount * 1.5 + slope * amount * 0.4
        my = np.clip(horizon - mirror * focal, 0, h - 1).astype(np.int32)
        mx = np.clip(wx + slope * amount * focal * 0.35, 0, w - 1).astype(np.int32)
        # Below the horizon there is nothing to mirror but the ground itself, so the far shore stands in.
        reflect = land[np.minimum(my, int(horizon)), mx]
        high = horizon - mirror * focal < 0
        if high.any():
            tall = np.linspace(V[0, 0], V[0, 0] + h / focal, max(h // 4, 2), dtype=F)
            above = self.sky(np.broadcast_to(u[:, ::4], (len(tall), u[:, ::4].shape[1])), np.broadcast_to(tall[:, None], (len(tall), u[:, ::4].shape[1])))
            up_ = np.clip((mirror[high] - V[0, 0]) * focal / h * len(tall), 0, len(tall) - 1).astype(np.int32)
            reflect[high] = above[up_, np.minimum(mx[high] // 4, above.shape[1] - 1)]
        grazing = np.clip(-vy, 0.0, 1)
        fresnel = np.clip(0.05 + 0.95 * (1 - grazing / np.sqrt(1 + grazing**2) - np.abs(slope) * 0.12 * self.ripple) ** 4.5, 0, 1)
        body = self.deep * (0.8 + 0.5 * r)[:, None]
        water = mix(body, reflect, fresnel[:, None])
        glint = np.exp(-((U[wy, wx] - su + slope * 0.13) ** 2) / 0.006) * smooth(0.05, 0.42, r + slope * 0.5)
        water = water + self.sun_colour * (glint * 0.55 * self.ripple * (self.sun[1] > 0) * (1 - self.cloud * 0.5))[:, None]
        fog = 1 - np.exp(-(wd * self.haze) ** 1.15)
        water = mix(water, self.haze_colour + self.glow * (0.45 * near_sun[sea])[:, None], fog[:, None])
        shore = self.foam(X2, Z2, foot)
        if shore is not None:
            water = mix(water, (self.ambient + self.sun_colour * 0.35) * 0.95, shore[:, None])
        land[wy, wx] = water
        return self.after(view, land, depth)

    def after(self, view, img, depth):
        return img

    def foam(self, x, z, fp):
        return None

    def dress(self, lit, who, edge, x, z, y, d, light):
        return lit

    def picture(self, w, h, extra=1):
        """The finished picture. `extra` draws it larger first, for smooth edges."""
        img = self.draw(int(w * extra), int(h * extra))
        img = develop(img, self.exposure, self.warmth)
        if extra != 1:
            img = np.asarray(Image.fromarray(img).resize((w, h), Image.LANCZOS))
        return finish(img, self.seed, self.grain)


def blurred(img, radius):
    """A soft copy, made small for speed."""
    h, w = img.shape[:2]
    k = max(1, int(radius / 4))
    top = float(img.max()) or 1
    small = Image.fromarray((np.clip(img / top, 0, 1) ** 0.5 * 255).astype(np.uint8)).resize((max(w // k, 1), max(h // k, 1)), Image.BILINEAR)
    small = small.filter(ImageFilter.GaussianBlur(radius / k)).resize((w, h), Image.BICUBIC)
    return (np.asarray(small, F) / 255) ** 2 * top


def develop(img, exposure=1.0, warmth=0.0):
    """From linear light to a picture, as a camera does: glow around lights, a curve, and a little less light in the corners."""
    h, w = img.shape[:2]
    img = np.clip(img, 0, 24) * F(exposure)
    img = img + blurred(np.clip(img - 0.9, 0, 6), w / 60) * 0.35
    yy, xx = np.mgrid[-1 : 1 : h * 1j, -1 : 1 : w * 1j].astype(F)
    img = img * (1 - 0.17 * (xx * xx + yy * yy) ** 1.3)[..., None]
    img = img * np.array([1 + warmth, 1, 1 - warmth], F)
    x = img * 0.82
    img = (x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)
    img = np.clip(img, 0, 1) ** F(1 / 2.2)
    grey = img.mean(axis=2, keepdims=True)
    return (np.clip(grey + (img - grey) * 1.04, 0, 1) * 255).astype(np.uint8)


def finish(img, seed, grain=0.012):
    r = np.random.default_rng(seed)
    noise = r.normal(0, grain * 255, img.shape[:2]).astype(F)[..., None]
    a = img.astype(F)
    return np.clip(a + noise * (1.25 - a / 255) + 0.5, 0, 255).astype(np.uint8)
