"""Pictures that are not photos: the logo, covers, a screenshot, a receipt, an animation, and still lifes."""

import io
import math
import struct
from datetime import timedelta

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

from .core import DT, T, place, put, rng, stamp
from .isles import paper, sheet, svg, without
from .letters import font
from .scene import Noise, develop, finish, mix, rgb, smooth

S = "Documents/Studio/"
INK, TERN, RUST, SHORE = (58, 50, 42), (38, 84, 124), (190, 92, 62), (244, 241, 230)
BIRD = "M0 38C22 26 38 34 48 56C60 30 80 18 100 22C82 28 68 44 60 66C66 74 74 80 86 88C70 86 60 82 53 74C49 78 44 79 38 77L28 79L39 71C40 54 24 40 0 38Z"


def bird(size, colour, pad=0.12):
    """The tern of the logo, from the same curves as the SVG."""
    k = 4
    im = Image.new("L", (size * k, size * k))
    pts, at, i = [], (0, 38), 0
    curves = [((22, 26), (38, 34), (48, 56)), ((60, 30), (80, 18), (100, 22)), ((82, 28), (68, 44), (60, 66)), ((66, 74), (74, 80), (86, 88)), ((70, 86), (60, 82), (53, 74)), ((49, 78), (44, 79), (38, 77)), ((28, 79),), ((39, 71),), ((40, 54), (24, 40), (0, 38))]
    for c in curves:
        if len(c) == 1:
            pts.append(c[0])
        else:
            for t in np.linspace(0, 1, 24):
                pts.append(tuple((1 - t) ** 3 * a + 3 * (1 - t) ** 2 * t * b + 3 * (1 - t) * t * t * d + t**3 * e for a, b, d, e in zip(at, *c)))
        at = c[-1]
        i += 1
    s = size * k * (1 - 2 * pad) / 100
    ImageDraw.Draw(im).polygon([(size * k * pad + x * s, size * k * pad + (y - 3) * s) for x, y in pts], fill=255)
    out = Image.new("RGBA", (size, size), (*colour, 0))
    out.putalpha(im.resize((size, size), Image.LANCZOS))
    return out


def badge(size):
    """The bird on a round blue ground with rings like contours."""
    k = 3
    n = size * k
    im = Image.new("RGBA", (n, n))
    d = ImageDraw.Draw(im)
    d.rounded_rectangle((0, 0, n - 1, n - 1), n * 0.225, fill=(*TERN, 255))
    for i in range(7):
        r = n * (0.62 - i * 0.075)
        d.ellipse((n * 0.62 - r, n * 0.72 - r * 0.8, n * 0.62 + r, n * 0.72 + r * 0.8), outline=(255, 255, 255, 34), width=max(n // 130, 1))
    b = bird(size, (255, 255, 255), 0.16).resize((n, n), Image.LANCZOS)
    im.alpha_composite(b)
    mask = Image.new("L", (n, n))
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, n - 1, n - 1), n * 0.225, fill=255)
    im.putalpha(mask)
    return im.resize((size, size), Image.LANCZOS)


def save(im, path, when, kind=None, **more):
    p = place(path)
    im.save(p, kind, **more)
    stamp(p, when)
    return p


def brand():
    B = S + "Brand/"
    put(B + "logo.svg", f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" role="img" aria-label="Ternhollow">\n  <path fill="#26547c" d="{BIRD}"/>\n</svg>\n', "2024-01-15 11:00")
    save(bird(1024, TERN), B + "logo.png", "2024-01-15 11:04")
    save(badge(1024), B + "icon.icns", "2024-03-02 16:21", "ICNS")
    save(badge(256), "Projects/ternhollow-site/favicon.ico", "2024-03-02 16:22", "ICO", sizes=[(16, 16), (32, 32), (48, 48), (256, 256)])
    word = Image.new("RGB", (1600, 520), SHORE)
    word.paste(b := bird(360, TERN), (110, 80), b)
    ImageDraw.Draw(word).text((500, 258), "Ternhollow", font=font("title", 190), fill=INK, anchor="lm")
    save(word, B + "logo with name.bmp", "2024-01-15 11:20")
    save(word.resize((400, 130)), B + "Colour proof.ppm", "2024-01-15 11:25", "PPM")
    save(b.getchannel("A"), B + "Logo mask.pgm", "2024-01-15 11:26", "PPM")
    psd(poster(), B + "Poster, open studio.psd", "2026-01-16 15:44")


def psd(im, path, when):
    """A flat Photoshop file, which is little more than its pixels."""
    im = im.convert("RGB")
    w, h = im.size
    planes = np.asarray(im).transpose(2, 0, 1).tobytes()
    head = b"8BPS" + struct.pack(">H6xHIIHH", 1, 3, h, w, 8, 3)
    res = b"8BIM" + struct.pack(">HHI", 1005, 0, 16) + struct.pack(">IHHIHH", 150 << 16, 1, 1, 150 << 16, 1, 1)
    put(path, head + struct.pack(">I", 0) + struct.pack(">I", len(res)) + res + struct.pack(">I", 0) + b"\0\0" + planes, when)


def poster():
    """An evening for the public, with contour lines that make a hill."""
    w, h = 1200, 1700
    y, x = np.mgrid[0:h, 0:w].astype(np.float32)
    n = Noise(77)
    f = 1.25 - np.hypot((x - 640) / 900, (y - 1080) / 860) + 0.34 * n.fbm(x / 520, y / 520, 5)
    bands = np.floor(np.clip(f, 0, 1.6) * 14) / 14
    a = mix(np.array([28, 42, 58], np.float32), np.array([216, 180, 90], np.float32), np.clip(bands / 1.2, 0, 1)[..., None] ** 1.5)
    edge = np.abs(np.clip(f, 0, 1.6) * 14 % 1 - 0.5) > 0.475
    a = np.where(edge[..., None], a * 0.72, a)
    im = Image.fromarray(a.astype(np.uint8))
    d = ImageDraw.Draw(im)
    d.text((90, 110), "Open", font=font("title", 230), fill=(250, 244, 226))
    d.text((90, 320), "studio", font=font("title", 230), fill=(250, 244, 226))
    d.text((98, 1430), T("{{2026-01-30|%A, %-d %B}}  ·  from 17:00"), font=font("medium", 46), fill=(250, 244, 226))
    d.text((98, 1500), "14 Ropewalk Lane. Maps, soup, and a plotter that draws you home.", font=font("sans", 34), fill=(236, 226, 200))
    im.paste(b := bird(170, (250, 244, 226)), (940, 130), b)
    return im


def cover(kind):
    """Three covers for the atlas."""
    w, h = 1000, 1250
    base = sheet(2100, "night" if kind == 0 else "day", title=None, border=False, labels=False, ferry=False)
    im = base.crop((500, 100, 1540, 1400)).resize((w, h), Image.LANCZOS)
    d = ImageDraw.Draw(im, "RGBA")
    if kind == 0:
        d.rectangle((0, 0, w, h), fill=(10, 18, 32, 70))
        for i in range(260):
            r = rng(f"star{i}")
            x, y, s = r.random() * w, r.random() * h, r.random() ** 3 * 2.4 + 0.4
            d.ellipse((x - s, y - s, x + s, y + s), fill=(255, 250, 230, int(60 + r.random() * 170)))
        d.text((w / 2, 200), "The Skerrow Isles", font=font("title", 112), fill=(250, 238, 208), anchor="mm")
        d.text((w / 2, 300), "AN ATLAS", font=font("medium", 34), fill=(250, 238, 208), anchor="mm")
        d.text((w / 2, h - 90), "Ternhollow", font=font("title", 40), fill=(250, 238, 208), anchor="mm")
    elif kind == 1:
        d.rectangle((0, 0, w, 330), fill=(250, 247, 236, 255))
        d.text((70, 90), "Skerrow Isles", font=font("title", 130), fill=INK)
        d.text((76, 240), "Atlas", font=font("italic", 54), fill=RUST)
    else:
        im = Image.new("RGB", (w, h), (232, 220, 190))
        d = ImageDraw.Draw(im, "RGBA")
        for i in range(24):
            r = 60 + i * 26
            pts = [(500 + math.cos(a) * r * (1 + 0.10 * math.sin(3 * a + i * 0.2) + 0.05 * math.sin(7 * a - i * 0.35)), 760 + math.sin(a) * r * (0.8 + 0.08 * math.cos(2 * a + i * 0.12))) for a in np.linspace(0, 2 * math.pi, 300)]
            d.line(pts, fill=(*TERN, 235 - i * 8), width=5)
        im.paste(b := bird(300, RUST), (350, 610), b)
        d.text((w / 2, 170), "The Skerrow Isles", font=font("title", 104), fill=INK, anchor="mm")
    return im


def covers():
    A = S + "Projects/Atlas/Covers/"
    sheet_ = Image.new("RGB", (2400, 1180), (238, 236, 230))
    d = ImageDraw.Draw(sheet_)
    for i, name in enumerate(("A, night", "B, paper", "C, contours")):
        im = cover(i)
        save(im, f"{A}Cover {name}.{('png', 'png', 'webp')[i]}", f"2026-12-1{4 + i} 16:0{i}", **({"quality": 92} if i == 2 else {}))
        small = im.resize((680, 850), Image.LANCZOS)
        x = 90 + i * 770
        shadow = Image.new("L", (760, 930))
        ImageDraw.Draw(shadow).rectangle((40, 40, 720, 890), fill=110)
        sheet_.paste((90, 86, 78), (x - 30, 110), shadow.filter(ImageFilter.GaussianBlur(18)))
        sheet_.paste(small, (x, 130))
        d.text((x + 340, 1070), name, font=font("medium", 38), fill=INK, anchor="mm")
    save(sheet_, "Desktop/atlas covers.png", "2026-12-17 16:31")
    save(cover(0).filter(ImageFilter.UnsharpMask(2, 60)), A + "Cover A, night (for print).tiff", "2026-12-17 16:40", compression="tiff_lzw", dpi=(300, 300))
    save(cover(0).resize((800, 1000)), "Downloads/cover-final-FINAL.avif", "2026-12-17 18:02", quality=78)


def receipt():
    """A receipt on a table, lit from the left. There is text in it to find."""
    lines = [("THE CORNER HOUSE", ""), ("Pier Street 2, Port Averil", ""), ("", ""), ("2 Flat white", "7.60"), ("1 Tea, lapsang", "3.20"), ("2 Cinnamon bun", "6.40"), ("1 Soup of the day", "7.90"), ("", ""), ("Sum", "25.10"), ("VAT 20 % in it", "4.18"), ("Card", "25.10"), ("", ""), ("Table 4", T("{{2026-12-16|%-d %b %Y}}, 12:47")), ("", ""), ("Thank you and mind the step!", "")]
    w, h = 760, 1180
    im = Image.new("RGB", (w, h), (250, 248, 242))
    d = ImageDraw.Draw(im)
    y = 80
    for i, (a, b) in enumerate(lines):
        big = i == 0 or a == "Sum"
        f = font("mono", 44 if big else 32)
        if b:
            d.text((70, y), a, font=f, fill=(44, 42, 48))
            d.text((w - 70, y), b, font=f, fill=(44, 42, 48), anchor="ra")
        else:
            d.text((w / 2, y), a, font=f, fill=(44, 42, 48), anchor="ma")
        if a == "Soup" or b == "7.90":
            d.line((70, y + 62, w - 70, y + 62), fill=(120, 118, 120), width=2)
        y += 74 if big else 64
    n = Noise(5)
    W, H = 1600, 2000
    yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
    grain = n.fbm(xx / 900, yy / 26, 6, 0.6) + 0.5 * n.fbm(xx / 260, yy / 7, 3)
    wood = mix(rgb("6e4a2f"), rgb("a87c50"), np.clip(0.5 + grain * 0.9, 0, 1)[..., None])
    wood = np.where((yy % 520 < 5)[..., None], wood * 0.35, wood)
    table = Image.fromarray((np.clip(wood, 0, 1) ** (1 / 2.2) * 255).astype(np.uint8))
    turn = im.convert("RGBA").rotate(-7, resample=Image.BICUBIC, expand=True)
    at = ((W - turn.width) // 2 - 30, (H - turn.height) // 2)
    shadow = Image.new("L", (W, H))
    shadow.paste(turn.getchannel("A").point(lambda v: v * 0.62), (at[0] + 22, at[1] + 26))
    table.paste((14, 9, 5), (0, 0), shadow.filter(ImageFilter.GaussianBlur(20)))
    table.paste(turn, at, turn)
    a = np.asarray(table, np.float32) / 255
    curl = 1 - 0.10 * np.exp(-(((yy - 1010 - xx * 0.12) / 46) ** 2)) * (np.abs(xx - 770) < 420)
    light = 1.10 - 0.46 * (xx / W) ** 1.2 - 0.14 * (yy / H)
    a = np.clip(a * (light * curl)[..., None] * np.array([1.03, 0.99, 0.92], np.float32), 0, 1)
    out = Image.fromarray((a * 255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(0.7))
    from .photos import PHONE, exif

    im = Image.fromarray(finish(np.asarray(out), 3, 0.014))
    save(im, "Desktop/receipt.jpg", "2026-12-16 13:02", quality=90, exif=exif(PHONE, "2026-12-16 13:01:12", None, 0, 1 / 90, "", im.size))
    ledger = im.resize((800, 1000), Image.LANCZOS)
    save(ledger, S + "Finance/Receipts/{{2026-12-16}} Corner House.jp2", "2026-12-16 18:20", "JPEG2000", quality_mode="dB", quality_layers=[42])


def screenshot():
    """The page of the tide gauges in a browser, as it looked in the storm."""
    from .tides import hours_of, predicted

    w, h = 2560, 1600
    im = Image.new("RGB", (w, h), (246, 248, 249))
    d = ImageDraw.Draw(im)
    d.rectangle((0, 0, w, 88), fill=(232, 235, 238))
    for i, c in enumerate(((236, 106, 94), (244, 190, 80), (98, 197, 85))):
        d.ellipse((34 + i * 42, 32, 58 + i * 42, 56), fill=c)
    d.rounded_rectangle((760, 20, 1800, 68), 14, fill=(255, 255, 255))
    d.text((1280, 44), "tidewatch.example", font=font("sans", 28), fill=(90, 96, 104), anchor="mm")
    d.rectangle((0, 88, 420, h), fill=(28, 42, 58))
    im.paste(b := bird(90, (255, 255, 255)), (40, 120), b)
    d.text((140, 166), "tidewatch", font=font("medium", 42), fill=(255, 255, 255), anchor="lm")
    for i, (t, on) in enumerate((("Overview", 0), ("Port Averil", 0), ("Brannoch", 0), ("Little Sorrel", 0), ("Kelda Point", 1), ("Alerts", 0), ("Settings", 0))):
        y = 280 + i * 78
        if on:
            d.rounded_rectangle((24, y - 32, 396, y + 32), 14, fill=(52, 72, 96))
        d.text((60, y), t, font=font("medium" if on else "sans", 30), fill=(255, 255, 255) if on else (176, 190, 206), anchor="lm")
    d.text((500, 160), "Kelda Point", font=font("bold", 64), fill=(28, 42, 58))
    d.text((502, 250), T("{{2026-12-05|%A, %-d %B %Y}}, 03:20 UTC"), font=font("sans", 32), fill=(110, 120, 130))
    d.rounded_rectangle((1960, 170, 2460, 250), 40, fill=(248, 225, 218))
    d.text((2210, 210), "Surge alert, 1.03 m", font=font("medium", 34), fill=(160, 58, 34), anchor="mm")
    start = DT("2026-12-04 00:00")
    t = hours_of(start) + np.arange(0, 48, 1 / 6)
    tide = predicted("KEL", t)
    surge = 1.03 * np.exp(-(((np.arange(0, 48, 1 / 6) - 27.33) / 7.65) ** 2))
    now = int(27.33 * 6)
    level = tide + surge
    for i, (k, v, c) in enumerate((("Water level", f"{level[now]:.2f} m", TERN), ("Tide alone", f"{tide[now]:.2f} m", (120, 130, 140)), ("Surge", "1.03 m", RUST), ("Wind", "41 m/s, W", (28, 42, 58)))):
        x = 500 + i * 500
        d.rounded_rectangle((x, 330, x + 460, 520), 22, fill=(255, 255, 255), outline=(222, 227, 231), width=2)
        d.text((x + 34, 360), k, font=font("sans", 28), fill=(110, 120, 130))
        d.text((x + 32, 408), v, font=font("bold", 60), fill=c)
    x0, y0, x1, y1 = 500, 580, 2460, 1500
    d.rounded_rectangle((x0, y0, x1, y1), 22, fill=(255, 255, 255), outline=(222, 227, 231), width=2)
    tx, ty = lambda i: x0 + 110 + i / len(t) * (x1 - x0 - 160), lambda v: y1 - 110 - v / 5 * (y1 - y0 - 190)
    for m in range(6):
        d.line((tx(0), ty(m), x1 - 50, ty(m)), fill=(232, 236, 239), width=2)
        d.text((tx(0) - 20, ty(m)), f"{m} m", font=font("sans", 24), fill=(130, 140, 150), anchor="rm")
    for hr in range(0, 48, 6):
        d.text((tx(hr * 6), y1 - 70), (start + timedelta(hours=hr)).strftime("%a %H:%M" if hr % 24 == 0 else "%H:%M"), font=font("sans", 24), fill=(130, 140, 150), anchor="mm")
    d.polygon([(tx(i), ty(level[i])) for i in range(now + 1)] + [(tx(i), ty(tide[i])) for i in range(now, -1, -1)], fill=(248, 219, 208))
    d.line([(tx(i), ty(v)) for i, v in enumerate(tide)], fill=(168, 178, 188), width=5, joint="curve")
    d.line([(tx(i), ty(level[i])) for i in range(now + 1)], fill=TERN, width=8, joint="curve")
    d.line((tx(now), ty(5), tx(now), ty(0)), fill=RUST, width=3)
    d.ellipse((tx(now) - 14, ty(level[now]) - 14, tx(now) + 14, ty(level[now]) + 14), fill=RUST, outline=(255, 255, 255), width=4)
    save(im, "Desktop/Screenshot {{2026-12-05}} at 04.20.31.png", "2026-12-05 04:20:31")


def tide_gif():
    """A day of the tide as a loop: the flats at low water, and then the sea again."""
    from .isles import HIGH, WIDE, heights

    h = heights(1400)
    m, n = h.shape
    a, b, c, d_ = int(17.2 / HIGH * m), int(30.0 / HIGH * m), int(26.5 / WIDE * n), int(44.5 / WIDE * n)
    part = np.asarray(Image.fromarray(h[a:b, c:d_]).resize((720, 512), Image.BICUBIC), np.float32)
    noise = Noise(3)
    y, x = np.mgrid[0:512, 0:720].astype(np.float32)
    part = part * 0.16 + noise.fbm(x / 60, y / 60, 6, 0.55) * 1.7
    base = np.asarray(sheet(1400, title=None, border=False, labels=False, ferry=False).crop((c, a, d_, b)).resize((720, 512), Image.LANCZOS), np.float32)
    frames = []
    for i in range(48):
        level = 2.2 * math.cos(i / 48 * 2 * math.pi)
        wet = smooth(-0.12, 0.12, level - part)[..., None]
        depth = np.clip((level - part) / 9, 0, 1)[..., None]
        flats = np.where((part < 2.6)[..., None], np.array([206, 190, 150], np.float32) * (1 + 0.10 * noise.fbm(x / 9, y / 9, 3))[..., None], base)
        sea = mix(np.array([164, 204, 214], np.float32), np.array([92, 146, 172], np.float32), depth**0.6)
        f = Image.fromarray(np.clip(mix(flats, sea, wet), 0, 255).astype(np.uint8))
        dd = ImageDraw.Draw(f)
        dd.rounded_rectangle((20, 20, 214, 78), 12, fill=(28, 42, 58))
        dd.text((117, 49), f"{int(i / 48 * 12.4):02}:{int(i / 48 * 12.4 * 60 % 60):02}   {level + 2.6:.1f} m", font=font("medium", 24), fill=(255, 255, 255), anchor="mm")
        frames.append(f.quantize(96, dither=Image.Dither.NONE))
    p = place("Pictures/For the website/tide.gif")
    frames[0].save(p, save_all=True, append_images=frames[1:], duration=70, loop=0, optimize=False)
    stamp(p, "2026-08-13 14:20")


def page_preview(title, lines, image=None):
    im = Image.new("RGB", (1240, 1754), (255, 255, 255))
    d = ImageDraw.Draw(im)
    y = 150
    if image:
        im.paste(image.resize((1000, 667), Image.LANCZOS), (120, 120))
        y = 860
    d.text((120, y), title, font=font("title", 74), fill=TERN)
    y += 130
    for ln in lines:
        d.text((120, y), ln, font=font("serif", 36), fill=INK)
        y += 62
    return im


# A cup of coffee on a map, drawn by walking along each ray of light.

def still(w=1800, h=1200, extra=1):
    W, H = w * extra, h * extra
    top = np.asarray(paper(sheet(2600, title=None, ferry=True)), np.float32) / 255
    top = top**2.2
    F = np.float32
    eye, look = np.array([0.4, 6.4, -6.6], F), np.array([0.15, 0.35, 0.2], F)
    fwd = (look - eye) / np.linalg.norm(look - eye)
    right = np.cross(np.array([0, 1, 0], F), fwd)
    right /= np.linalg.norm(right)
    up = np.cross(fwd, right)
    yy, xx = np.mgrid[0:H, 0:W].astype(F)
    u, v = (xx - W / 2) / H * 0.92, (H / 2 - yy) / H * 0.92
    ray = fwd + u[..., None] * right + v[..., None] * up
    ray = (ray / np.linalg.norm(ray, axis=-1, keepdims=True)).astype(F)
    cup, saucer = np.array([-0.75, 0, 0.5], F), np.array([-0.75, 0, 0.5], F)

    def parts(p):
        q = p - cup
        r = np.hypot(q[..., 0], q[..., 2])
        y = q[..., 1]
        radius = 0.86 + 0.22 * smooth(0.15, 1.35, y)
        wall = np.maximum(np.abs(r - radius) - 0.045, np.maximum(0.16 - y, y - 1.42)) * 0.8 - 0.02
        floor = np.maximum(r - 0.88, np.abs(y - 0.2) - 0.05)
        shape = np.minimum(wall, floor)
        hx, hy, hz = q[..., 0] * 0.80 + q[..., 2] * 0.6, y - 0.82, -q[..., 0] * 0.6 + q[..., 2] * 0.80
        ring = np.hypot(np.hypot((hx - 1.12) * 1.0, hy) - 0.36, hz) - 0.075
        shape = np.minimum(shape, np.maximum(ring, 1.02 - hx))
        coffee = np.maximum(r - (radius - 0.03), np.abs(y - 1.20) - 0.02)
        rs = np.hypot(p[..., 0] - saucer[0], p[..., 2] - saucer[2])
        plate = np.maximum(np.abs(p[..., 1] - 0.06 - 0.11 * smooth(0.9, 1.75, rs)) - 0.035, rs - 1.78) * 0.8 - 0.01
        a, b = np.array([1.35, 0.115, -1.7], F), np.array([3.05, 0.115, 0.7], F)
        ab = b - a
        t = np.clip(((p - a) @ ab) / (ab @ ab), 0, 1)
        d = np.linalg.norm(p - a - t[..., None] * ab, axis=-1)
        pencil = d - 0.115 * smooth(0.0, 0.13, t) - 0.004
        return shape, coffee, plate, pencil * 0.8, t

    def field(p):
        a, b, c, d, _ = parts(p)
        return np.minimum(np.minimum(a, b), np.minimum(c, d))

    floor_t = -eye[1] / ray[..., 1]
    t = np.full((H, W), 5.0, F)
    going = np.ones((H, W), bool)
    for _ in range(80):
        p = eye + ray[going] * t[going][:, None]
        step = field(p)
        t[going] += step
        idx = np.nonzero(going)
        stop = (step < 0.0012) | (t[going] > floor_t[going])
        going[idx[0][stop], idx[1][stop]] = False
        if not going.any():
            break
    ground = t >= floor_t - 1e-3
    t = np.minimum(t, floor_t)
    p = eye + ray * t[..., None]
    e = 0.0025
    n = np.zeros_like(p)
    q = p[~ground]
    n[~ground] = np.stack([field(q + np.array(o, F) * e) - field(q - np.array(o, F) * e) for o in ((1, 0, 0), (0, 1, 0), (0, 0, 1))], -1)
    n[ground] = (0, 1, 0)
    n /= np.maximum(np.linalg.norm(n, axis=-1, keepdims=True), 1e-6)
    light = np.array([-0.62, 0.62, 0.48], F)
    light /= np.linalg.norm(light)
    shade = np.ones((H, W), F)
    s = np.full((H, W), 0.03, F)
    start = p + n * 0.012
    for _ in range(36):
        d = field(start + light * s[..., None])
        shade = np.minimum(shade, np.clip(9 * d / s, 0, 1))
        s += np.clip(d, 0.02, 0.25)
    occ = np.ones((H, W), F)
    for k in (0.08, 0.2, 0.45):
        occ -= np.clip(k - np.minimum(field(p + n * k), p[..., 1] + n[..., 1] * k), 0, 1) * (0.55 / k) * 0.32
    a, b, c, dd, along = parts(p)
    albedo = np.zeros_like(p)
    mu, mv = p[..., 0] * 0.96 + p[..., 2] * 0.28, -p[..., 0] * 0.28 + p[..., 2] * 0.96
    px = np.clip((mu / 9.2 + 0.52) * top.shape[1], 0, top.shape[1] - 1).astype(int)
    py = np.clip((0.52 - mv / 6.13) * top.shape[0], 0, top.shape[0] - 1).astype(int)
    albedo[:] = top[py, px]
    off = (np.abs(mu / 9.2 + 0.02) > 0.5) | (np.abs(mv / 6.13 - 0.02) > 0.5)
    fibre = Noise(5)
    grain = fibre.fbm(p[..., 0] * 0.5, p[..., 2] * 9, 6, 0.6) + 0.5 * fibre.fbm(p[..., 0] * 1.6, p[..., 2] * 34, 3)
    wood = mix(rgb("5a3a24"), rgb("94683f"), np.clip(0.5 + grain * 0.8, 0, 1)[..., None])
    wood = np.where((np.abs(p[..., 2] * 0.42 % 1) < 0.012)[..., None], wood * 0.3, wood)
    albedo[off] = wood[off]
    nearest = np.argmin(np.stack([a, b, c, dd], -1), -1)
    glaze = rgb("e9e4d8") * 0.95
    noise = Noise(12)
    y = p[..., 1]
    for i, colour in enumerate((glaze, rgb("2a150b"), glaze, rgb("c8963c"))):
        albedo[~ground & (nearest == i)] = colour
    blue = ~ground & (nearest == 0) & (np.abs(y - 1.26) < 0.035)
    albedo[blue] = rgb("26547c")
    rs = np.hypot(p[..., 0] - saucer[0], p[..., 2] - saucer[2])
    albedo[~ground & (nearest == 2) & (np.abs(rs - 1.66) < 0.03)] = rgb("26547c")
    pen = ~ground & (nearest == 3)
    albedo[pen & (along < 0.13)] = rgb("d9b98c")
    albedo[pen & (along < 0.045)] = rgb("2b2b2e")
    albedo[pen & (along > 0.93)] = rgb("b5544a")
    cream = ~ground & (nearest == 1)
    rc = np.hypot(p[..., 0] - cup[0], p[..., 2] - cup[2])
    swirl = noise.fbm(p[..., 0] * 3 + 4, p[..., 2] * 3, 4) + 0.6 * np.sin(np.arctan2(p[..., 2] - cup[2], p[..., 0] - cup[0]) * 2 + rc * 7)
    milk = smooth(0.15, 0.7, swirl) * smooth(0.95, 0.5, rc)
    albedo[cream] = mix(albedo, np.broadcast_to(rgb("c99a6b"), albedo.shape), (milk * 0.75)[..., None])[cream]
    face = np.clip(n @ light, 0, 1)
    sky = 0.5 + 0.5 * n[..., 1]
    out = albedo * ((rgb("ffdcb0") * 2.5) * (face * shade)[..., None] + (rgb("a9c0e0") * 0.62) * (sky * np.clip(occ, 0.1, 1))[..., None])
    half = light - ray
    half /= np.linalg.norm(half, axis=-1, keepdims=True)
    gloss = np.clip((n * half).sum(-1), 0, 1)
    shine = np.where(ground, 0.0, np.where(nearest == 3, 0.25, 1.0))
    out += (rgb("fff0dc") * 1.7) * (gloss**220 * shine * shade)[..., None] + (rgb("cfe0f5") * 0.10) * ((1 - np.clip(-(ray * n).sum(-1), 0, 1)) ** 4 * shine)[..., None]
    img = develop(out.astype(F), 0.92, 0.01)
    if extra > 1:
        img = np.asarray(Image.fromarray(img).resize((w, h), Image.LANCZOS))
    soft = np.asarray(Image.fromarray(img).filter(ImageFilter.GaussianBlur(w / 420)), F)
    yy = np.linspace(0, 1, h, dtype=F)[:, None, None]
    away = smooth(0.30, 0.0, yy) + smooth(0.86, 1.0, yy) * 0.6
    return Image.fromarray(finish(mix(img.astype(F), soft, away).astype(np.uint8), 8, 0.010))


def coffee():
    from .photos import CAMERA, exif

    im = still(1800, 1200, 2)
    save(im, "Pictures/For the website/Coffee and Averil.jpg", "2026-08-13 10:12", quality=93, exif=exif(CAMERA, "2026-08-13 10:11:58", None, 12, 1 / 125, "For the About page", im.size))


def maps():
    """Finished maps, large and in lines."""
    A = S + "Projects/Atlas/"
    day = sheet(3300)
    save(day, A + "Skerrow Isles, summer.png", "2026-11-24 15:10", dpi=(300, 300))
    save(sheet(3300, "night"), A + "Skerrow Isles, night.png", "2026-12-10 16:02", dpi=(300, 300))
    put(A + "Skerrow Isles.svg", svg(), "2026-11-24 15:12")
    # An old edition, for a comparison: one island short, and without the ferry to Kelda Point.
    with without(("The Hen", "The Chicks"), 3):
        im = sheet(3300, under=T("Draft of {{2026-10-14|%-d %B %Y}}"))
    save(im, A + "Skerrow Isles, summer (October draft).png", "2026-10-14 17:22", dpi=(300, 300))
    try:
        import pillow_jxl  # noqa: F401

        save(day.resize((1650, 1100), Image.LANCZOS), "Pictures/For the website/map.jxl", "2026-11-24 15:30", quality=90)
    except ImportError:
        print("  no JPEG XL: the package pillow-jxl-plugin is missing")
    save(sheet(2560, title=None, border=False, palette="night").crop((0, 53, 2560, 1653)), "Pictures/Wallpapers/Isles at night.png", "2026-12-10 16:30")


def album(kind, size=1200):
    """Covers for records that nobody has recorded, except here."""
    y, x = np.mgrid[0:size, 0:size].astype(np.float32) / size
    n = Noise(100 + kind)
    if kind == 0:  # Night Crossing: a ship's light on water
        a = mix(np.array([16, 26, 50], np.float32), np.array([52, 74, 118], np.float32), (y * 1.5).clip(0, 1)[..., None])
        sea = y > 0.58
        a = np.where(sea[..., None], np.array([12, 22, 42], np.float32) * (1.2 - 0.4 * y)[..., None], a)
        lane = np.exp(-(((x - 0.68 + 0.03 * n(y * 46, x * 3)) / (0.015 + (y - 0.58).clip(0) * 0.16)) ** 2)) * sea * (0.55 + 0.7 * n(x * 9, y * 90)).clip(0.05, 1)
        moon = np.hypot(x - 0.68, y - 0.40)
        a = a + np.array([255, 214, 150], np.float32) * (lane * 0.85 + smooth(0.083, 0.080, moon) + np.exp(-((moon / 0.24) ** 2)) * 0.28)[..., None]
        im = Image.fromarray(np.clip(a, 0, 255).astype(np.uint8))
        d = ImageDraw.Draw(im)
        s = size
        d.polygon([(0.20 * s, 0.560 * s), (0.44 * s, 0.560 * s), (0.42 * s, 0.592 * s), (0.225 * s, 0.592 * s)], fill=(8, 13, 26))
        d.rectangle((0.25 * s, 0.530 * s, 0.38 * s, 0.560 * s), fill=(8, 13, 26))
        d.rectangle((0.285 * s, 0.495 * s, 0.31 * s, 0.530 * s), fill=(8, 13, 26))
        for i in range(8):
            d.rectangle(((0.258 + i * 0.015) * s, 0.540 * s, (0.265 + i * 0.015) * s, 0.547 * s), fill=(255, 206, 120))
        d.text((0.07 * s, 0.07 * s), "THE SLOW FERRY", font=font("medium", s // 26), fill=(255, 232, 196))
        d.text((0.066 * s, 0.115 * s), "Night Crossing", font=font("title", s // 11), fill=(255, 244, 222))
        return im
    if kind == 1:  # Low Water: stripes of sand
        f = y * 9 + 1.4 * n.fbm(x * 2.2, y * 2.2, 4) + 0.12 * n(x * 40, y * 6)
        k = np.floor(f)
        cols = np.array([[233, 214, 176], [214, 160, 108], [190, 92, 62], [120, 62, 58], [66, 78, 98], [120, 150, 160], [214, 200, 170]], np.float32)
        a = cols[(k % 7).astype(int)] * (0.93 + 0.12 * (f - k))[..., None]
        im = Image.fromarray(np.clip(a, 0, 255).astype(np.uint8))
        d = ImageDraw.Draw(im)
        d.text((size * 0.07, size * 0.80), "Low Water", font=font("bold", size // 9), fill=(255, 250, 238))
        d.text((size * 0.075, size * 0.915), "Marram", font=font("sans", size // 24), fill=(255, 250, 238))
        return im
    a = np.full((size, size, 3), (236, 230, 214), np.float32)  # Field recordings
    im = Image.fromarray(a.astype(np.uint8))
    d = ImageDraw.Draw(im)
    for i in range(46):
        yy = size * (0.24 + i * 0.0145)
        pts = [(size * (0.1 + 0.8 * t), yy - size * 0.09 * max(0, float(n(t * 5 + i * 0.13, i * 0.21)) + 0.12) * math.exp(-(((t - 0.5) / 0.22) ** 2)) * 2.3) for t in np.linspace(0, 1, 220)]
        d.polygon([*pts, (size * 0.9, yy + size * 0.05), (size * 0.1, yy + size * 0.05)], fill=(236, 230, 214))
        d.line(pts, fill=TERN, width=max(size // 420, 2))
    d.text((size * 0.1, size * 0.08), "Kelda Point, recorded outside", font=font("medium", size // 26), fill=INK)
    return im


def tern_book_cover():
    """The cover of the book in Books."""
    w, h = 1000, 1500
    y, x = np.mgrid[0:h, 0:w].astype(np.float32)
    n = Noise(41)
    sky = mix(np.array([24, 34, 60], np.float32), np.array([214, 126, 84], np.float32), smooth(200, 1050, y)[..., None])
    for i in range(6):
        ridge = 900 + i * 95 + 120 * n.fbm(x / (420 - i * 40) + i * 5, np.full_like(x, i), 5) * (1 - i * 0.08)
        shade = np.array([112, 78, 88], np.float32) * (1 - i * 0.15) + np.array([6, 10, 24], np.float32) * i * 0.3
        sky = np.where((y > ridge)[..., None], shade, sky)
    beam = np.exp(-(((y - 610 - (x - 640) * -0.16) / (8 + np.abs(x - 640) * 0.10)) ** 2)) * (x < 640) * np.exp(-(640 - x) / 700)
    sky = sky + np.array([255, 224, 160], np.float32) * (beam * 0.6 + np.exp(-(np.hypot(x - 640, y - 610) / 46) ** 2))[..., None]
    im = Image.fromarray(np.clip(sky, 0, 255).astype(np.uint8))
    d = ImageDraw.Draw(im)
    d.polygon([(612, 640), (668, 640), (690, 1010), (590, 1010)], fill=(28, 26, 38))
    d.rectangle((604, 628, 676, 642), fill=(28, 26, 38))
    d.pieslice((612, 566, 668, 620), 180, 360, fill=(28, 26, 38))
    d.rectangle((620, 592, 660, 628), fill=(255, 236, 190))
    for i, t in enumerate(("The", "Lamplighter's", "Year")):
        d.text((80, 110 + i * 130), t, font=font("title", 134), fill=(255, 240, 214))
    d.text((84, 1390), "E. M. HOLLOWAY-PIKE", font=font("medium", 40), fill=(255, 226, 190))
    return im


def png(im):
    out = io.BytesIO()
    im.save(out, "PNG")
    return out.getvalue()
