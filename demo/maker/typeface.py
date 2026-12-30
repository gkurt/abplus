"""Ternhollow Sans, a typeface for names on maps. Its letters are lines of a pen, so its weight can be any."""

import io
import math
from datetime import datetime

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTCollection, TTFont
from fontTools.ttLib.tables.TupleVariation import TupleVariation

from .core import DT, put

CAP, X, DOWN = 700, 490, -190
WEIGHTS = {"thin": 40, "normal": 74, "heavy": 122}


def arc(cx, cy, rx, ry, a, b):
    n = max(3, round(abs(b - a) / 15))
    return [(cx + rx * math.cos(math.radians(a + (b - a) * i / n)), cy + ry * math.sin(math.radians(a + (b - a) * i / n))) for i in range(n + 1)]


def ring(cx, cy, rx, ry):
    return arc(cx, cy, rx, ry, 0, 360)[:-1], True


M, B = CAP / 2, X / 2


def bowl(x, top, bottom, wide):
    """From a stem to the right, around and back."""
    r = (top - bottom) / 2
    return [(x, top), (x + wide - r, top), *arc(x + wide - r, bottom + r, r, r, 90, -90)[1:-1], (x + wide - r, bottom), (x, bottom)]


GLYPHS = {
    "A": (640, [[(40, 0), (320, 700), (600, 0)], [(138, 235), (502, 235)]]),
    "B": (600, [[(90, 0), (90, 700)], bowl(90, 700, 370, 390), bowl(90, 370, 0, 440)]),
    "C": (670, [arc(365, 350, 295, 350, 48, 312)]),
    "D": (690, [[(90, 0), (90, 700)], [(90, 700), (270, 700), *arc(270, 350, 350, 350, 90, -90)[1:-1], (270, 0), (90, 0)]]),
    "E": (560, [[(500, 700), (90, 700), (90, 0), (500, 0)], [(90, 365), (440, 365)]]),
    "F": (530, [[(490, 700), (90, 700), (90, 0)], [(90, 350), (430, 350)]]),
    "G": (720, [[*arc(370, 350, 300, 350, 50, 360), (400, 350)]]),
    "H": (680, [[(90, 0), (90, 700)], [(590, 0), (590, 700)], [(90, 360), (590, 360)]]),
    "I": (240, [[(120, 0), (120, 700)]]),
    "J": (440, [[(350, 700), (350, 170), *arc(200, 170, 150, 170, 0, -160)[1:]]]),
    "K": (600, [[(90, 0), (90, 700)], [(560, 700), (90, 250)], [(260, 415), (580, 0)]]),
    "L": (500, [[(90, 700), (90, 0), (470, 0)]]),
    "M": (800, [[(80, 0), (110, 700), (400, 180), (690, 700), (720, 0)]]),
    "N": (700, [[(90, 0), (90, 700), (610, 0), (610, 700)]]),
    "O": (760, [ring(380, 350, 310, 350)]),
    "P": (570, [[(90, 0), (90, 700)], bowl(90, 700, 290, 420)]),
    "Q": (760, [ring(380, 350, 310, 350), [(440, 170), (680, -70)]]),
    "R": (600, [[(90, 0), (90, 700)], bowl(90, 700, 310, 410), [(300, 310), (560, 0)]]),
    "S": (580, [[*arc(290, 525, 200, 175, 30, 180), *arc(290, 525, 200, 165, 180, 265)[1:], *arc(290, 180, 215, 180, 85, -155)[0:]]]),
    "T": (600, [[(40, 700), (560, 700)], [(300, 700), (300, 0)]]),
    "U": (680, [[(90, 700), (90, 250), *arc(340, 250, 250, 250, 180, 360)[1:], (590, 700)]]),
    "V": (640, [[(40, 700), (320, 0), (600, 700)]]),
    "W": (940, [[(40, 700), (250, 0), (470, 620), (690, 0), (900, 700)]]),
    "X": (620, [[(50, 700), (570, 0)], [(570, 700), (50, 0)]]),
    "Y": (600, [[(40, 700), (300, 320), (560, 700)], [(300, 320), (300, 0)]]),
    "Z": (600, [[(70, 700), (530, 700), (60, 0), (550, 0)]]),
    "a": (560, [ring(270, B, 205, B), [(475, 490), (475, 0)]]),
    "b": (570, [[(85, 720), (85, 0)], ring(295, B, 210, B)]),
    "c": (490, [arc(275, B, 205, B, 48, 312)]),
    "d": (570, [[(485, 720), (485, 0)], ring(275, B, 210, B)]),
    "e": (540, [[(70, 262), (472, 262), *arc(271, B, 202, B, 5, 318)]]),
    "f": (330, [[(320, 700), *arc(255, 575, 115, 135, 75, 180), (140, 0)], [(40, 478), (300, 478)]]),
    "g": (570, [ring(275, B, 210, B), [(485, 490), (485, -40), *arc(280, -40, 205, 160, 0, -150)[1:]]]),
    "h": (550, [[(85, 720), (85, 0)], [(85, 260), *arc(275, 290, 190, 200, 180, 0), (465, 0)]]),
    "i": (220, [[(110, 490), (110, 0)], [(110, 655), (110, 668)]]),
    "j": (230, [[(125, 490), (125, -70), *arc(15, -70, 110, 115, 0, -95)[1:]], [(125, 655), (125, 668)]]),
    "k": (500, [[(85, 720), (85, 0)], [(450, 490), (85, 180)], [(215, 290), (470, 0)]]),
    "l": (230, [[(95, 720), (95, 90), *arc(175, 90, 80, 92, 180, 285)[1:]]]),
    "m": (840, [[(85, 490), (85, 0)], [(85, 280), *arc(250, 305, 165, 185, 180, 0), (415, 0)], [(415, 280), *arc(585, 305, 170, 185, 180, 0), (755, 0)]]),
    "n": (550, [[(85, 490), (85, 0)], [(85, 260), *arc(275, 290, 190, 200, 180, 0), (465, 0)]]),
    "o": (560, [ring(280, B, 212, B)]),
    "p": (570, [[(85, 490), (85, -190)], ring(295, B, 210, B)]),
    "q": (570, [[(485, 490), (485, -190)], ring(275, B, 210, B)]),
    "r": (350, [[(85, 490), (85, 0)], [(85, 250), *arc(270, 260, 185, 230, 180, 78)]]),
    "s": (450, [[*arc(228, 368, 145, 122, 30, 180), *arc(228, 368, 145, 112, 180, 262)[1:], *arc(222, 128, 158, 128, 82, -155)]]),
    "t": (340, [[(140, 640), (140, 110), *arc(240, 110, 100, 112, 180, 300)[1:]], [(40, 478), (300, 478)]]),
    "u": (550, [[(85, 490), (85, 200), *arc(275, 200, 190, 200, 180, 360)[1:]], [(465, 490), (465, 0)]]),
    "v": (490, [[(40, 490), (245, 0), (450, 490)]]),
    "w": (720, [[(40, 490), (195, 0), (360, 430), (525, 0), (680, 490)]]),
    "x": (480, [[(45, 490), (435, 0)], [(435, 490), (45, 0)]]),
    "y": (490, [[(40, 490), (245, 10)], [(450, 490), (200, -100), *arc(120, -75, 90, 105, -20, -100)[1:]]]),
    "z": (470, [[(55, 490), (410, 490), (50, 0), (425, 0)]]),
    "0": (600, [ring(300, 350, 220, 350)]), "1": (600, [[(150, 560), (320, 700), (320, 0)], [(150, 0), (490, 0)]]),
    "2": (600, [[*arc(295, 495, 205, 205, 165, -35), (90, 0), (520, 0)]]), "3": (600, [[(110, 700), (480, 700), (270, 430), *arc(280, 215, 215, 215, 88, -150)]]),
    "4": (600, [[(400, 0), (400, 700), (70, 190), (530, 190)]]), "5": (600, [[(480, 700), (150, 700), (125, 380), *arc(290, 220, 215, 220, 125, -145)]]),
    "6": (600, [ring(300, 215, 215, 215), [(430, 700), *arc(420, 230, 335, 400, 130, 185)]]), "7": (600, [[(80, 700), (520, 700), (230, 0)]]),
    "8": (600, [ring(300, 530, 175, 170), ring(300, 180, 215, 180)]), "9": (600, [ring(300, 485, 215, 215), [(170, 0), *arc(180, 470, 335, 400, -50, 5)]]),
    ".": (240, [[(120, 0), (120, 14)]]), ",": (240, [[(130, 14), (90, -120)]]), ":": (240, [[(120, 0), (120, 14)], [(120, 440), (120, 454)]]), ";": (240, [[(130, 14), (90, -120)], [(120, 440), (120, 454)]]),
    "!": (240, [[(120, 0), (120, 14)], [(120, 200), (120, 700)]]), "?": (480, [[*arc(235, 520, 180, 180, 165, -50), (225, 280), (225, 200)], [(225, 0), (225, 14)]]),
    "-": (380, [[(70, 270), (310, 270)]]), "–": (560, [[(60, 270), (500, 270)]]), "—": (860, [[(60, 270), (800, 270)]]), "'": (200, [[(100, 700), (100, 540)]]), "’": (220, [[(130, 700), (90, 560)]]), "“": (380, [[(90, 560), (130, 700)], [(230, 560), (270, 700)]]), "”": (380, [[(130, 700), (90, 560)], [(270, 700), (230, 560)]]), '"': (320, [[(100, 700), (100, 540)], [(220, 700), (220, 540)]]),
    "(": (320, [arc(420, 290, 300, 460, 128, 232)]), ")": (320, [arc(-100, 290, 300, 460, 52, -52)]), "/": (420, [[(50, -60), (370, 740)]]), "+": (600, [[(300, 100), (300, 540)], [(80, 320), (520, 320)]]), "=": (600, [[(80, 400), (520, 400)], [(80, 220), (520, 220)]]), "·": (240, [[(120, 290), (120, 304)]]), "°": (320, [ring(160, 590, 95, 95)]), "×": (600, [[(140, 160), (460, 480)], [(460, 160), (140, 480)]]),
    "&": (700, [[(640, 0), (190, 480), *arc(300, 560, 140, 140, 200, -30), *arc(290, 190, 215, 190, 110, 360)]]), "€": (640, [arc(400, 350, 260, 350, 50, 310), [(40, 410), (480, 410)], [(40, 290), (440, 290)]]), "%": (820, [ring(200, 530, 125, 165), ring(620, 170, 125, 165), [(600, 700), (220, 0)]]),
    "↑": (600, [[(300, 0), (300, 700)], [(90, 470), (300, 700), (510, 470)]]), "→": (800, [[(60, 320), (740, 320)], [(520, 540), (740, 320), (520, 100)]]), "△": (700, [([(90, 60), (610, 60), (350, 620)], True)]), "○": (700, [ring(350, 330, 270, 270)]), "~": (600, [[(70, 260), *arc(190, 260, 110, 90, 170, 20), *arc(410, 340, 110, 90, 200, 350)]]),
    "ı": (220, [[(110, 490), (110, 0)]]), "ø": (560, [ring(280, B, 212, B), [(90, -20), (470, 510)]]), "Ø": (760, [ring(380, 350, 310, 350), [(120, -30), (640, 730)]]), "ß": (580, [[(85, 0), (85, 540), *arc(255, 540, 170, 180, 180, -60), (300, 390), *arc(320, 195, 190, 195, 90, -120)]]),
}
MARKS = {"´": [[(-20, 580), (70, 720)]], "`": [[(20, 580), (-70, 720)]], "¨": [[(-95, 650), (-95, 663)], [(95, 650), (95, 663)]], "^": [[(-110, 590), (0, 710), (110, 590)]], "˜": [[(-130, 620), *arc(-60, 620, 62, 55, 170, 20), *arc(60, 668, 62, 55, 200, 350)]], "°": [ring(0, 665, 68, 68)], "˘": [arc(0, 720, 110, 105, 200, 340)], "¸": [[(0, 0), (10, -70), *arc(0, -130, 62, 58, 75, -120)]], "˙": [[(0, 650), (0, 663)]], "ˇ": [[(-110, 710), (0, 590), (110, 710)]]}
MIXED = {"á": "a´", "à": "a`", "ä": "a¨", "â": "a^", "ã": "a˜", "å": "a°", "é": "e´", "è": "e`", "ë": "e¨", "ê": "e^", "í": "ı´", "ï": "ı¨", "î": "ı^", "ñ": "n˜", "ó": "o´", "ö": "o¨", "ô": "o^", "õ": "o˜", "ú": "u´", "ü": "u¨", "û": "u^", "ç": "c¸", "ş": "s¸", "ğ": "g˘", "š": "sˇ", "Á": "A´", "Ä": "A¨", "Å": "A°", "É": "E´", "È": "E`", "Í": "I´", "İ": "I˙", "Ñ": "N˜", "Ó": "O´", "Ö": "O¨", "Ú": "U´", "Ü": "U¨", "Ç": "C¸", "Ş": "S¸", "Ğ": "G˘", "Š": "Sˇ"}


def letters():
    out = {k: (w, cornered(strokes)) for k, (w, strokes) in GLYPHS.items()}
    for ch, (base, mark) in MIXED.items():
        wide, strokes = out[base]
        lift = CAP - X + 10 if base.isupper() and mark != "¸" else 0
        moved = []
        for s in MARKS[mark]:
            pts, closed = s if isinstance(s, tuple) else (s, False)
            pts = [(x + wide / 2, y + lift) for x, y in pts]
            moved.append((pts, True) if closed else pts)
        out[ch] = (wide, [*strokes, *moved])
    return out


def cornered(strokes):
    """Lines that end at each sharp corner, where the round end of one meets that of the next."""
    out = []
    for s in strokes:
        if isinstance(s, tuple):
            out.append(s)
            continue
        part = [s[0]]
        for a, b, c in zip(s, s[1:], [*s[2:], None]):
            part.append(b)
            if c and math.dist(a, b) > 1 and math.dist(b, c) > 1:
                u, v = unit(a, b), unit(b, c)
                if u[0] * v[0] + u[1] * v[1] < 0.8:
                    out.append(part)
                    part = [b]
        out.append(part)
    return out


def outline(points, closed, thick):
    """What a pen of some thickness leaves on its way: one shape, or two for a ring."""
    pts = [points[0]]
    for p in points[1:]:
        if math.dist(p, pts[-1]) > 0.5:
            pts.append(p)
    r, n = thick / 2, len(pts)
    left, right = [], []
    for i, (x, y) in enumerate(pts):
        a = pts[i - 1] if i or closed else None
        b = pts[(i + 1) % n] if i < n - 1 or closed else None
        d1 = unit(a, (x, y)) if a else None
        d2 = unit((x, y), b) if b else None
        d1, d2 = d1 or d2, d2 or d1
        nx, ny = -(d1[1] + d2[1]), d1[0] + d2[0]
        size = math.hypot(nx, ny) or 1
        nx, ny = nx / size, ny / size
        reach = r / max(abs(nx * -d1[1] + ny * d1[0]), 0.6)
        left.append((x + nx * reach, y + ny * reach))
        right.append((x - nx * reach, y - ny * reach))
    if closed:
        return [right, left[::-1]]
    # Round ends, which also close the corners where two lines meet.
    first, last = math.atan2(pts[1][1] - pts[0][1], pts[1][0] - pts[0][0]), math.atan2(pts[-1][1] - pts[-2][1], pts[-1][0] - pts[-2][0])
    end = lambda p, a: [(p[0] + r * math.cos(a + math.pi / 2 - k * math.pi / 8), p[1] + r * math.sin(a + math.pi / 2 - k * math.pi / 8)) for k in range(1, 8)]
    return [left + end(pts[-1], last) + right[::-1] + end(pts[0], first + math.pi)]


def unit(a, b):
    d = math.dist(a, b) or 1
    return ((b[0] - a[0]) / d, (b[1] - a[1]) / d)


def fitted(strokes, thick):
    """Heavy lines stay inside the letter: its frame shrinks by half of what the line grew."""
    half = thick / 2
    out = []
    for s in strokes:
        pts, closed = s if isinstance(s, tuple) else (s, False)
        moved = []
        for x, y in pts:
            top = CAP if y > X + 30 else X
            k = (top - 2 * half) / top
            moved.append((x, y * k + half if y >= 0 else y + half * (1 + y / 400)))
        out.append((moved, closed))
    return out


def contours(strokes, thick):
    shapes = []
    for pts, closed in fitted(strokes, thick):
        parts = outline(pts, closed, thick)
        for i, c in enumerate(parts):
            shapes.append((c, i))
    return shapes


def glyph(strokes, thick, turn=None):
    """A glyph, and which of its shapes had to be turned round, which has to be the same in each weight."""
    pen = TTGlyphPen(None)
    shapes, turned = contours(strokes, thick), []
    for i, (c, hole) in enumerate(shapes):
        area = sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(c, c[1:] + c[:1]))
        flip = turn[i] if turn is not None else ((area > 0) != bool(hole))
        turned.append(flip)
        c = c[::-1] if flip else c
        pen.moveTo((round(c[0][0]), round(c[0][1])))
        for x, y in c[1:]:
            pen.lineTo((round(x), round(y)))
        pen.closePath()
    g = pen.glyph(dropImpliedOnCurves=False)
    if g.numberOfContours > 0:
        g.flags[0] |= 0x40  # shapes overlap
    return g, turned


def name_of(ch):
    return f"uni{ord(ch):04X}" if not ch.isascii() or not ch.isalpha() else ch


def build(style="normal", variable=False):
    table = letters()
    order = [".notdef", "space", "nbsp", *(name_of(c) for c in table)]
    cmap = {32: "space", 160: "nbsp", **{ord(c): name_of(c) for c in table}}
    box = [([(80, 0), (420, 0), (420, 700), (80, 700)], True)]
    source = {".notdef": (500, box), **{name_of(c): v for c, v in table.items()}}
    glyphs, widths, changes = {"space": TTGlyphPen(None).glyph(), "nbsp": TTGlyphPen(None).glyph()}, {"space": 250, "nbsp": 250}, {}
    for n, (wide, strokes) in source.items():
        glyphs[n], turned = glyph(strokes, WEIGHTS[style])
        widths[n] = wide
        if variable:
            base = glyphs[n].coordinates
            both = []
            for which, peak in (("thin", -1.0), ("heavy", 1.0)):
                other = glyph(strokes, WEIGHTS[which], turned)[0].coordinates
                assert len(other) == len(base), n
                span = (-1.0, -1.0, 0.0) if peak < 0 else (0.0, 1.0, 1.0)
                both.append(TupleVariation({"wght": span}, [(a[0] - b[0], a[1] - b[1]) for a, b in zip(other, base)] + [(0, 0)] * 4))
            changes[n] = both
    fb = FontBuilder(1000, isTTF=True)
    fb.setupGlyphOrder(order)
    fb.setupCharacterMap(cmap)
    fb.setupGlyf(glyphs)
    fb.setupHorizontalMetrics({n: (w, getattr(glyphs[n], "xMin", 0) or 0) for n, w in widths.items()})
    fb.setupHorizontalHeader(ascent=900, descent=-260)
    label = {"thin": "Light", "normal": "Regular", "heavy": "Heavy"}[style]
    family = "Ternhollow Sans" + (" Variable" if variable else "")
    fb.setupNameTable({"copyright": "Ternhollow", "familyName": family, "styleName": label, "uniqueFontIdentifier": f"{family} {label} 1.2", "fullName": f"{family} {label}", "psName": f"{family.replace(' ', '')}-{label}", "version": "Version 1.200", "designer": "Priya Raman, Maya Halvorsen", "manufacturer": "Ternhollow", "description": "Letters for names on maps, drawn with one line of a pen.", "vendorURL": "https://ternhollow.example", "sampleText": "Port Averil, Kelda Point & İzmir, 60° north"})
    fb.setupOS2(sTypoAscender=900, sTypoDescender=-260, usWinAscent=950, usWinDescent=300, sxHeight=X, sCapHeight=CAP, usWeightClass={"thin": 300, "normal": 400, "heavy": 800}[style], achVendID="TERN", fsType=0)
    fb.setupPost()
    if variable:
        fb.setupFvar([("wght", 300, 400, 800, "Weight")], [{"location": {"wght": w}, "stylename": n} for n, w in (("Regular", 400), ("Light", 300), ("Medium", 500), ("Bold", 700), ("Heavy", 800))])
        fb.setupGvar(changes)
    fb.addOpenTypeFeatures("languagesystem DFLT dflt;\nlanguagesystem latn dflt;\nfeature kern { pos A V -70; pos V A -70; pos A T -60; pos T o -60; pos T a -60; pos P uni002E -90; pos L T -70; pos r o -12; } kern;\nfeature ss01 { sub i by uni0131; } ss01;\n")
    fb.font["head"].created = fb.font["head"].modified = int((DT("2026-04-09 12:00") - datetime(1904, 1, 1)).total_seconds())
    fb.font.recalcTimestamp = False
    return fb.font


def saved(font, flavor=None):
    out = io.BytesIO()
    font.flavor = flavor
    font.save(out)
    return out.getvalue()


def all_fonts():
    F = "Projects/ternhollow-sans/fonts/"
    B = "Documents/Studio/Brand/Ternhollow Sans/"
    variable, regular, heavy = saved(build(variable=True)), saved(build()), saved(build("heavy"))
    put(F + "TernhollowSans[wght].ttf", variable, "2026-04-09 12:10")
    put(B + "TernhollowSans[wght].ttf", variable, "2026-04-09 12:10")
    put(B + "TernhollowSans-Regular.ttf", regular, "2026-04-09 12:11")
    put(B + "TernhollowSans-Heavy.ttf", heavy, "2026-04-09 12:11")
    put(F + "TernhollowSans-Regular.woff", saved(TTFont(io.BytesIO(regular), recalcTimestamp=False), "woff"), "2026-04-09 12:12")
    both = TTCollection()
    both.fonts = [TTFont(io.BytesIO(x), recalcTimestamp=False) for x in (regular, heavy)]
    out = io.BytesIO()
    both.save(out)
    put(B + "TernhollowSans.ttc", out.getvalue(), "2026-04-09 12:14")
