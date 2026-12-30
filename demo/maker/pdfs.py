"""PDFs: invoices, a report with charts, an agreement to sign, a form to fill in, a scan and small things."""

import io
import math
from datetime import date, timedelta

import numpy as np
from PIL import Image, ImageDraw, ImageFilter
from reportlab.graphics.shapes import Drawing, Line, PolyLine, Rect, String
from reportlab.lib import colors
from reportlab.lib.pagesizes import A4
from reportlab.lib.styles import ParagraphStyle
from reportlab.lib.units import mm
from reportlab.lib.utils import ImageReader
from reportlab.pdfgen import canvas
from reportlab.platypus import BaseDocTemplate, Frame, Image as Picture, NextPageTemplate, PageBreak, PageTemplate, Paragraph, Spacer, Table, TableStyle
from reportlab.platypus.tableofcontents import TableOfContents

from .core import SHIFT, D, DT, T, money, place, rng, stamp
from .letters import font
from .world import MAYA, SITE, STREET, STUDIO, TOWN, ferry_invoice, invoices

INK, TERN, RUST, SHORE, PALE = (colors.HexColor("#" + c) for c in ("3a322a", "26547c", "be5c3e", "e6e3c6", "f4f1e6"))
GREY = colors.HexColor("#8a8276")
S = "Documents/Studio/"

TEXT = ParagraphStyle("text", fontName="Times-Roman", fontSize=10.6, leading=15.2, textColor=INK, spaceAfter=7)
SMALL = ParagraphStyle("small", parent=TEXT, fontName="Helvetica", fontSize=8.2, leading=11.4)
H1 = ParagraphStyle("h1", parent=TEXT, fontName="Times-Bold", fontSize=21, leading=26, spaceBefore=4, spaceAfter=12, textColor=TERN)
H2 = ParagraphStyle("h2", parent=TEXT, fontName="Helvetica-Bold", fontSize=11.5, leading=15, spaceBefore=10, spaceAfter=5)
CAPTION = ParagraphStyle("caption", parent=SMALL, textColor=GREY, spaceBefore=3, spaceAfter=12)


def tern(c, x, y, s, colour=TERN):
    """The bird of the logo, `s` wide."""
    c.saveState()
    c.setFillColor(colour)
    c.translate(x, y)
    c.scale(s / 100, s / 100)
    p = c.beginPath()
    p.moveTo(0, 62)
    p.curveTo(22, 74, 38, 66, 48, 44)
    p.curveTo(60, 70, 80, 82, 100, 78)
    p.curveTo(82, 72, 68, 56, 60, 34)
    p.curveTo(66, 26, 74, 20, 86, 12)
    p.curveTo(70, 14, 60, 18, 53, 26)
    p.curveTo(49, 22, 44, 21, 38, 23)
    p.lineTo(28, 21)
    p.lineTo(39, 29)
    p.curveTo(40, 46, 24, 60, 0, 62)
    p.close()
    c.drawPath(p, stroke=0, fill=1)
    c.restoreState()


def begin(path, title, subject="", author=MAYA, size=A4):
    c = canvas.Canvas(str(path), pagesize=size, invariant=1, pageCompression=1)
    c.setTitle(title)
    c.setAuthor(author)
    c.setSubject(subject)
    c.setCreator("Ternhollow Papers 3")
    return c


def amount(c, x, y, text):
    """An amount that ends at `x`. macOS draws the € of its Helvetica wider than the font says, so there is some room after it."""
    if not text.startswith("€"):
        return c.drawRightString(x, y, text)
    c.drawRightString(x, y, text[1:])
    c.drawRightString(x - c.stringWidth(text[1:]) - 0.2 * c._fontsize, y, "€")


def invoice_pdf(path, inv, when, note="", lines=None, day=None):
    day = day or inv.day
    lines = lines or inv.lines
    net = round(sum(round(q * p, 2) for _, q, p in lines), 2)
    vat = round(net * 0.2, 2)
    p = place(path)
    c = begin(p, f"Invoice {inv.number}", inv.customer[1])
    w, h = A4
    tern(c, 20 * mm, h - 34 * mm, 17 * mm)
    c.setFillColor(INK)
    c.setFont("Times-Roman", 25)
    c.drawString(41 * mm, h - 29 * mm, STUDIO)
    c.setFont("Helvetica", 8.4)
    c.setFillColor(GREY)
    c.drawRightString(w - 20 * mm, h - 23 * mm, f"{STREET}, {TOWN}")
    c.drawRightString(w - 20 * mm, h - 27.4 * mm, "maya@ternhollow.example  ·  555-0114")
    c.drawRightString(w - 20 * mm, h - 31.8 * mm, "VAT number SK 000 000 000")
    c.setStrokeColor(SHORE)
    c.setLineWidth(1.2)
    c.line(20 * mm, h - 41 * mm, w - 20 * mm, h - 41 * mm)
    c.setFillColor(INK)
    c.setFont("Helvetica", 10)
    _, name, who, _, _, street, town, _ = inv.customer
    for i, t in enumerate((name, who, street, town)):
        c.drawString(20 * mm, h - (56 + i * 5) * mm, t)
    c.setFont("Times-Bold", 20)
    c.drawString(20 * mm, h - 92 * mm, "Invoice")
    c.setFont("Helvetica", 9.4)
    for i, (k, v) in enumerate((("Number", inv.number), ("Date", day.strftime("%-d %B %Y")), ("Due", (day + timedelta(days=30)).strftime("%-d %B %Y")), ("Customer", inv.customer[0]))):
        c.setFillColor(GREY)
        c.drawString(125 * mm, h - (74 + i * 5.6) * mm, k)
        c.setFillColor(INK)
        c.drawRightString(w - 20 * mm, h - (74 + i * 5.6) * mm, v)
    y = h - 106 * mm
    c.setFillColor(TERN)
    c.rect(20 * mm, y - 2.6 * mm, w - 40 * mm, 8 * mm, stroke=0, fill=1)
    c.setFillColor(colors.white)
    c.setFont("Helvetica-Bold", 9)
    c.drawString(23 * mm, y, "What")
    for x, t in ((130, "Quantity"), (158, "Price"), (187, "Amount")):
        c.drawRightString(x * mm, y, t)
    c.setFont("Helvetica", 9.6)
    for i, (what, q, price) in enumerate(lines):
        y -= 9 * mm
        if i % 2:
            c.setFillColor(PALE)
            c.rect(20 * mm, y - 3 * mm, w - 40 * mm, 9 * mm, stroke=0, fill=1)
        c.setFillColor(INK)
        c.drawString(23 * mm, y, what)
        for x, t in ((130, f"{q:g}" + (" days" if price == 480 and q != 1 else " day" if price == 480 else "")), (158, money(price)), (187, money(q * price))):
            amount(c, x * mm, y, t)
    y -= 8 * mm
    c.setStrokeColor(INK)
    c.setLineWidth(0.7)
    c.line(120 * mm, y, w - 20 * mm, y)
    for k, v, bold in (("Net", net, 0), ("VAT 20 %", vat, 0), ("Total", net + vat, 1)):
        y -= 6.6 * mm
        c.setFont("Helvetica-Bold" if bold else "Helvetica", 11.5 if bold else 9.6)
        c.drawString(122 * mm, y, k)
        amount(c, 187 * mm, y, money(v))
    c.setFont("Times-Italic", 11)
    c.drawString(20 * mm, y - 18 * mm, "Thank you. It was a pleasure to work on this.")
    if note:
        c.setFont("Helvetica", 9)
        c.drawString(20 * mm, y - 26 * mm, note)
    c.setFont("Helvetica", 8.2)
    c.setFillColor(GREY)
    c.drawString(20 * mm, 24 * mm, f"Please pay to the account in our agreement within 30 days, with the number {inv.number}.")
    c.drawString(20 * mm, 19.6 * mm, f"{STUDIO}  ·  maps and what belongs to them  ·  {SITE.removeprefix('https://')}")
    c.save()
    stamp(p, when)


def all_invoices():
    for inv in invoices():
        name = inv.customer[1]
        note = "This replaces the invoice of the same number from {{2026-11-25|%-d %B}}." if inv.number == ferry_invoice().number else ""
        invoice_pdf(f"{inv.folder}/{inv.number} {name}.pdf", inv, back(inv.day), T(note))
    inv = ferry_invoice()
    first = [(inv.lines[0][0], 10.5, inv.lines[0][2]), *inv.lines[1:]]
    invoice_pdf("Downloads/invoice.pdf", inv, "2026-11-25 16:40", lines=first, day=D("2026-11-25"))
    invoice_pdf("Downloads/invoice (1).pdf", inv, "2026-11-27 10:06", T("This replaces the invoice of the same number from {{2026-11-25|%-d %B}}."))


def back(day):
    """A real day as the story writes it, for `stamp`."""
    return (day - SHIFT).isoformat()


# Charts for the report

def plot(w, h, series, x_labels, y_range, unit, marks=()):
    """Lines over time. `series` has a name, a colour and points from 0 to 1 across."""
    d = Drawing(w, h)
    left, bottom, top = 30, 22, h - 18
    lo, hi = y_range
    ty = lambda v: bottom + (v - lo) / (hi - lo) * (top - bottom)
    tx = lambda t: left + t * (w - left - 6)
    step = (hi - lo) / 4
    for i in range(5):
        v = lo + i * step
        d.add(Line(left, ty(v), w - 6, ty(v), strokeColor=colors.HexColor("#ddd8c8"), strokeWidth=0.6))
        d.add(String(left - 5, ty(v) - 3, f"{v:.1f}", fontName="Helvetica", fontSize=7, fillColor=GREY, textAnchor="end"))
    d.add(String(left - 5, h - 8, unit, fontName="Helvetica", fontSize=7, fillColor=GREY, textAnchor="end"))
    for t, text in x_labels:
        d.add(Line(tx(t), bottom, tx(t), bottom - 3, strokeColor=GREY, strokeWidth=0.6))
        d.add(String(tx(t), bottom - 12, text, fontName="Helvetica", fontSize=7, fillColor=GREY, textAnchor="middle"))
    x = left
    for name, colour, pts in series:
        d.add(PolyLine([c for t, v in pts for c in (tx(t), ty(v))], strokeColor=colour, strokeWidth=1.5, strokeLineJoin=1))
        d.add(Rect(x, h - 9, 9, 3, fillColor=colour, strokeColor=None))
        d.add(String(x + 13, h - 10, name, fontName="Helvetica", fontSize=7.6, fillColor=INK))
        x += 26 + len(name) * 4.2
    for t, v, text in marks:
        d.add(Line(tx(t), ty(v), tx(t), ty(v) + 11, strokeColor=RUST, strokeWidth=0.8))
        d.add(String(tx(t), ty(v) + 14, text, fontName="Helvetica-Bold", fontSize=7.6, fillColor=RUST, textAnchor="middle"))
    return d


def bars(w, h, rows, unit):
    d = Drawing(w, h)
    most = max(v for _, v, _ in rows)
    each = h / len(rows)
    for i, (name, v, colour) in enumerate(rows):
        y = h - (i + 1) * each + each * 0.22
        long = (w - 150) * v / most
        d.add(String(82, y + each * 0.16, name, fontName="Helvetica", fontSize=8.4, fillColor=INK, textAnchor="end"))
        d.add(Rect(90, y, long, each * 0.56, fillColor=colour, strokeColor=None, rx=1.5, ry=1.5))
        d.add(String(95 + long, y + each * 0.16, f"{v:.2f} {unit}", fontName="Helvetica-Bold", fontSize=8.4, fillColor=INK))
    return d


class Report(BaseDocTemplate):
    def __init__(self, path, title, **more):
        super().__init__(str(path), pagesize=A4, title=title, author="Maya Halvorsen, Priya Raman", subject="Storm surge in the Skerrow Isles", creator="Ternhollow Papers 3", invariant=1, **more)
        body = Frame(25 * mm, 22 * mm, 160 * mm, 247 * mm, 0, 0, 0, 0, id="body")
        self.addPageTemplates([PageTemplate("cover", [body], onPage=self.cover), PageTemplate("page", [body], onPage=self.page)])
        self.sheet = None

    def cover(self, c, doc):
        w, h = A4
        c.drawImage(self.sheet, 0, 0, w, h)
        c.setFillColor(colors.Color(0.05, 0.09, 0.15, 0.62))
        c.rect(0, 0, w, 92 * mm, stroke=0, fill=1)
        c.setFillColor(colors.white)
        c.setFont("Times-Roman", 34)
        c.drawString(25 * mm, 66 * mm, "The storm of")
        c.drawString(25 * mm, 52 * mm, D("2026-12-05").strftime("%-d %B %Y"))
        c.setFont("Helvetica", 11)
        c.drawString(25 * mm, 38 * mm, "What the tide gauges measured, and what to do before the next one")
        c.setFont("Helvetica", 9)
        c.drawString(25 * mm, 22 * mm, f"For the Port Averil Harbour Office  ·  {D('2026-12-15').strftime('%-d %B %Y')}")
        tern(c, w - 44 * mm, 20 * mm, 20 * mm, colors.white)

    def page(self, c, doc):
        c.setFont("Helvetica", 7.8)
        c.setFillColor(GREY)
        c.drawString(25 * mm, 12 * mm, "The storm of " + D("2026-12-05").strftime("%-d %B %Y"))
        c.drawRightString(185 * mm, 12 * mm, str(doc.page))

    def afterFlowable(self, f):
        if isinstance(f, Paragraph) and f.style.name in ("h1", "h2"):
            key = f"s{self.seq.nextf('s')}"
            self.canv.bookmarkPage(key)
            self.canv.addOutlineEntry(f.getPlainText(), key, 0 if f.style.name == "h1" else 1, f.style.name == "h1")
            self.notify("TOCEntry", (0 if f.style.name == "h1" else 1, f.getPlainText(), self.page_number(), key))

    def page_number(self):
        return self.canv.getPageNumber()


QUAY = 5.20  # the level at which the customs quay floods


def report(all_, start):
    """Twelve pages about the storm, with numbers from the readings themselves."""
    from .isles import GAUGES, sheet
    from .photos import make_storm
    from .tides import PARTS, SIZES, tide_table

    p = place(S + "Reports/Storm of {{2026-12-05|%-d %B %Y}}.pdf")
    doc = Report(p, "The storm of " + D("2026-12-05").strftime("%-d %B %Y"))
    jpeg = lambda im, q=88: ImageReader(_jpeg(im, q))
    doc.sheet = jpeg(make_storm())
    first = int((DT("2026-12-03 00:00") - start).total_seconds() / 600)
    span = 4 * 144
    peak, story = {}, [NextPageTemplate("page"), PageBreak()]
    add = story.append
    for g, name in GAUGES:
        should, level, *_ = all_[g]
        part = slice(first, first + span)
        extra = level[part] - should[part]
        i = int(np.argmax(extra))
        j = int(np.argmax(level[part]))
        peak[g] = (name, float(extra[i]), start_at(start, first + i), float(level[part][j]), start_at(start, first + j))
    most = max(peak.values(), key=lambda v: v[1])
    pav = peak["PAV"]
    toc = TableOfContents()
    toc.levelStyles = [ParagraphStyle("t1", parent=TEXT, fontSize=11.5, leading=20), ParagraphStyle("t2", parent=TEXT, leftIndent=14, fontSize=9.6, leading=14, textColor=GREY)]
    add(Paragraph("What is in here", ParagraphStyle("contents", parent=H1)))
    add(toc)
    add(PageBreak())
    add(Paragraph("In short", H1))
    add(Paragraph(f"In the night from {D('2026-12-04').strftime('%A')} to {D('2026-12-05').strftime('%A')}, a storm from the west pushed the sea against the islands. At {most[0]} the water stood <b>{most[1]:.2f} m</b> higher than the tide alone would have made it, more than at any other time in the past year. The four gauges kept working all night. Kelda Point passed the limit of 0.50 m first, at 20:50, and the warning reached the harbour office in the same minute.", TEXT))
    spring = max((t for t in tide_table("PAV", D("2026-12-06"), 25) if t[2] == "high"), key=lambda t: t[1])
    add(Paragraph(f"The town was lucky. The highest level at the customs quay was {pav[3]:.2f} m, and the quay floods at {QUAY:.2f} m. Had the same storm come with the spring tide of {spring[0].strftime('%-d %B')}, the water would have stood at {spring[1] + pav[1]:.2f} m, {round((spring[1] + pav[1] - QUAY) * 100)} cm above the edge.", TEXT))
    rows = [["Gauge", "Largest surge", "At (UTC)", "Highest level", "At (UTC)"]] + [[n, f"{a:.2f} m", ta.strftime("%-d %b, %H:%M"), f"{b:.2f} m", tb.strftime("%-d %b, %H:%M")] for n, a, ta, b, tb in peak.values()]
    add(grid(rows, [42, 29, 30, 29, 30]))
    add(Paragraph("Table 1. The largest surge and the highest level at each gauge.", CAPTION))
    add(Paragraph("Three things to do", H2))
    for i, t in enumerate(("Raise the steps on the north side of the customs quay by 30 cm. They are the lowest point, and the water always comes in there first.", "Put a second gauge at Port Averil, on the breakwater. If the one on the steps had failed, nobody would have seen the peak.", "Agree on who closes the quay, and at which level. On the night three people thought it was one of the others."), 1):
        add(Paragraph(f"<b>{i}.</b> {t}", TEXT))
    add(PageBreak())
    add(Paragraph("The night, hour by hour", H1))
    for t, what in (("{{2026-12-04 20:50}}", "The surge at Kelda Point passes 0.5 m. The first alert goes out. The last ferry to Brannoch is already tied up."), ("{{2026-12-05 00:10}}", "Gusts of 41 m/s at the observatory. The road to the lighthouse is closed."), ("{{2026-12-05 00:50}}", "0.81 m at Port Averil. The harbour office moves two boats from the visitors' pontoon to the inner basin."), ("{{2026-12-05 03:20}}", "The peak, at all four gauges within half an hour."), ("{{2026-12-05 06:00}}", "The wind turns to the north-west, and the sea starts to fall."), ("{{2026-12-05 10:00}}", "All gauges are below 0.5 m again. The first ferry leaves at 11:00, with a queue of eleven cars.")):
        when = DT(t.strip("{}"))
        add(Table([[Paragraph(f"<b>{when.strftime('%H:%M')}</b>", TEXT), Paragraph(what, TEXT)]], [18 * mm, 142 * mm], style=[("VALIGN", (0, 0), (-1, -1), "TOP"), ("LEFTPADDING", (0, 0), (-1, -1), 0)]))
    days = [(i / 4 + 0.125, (D("2026-12-03") + timedelta(days=1) * i).strftime("%a %-d %b")) for i in range(4)]
    add(Spacer(1, 6))
    colour = {"PAV": TERN, "BRN": RUST, "LSR": colors.HexColor("#6c8f4e"), "KEL": colors.HexColor("#b58a2c")}
    line = lambda g, what: [(i / span, float(v)) for i, v in list(enumerate(what))[::3]]
    diff = lambda g: all_[g][1][first : first + span] - all_[g][0][first : first + span]
    marks = [((peak["KEL"][2] - DT("2026-12-03 00:00")).total_seconds() / 86400 / 4, peak["KEL"][1], f"{peak['KEL'][1]:.2f} m")]
    add(plot(160 * mm, 66 * mm, [(n, colour[g], line(g, diff(g))) for g, n in GAUGES], days, (-0.3, 1.3), "m", marks))
    add(Paragraph("Figure 1. The surge: what was measured, less what the moon and the sun explain.", CAPTION))
    for n, (g, name) in enumerate(GAUGES):
        add(PageBreak())
        add(Paragraph(name, H1))
        _, a, ta, b, tb = peak[g]
        add(Paragraph(f"The gauge at {name} stands {dict((('PAV', 'on the north steps of the customs quay'), ('BRN', 'at the end of the ferry pier'), ('LSR', 'on the old maltings wharf'), ('KEL', 'below the lighthouse, on the side away from the waves')))[g]}. The surge there reached {a:.2f} m at {ta.strftime('%H:%M')} UTC, and the water was highest at {tb.strftime('%H:%M')} on {tb.strftime('%-d %B')}, with {b:.2f} m.", TEXT))
        add(plot(160 * mm, 70 * mm, [("Measured", colour[g], line(g, all_[g][1][first : first + span])), ("Tide alone", colors.HexColor("#b8b09c"), line(g, all_[g][0][first : first + span]))], days, (0, 6), "m"))
        add(Paragraph(f"Figure {n + 2}. The level at {name}, and what it would have been without the storm.", CAPTION))
        add(Paragraph("What we noticed", H2))
        add(Paragraph({"PAV": "Waves came over the lowest step, but the water itself did not. The mark of seaweed is 4 cm above the highest reading, which fits the waves in the basin. The gauge itself sits in a pipe that keeps the waves out.", "BRN": "The pier shelters the gauge from the west, and the surge arrives here about ten minutes after Port Averil. The harbour lamp failed at 02:15 and the volunteers read the staff with a torch. Their numbers and ours differ by less than 3 cm.", "LSR": "Little Sorrel lies behind the hill, and the surge was the smallest of the four. The river was high after two days of rain. A part of what we call surge is fresh water, perhaps 5 cm of it.", "KEL": "This is the first place that a storm from the west reaches. The surge starts here about half an hour before the towns see it, which is the best warning that the islands have. It is worth keeping this gauge in good order, and its clock right."}[g], TEXT))
        add(Paragraph("Before and after", H2))
        should, level, temp, battery, *_ = all_[g]
        at = lambda k: first + k * 144
        rows = [["Day", "Highest", "Lowest", "Mean surge", "Water"]]
        for k in range(4):
            cut = slice(at(k), at(k + 1))
            rows.append([(D("2026-12-03") + timedelta(days=1) * k).strftime("%a %-d %B"), f"{level[cut].max():.2f} m", f"{level[cut].min():.2f} m", f"{(level[cut] - should[cut]).mean():+.2f} m", f"{temp[cut].mean():.1f} °C"])
        add(grid(rows, [48, 28, 28, 28, 28]))
    add(PageBreak())
    add(Paragraph("The four gauges together", H1))
    add(Paragraph("The further west a gauge stands, the larger the surge. That is what one would expect: the water piles up where the wind has had the longest way over open sea.", TEXT))
    add(bars(160 * mm, 46 * mm, sorted(((v[0], v[1], colour[g]) for g, v in peak.items()), key=lambda r: -r[1]), "m"))
    add(Paragraph("Figure 6. The largest surge at each gauge.", CAPTION))
    add(Picture(_jpeg(sheet(1800, title=None), 86), 160 * mm, 106.7 * mm))
    add(Paragraph("Figure 7. The islands, with the ferry lines that stood still that night.", CAPTION))
    add(PageBreak())
    add(Paragraph("How we measured", H1))
    add(Paragraph("Each gauge sends the level of the water every ten minutes. We compute the tide from the moon and the sun with six harmonic parts, fitted to the readings since the gauge was put up, and what is left over is the surge. The parts are in the table. The mean error on calm days is 1.4 cm.", TEXT))
    add(grid([["Part", "Period (hours)", *(g for g, _ in GAUGES)]] + [[n, f"{t:.4f}", *(f"{SIZES[g][i]:.2f} m" for g, _ in GAUGES)] for i, (n, t) in enumerate(PARTS)], [22, 34, 26, 26, 26, 26]))
    add(Paragraph("Table 2. The parts of the tide at each gauge.", CAPTION))
    add(Paragraph("All times are in UTC, and all levels in metres above the lowest tide of the chart. The readings can be had as a table, in <font name='Courier'>readings.csv</font> and <font name='Courier'>readings.parquet</font>.", TEXT))
    add(Paragraph("Thanks", H2))
    add(Paragraph("To Ingrid Solheim and the night shift of the harbour office, to Amara Nwosu for the wind at the lighthouse, and to the volunteers in Brannoch, who stood on a pier in the dark with a torch and a pencil.", TEXT))
    doc.multiBuild(story)
    stamp(p, "2026-12-15 16:48")


def start_at(start, i):
    return start + timedelta(minutes=10 * i)


def _jpeg(im, q=88):
    out = io.BytesIO()
    im.convert("RGB").save(out, "JPEG", quality=q)
    out.seek(0)
    return out


def grid(rows, widths):
    return Table(rows, [w * mm for w in widths], style=TableStyle([
        ("FONT", (0, 0), (-1, -1), "Helvetica", 8.8), ("FONT", (0, 0), (-1, 0), "Helvetica-Bold", 8.8), ("TEXTCOLOR", (0, 0), (-1, -1), INK),
        ("TEXTCOLOR", (0, 0), (-1, 0), colors.white), ("BACKGROUND", (0, 0), (-1, 0), TERN), ("ROWBACKGROUNDS", (0, 1), (-1, -1), [colors.white, PALE]),
        ("ALIGN", (1, 0), (-1, -1), "RIGHT"), ("TOPPADDING", (0, 0), (-1, -1), 4.5), ("BOTTOMPADDING", (0, 0), (-1, -1), 4.5),
    ]))


CONTRACT = [
    ("What this is about", ["Ternhollow makes and looks after the maps of Skerrow Ferries: the printed timetable maps for winter and summer, the route diagrams on the screens of four ships, and the map on the website.", "The agreement starts on {{2027-01-01|%-d %B %Y}} and runs for a year. It goes on for another year unless one side ends it."]),
    ("What is included", ["Six days of work in each quarter. Days that are not used can be moved to the next quarter, but not further.", "Changes to a timetable are on the web map within two working days, and within four hours when a line is stopped.", "Ternhollow keeps the web map running. When it is down for more than an hour between 6:00 and 22:00, the month's fee for it is not charged."]),
    ("What it costs", ["€2,880.00 for each quarter, and €620.00 for running the web map. VAT of 20 % is added to both.", "Further days cost €480.00 each and are agreed on in writing before they start. Invoices are due after 30 days."]),
    ("Who owns the maps", ["Skerrow Ferries may use the finished maps wherever it likes, for as long as it likes. Ternhollow keeps the drawings and the data behind them, and may show the maps as examples of its work."]),
    ("What is not to be told", ["Both sides keep to themselves what they learn about the business of the other, also after the agreement has ended. This is not about what is public anyway."]),
    ("How it ends", ["Each side can end this with two months' notice, in writing, to the end of a quarter. Work that has been started is finished and paid."]),
    ("If something goes wrong", ["We talk first, on the phone and not by mail. If that doesn't help within two weeks, both sides ask the arbitration office in Port Averil, and accept what it says."]),
]


def contract():
    p = place(S + "Contracts/Skerrow Ferries, agreement {{2027-01-01|%Y}}.pdf")
    c = begin(p, T("Agreement for {{2027-01-01|%Y}}"), "Skerrow Ferries and Ternhollow")
    w, h = A4
    style = ParagraphStyle("c", parent=TEXT, fontSize=11, leading=16)

    def head(n):
        tern(c, 25 * mm, h - 24 * mm, 11 * mm)
        c.setFont("Helvetica", 8)
        c.setFillColor(GREY)
        c.drawRightString(w - 25 * mm, h - 20 * mm, T("Agreement for {{2027-01-01|%Y}}  ·  page ") + f"{n} of 3")

    head(1)
    c.setFillColor(INK)
    c.setFont("Times-Bold", 24)
    c.drawString(25 * mm, h - 48 * mm, "Agreement")
    c.setFont("Times-Roman", 12)
    c.drawString(25 * mm, h - 58 * mm, "between Skerrow Ferries, Pier 3, Port Averil,")
    c.drawString(25 * mm, h - 64 * mm, f"and Ternhollow, {STREET}, {TOWN}")
    y, n, page = h - 80 * mm, 0, 1
    for title, parts in CONTRACT:
        n += 1
        flows = [Paragraph(f"{n}.  {title}", ParagraphStyle("ch", parent=H2, fontSize=12.4, leading=17))] + [Paragraph(f"{n}.{i}  {T(t)}", style) for i, t in enumerate(parts, 1)]
        need = sum(f.wrap(160 * mm, 500 * mm)[1] + 7 for f in flows)
        if y - need < 28 * mm:
            c.showPage()
            page += 1
            head(page)
            y = h - 42 * mm
        for f in flows:
            _, fh = f.wrap(160 * mm, 500 * mm)
            f.drawOn(c, 25 * mm, y - fh)
            y -= fh + 6
        y -= 7
    c.showPage()
    head(page + 1)
    c.setFillColor(INK)
    c.setFont("Times-Bold", 16)
    c.drawString(25 * mm, h - 46 * mm, "Signatures")
    c.setFont("Times-Roman", 11.5)
    c.drawString(25 * mm, h - 56 * mm, "Two copies, one for each side. A picture of a signature is fine for both of us.")
    for x, who, what, signed in ((25, "Hana Kobayashi", "for Skerrow Ferries", True), (112, "Maya Halvorsen", "for Ternhollow", False)):
        c.setStrokeColor(INK)
        c.setLineWidth(0.8)
        c.line(x * mm, h - 104 * mm, (x + 68) * mm, h - 104 * mm)
        c.setFont("Helvetica", 9)
        c.setFillColor(INK)
        c.drawString(x * mm, h - 109.5 * mm, f"{who}, {what}")
        c.setFillColor(GREY)
        c.drawString(x * mm, h - 115 * mm, T("Port Averil, {{2026-12-14|%-d %B %Y}}") if signed else "Place and date")
        if signed:
            scrawl(c, x * mm + 8, h - 101 * mm)
    c.save()
    stamp(p, "2026-12-14 17:20")


def scrawl(c, x, y):
    """A signature, as a line of a pen."""
    c.saveState()
    c.setStrokeColor(colors.HexColor("#1d3f8a"))
    c.setLineWidth(1.5)
    c.setLineCap(1)
    c.setLineJoin(1)
    p = c.beginPath()
    p.moveTo(x, y + 4)
    for i in range(1, 260):
        t = i / 260
        px = x + 150 * t + 9 * math.sin(t * 41)
        py = y + 15 + 17 * math.sin(t * 47 + 1) * (1 - t) ** 0.7 * (0.55 + 0.45 * math.sin(t * 13)) + 5 * math.sin(t * 9)
        p.lineTo(px, py)
    p.moveTo(x - 6, y + 3)
    p.curveTo(x + 50, y - 5, x + 120, y + 9, x + 168, y + 2)
    c.drawPath(p)
    c.restoreState()


def form():
    """The harbour's form for a berth, with fields that can be filled in."""
    p = place("Documents/Forms/Berth application {{2027-05-01|%Y}}.pdf")
    c = begin(p, T("Application for a berth, {{2027-05-01|%Y}}"), "To be filled in", "Port Averil Harbour Office")
    w, h = A4
    c.setFillColor(colors.HexColor("#1f4e4a"))
    c.rect(0, h - 34 * mm, w, 34 * mm, stroke=0, fill=1)
    c.setFillColor(colors.white)
    c.setFont("Helvetica-Bold", 18)
    c.drawString(22 * mm, h - 18 * mm, "Application for a berth")
    c.setFont("Helvetica", 10)
    c.drawString(22 * mm, h - 26 * mm, T("Port Averil Harbour Office  ·  season of {{2027-05-01|%Y}}"))
    f = c.acroForm
    line = dict(borderStyle="solid", borderWidth=0.8, borderColor=colors.HexColor("#9ab3ae"), fillColor=colors.HexColor("#f5f9f8"), textColor=INK, fontName="Helvetica", fontSize=11, forceBorder=True)

    def field(name, label, x, y, wide, tip="", **more):
        c.setFillColor(GREY)
        c.setFont("Helvetica", 8.4)
        c.drawString(x * mm, y * mm + 25, label)
        f.textfield(name=name, tooltip=tip or label, x=x * mm, y=y * mm, width=wide * mm, height=20, **line, **more)

    def title(t, y):
        c.setFillColor(colors.HexColor("#1f4e4a"))
        c.setFont("Helvetica-Bold", 11.5)
        c.drawString(22 * mm, y * mm, t)

    title("1.  Who are you?", 248)
    field("name", "Name", 22, 230, 80)
    field("phone", "Phone", 108, 230, 80)
    field("email", "E-mail", 22, 214, 80)
    field("street", "Street and place", 108, 214, 80)
    title("2.  Your boat", 200)
    field("boat", "Name of the boat", 22, 182, 80)
    field("length", "Length, in metres", 108, 182, 37)
    field("draught", "Draught, in metres", 151, 182, 37)
    c.setFillColor(GREY)
    c.setFont("Helvetica", 8.4)
    c.drawString(22 * mm, 166 * mm + 25, "Kind")
    f.choice(name="kind", tooltip="Kind of boat", value="Sailing boat", options=["Sailing boat", "Motor boat", "Rowing boat", "Fishing boat", "Something else"], x=22 * mm, y=166 * mm, width=80 * mm, height=20, **line)
    c.setFillColor(INK)
    c.setFont("Helvetica", 10)
    for i, (v, t) in enumerate((("water", "Shore power and water"), ("shed", "A place in the winter shed"), ("list", "Put me on the waiting list if there is no berth"))):
        f.checkbox(name=v, tooltip=t, x=108 * mm, y=(171.5 - i * 7) * mm, size=13, buttonStyle="check", borderColor=colors.HexColor("#9ab3ae"), fillColor=colors.HexColor("#f5f9f8"), textColor=INK, forceBorder=True)
        c.drawString(115 * mm, (172.4 - i * 7) * mm, t)
    title("3.  When?", 146)
    for i, (v, t) in enumerate((("year", "The whole year"), ("summer", "May to September"), ("guest", "Only for some days"))):
        f.radio(name="season", tooltip=t, value=v, selected=v == "summer", x=(22 + i * 56) * mm, y=136 * mm, size=13, buttonStyle="circle", borderColor=colors.HexColor("#9ab3ae"), fillColor=colors.HexColor("#f5f9f8"), textColor=INK, forceBorder=True)
        c.setFillColor(INK)
        c.drawString((29 + i * 56) * mm, 137 * mm, t)
    title("4.  Anything else?", 122)
    f.textfield(name="notes", tooltip="Anything else", x=22 * mm, y=84 * mm, width=166 * mm, height=34 * mm, fieldFlags="multiline", **line)
    c.setFillColor(INK)
    c.setFont("Helvetica", 9)
    c.drawString(22 * mm, 72 * mm, T("Fees for {{2027-05-01|%Y}}: €38 for each metre and month, €9 for shore power. Guests pay €22 a night."))
    c.line(22 * mm, 48 * mm, 92 * mm, 48 * mm)
    c.setFillColor(GREY)
    c.setFont("Helvetica", 8.4)
    c.drawString(22 * mm, 43.6 * mm, "Date and signature")
    c.drawString(22 * mm, 20 * mm, T("Please send this to ingrid@harbour-office.example by {{2027-02-28|%-d %B %Y}}. 1 Customs Quay, Port Averil, 555-0121."))
    c.save()
    stamp(p, "2026-12-09 09:14")


def scanned_page(lines, seed, size=(1654, 2339), angle=0.7, title=None):
    """A typed page as a scanner sees it: a little turned, with uneven ink, dust and the shadow of the fold."""
    r = np.random.default_rng(seed)
    w, h = size
    im = Image.new("L", (w, h), 255)
    d = ImageDraw.Draw(im)
    f = font("type", 31)
    y = 250
    if title:
        d.text((200, y), title, font=font("type", 40), fill=20, stroke_width=1, stroke_fill=20)
        y += 110
    for ln in lines:
        x = 200
        for ch in ln:
            d.text((x, y + int(r.integers(-1, 2))), ch, font=f, fill=int(r.integers(18, 84)))
            x += 18.6
        y += 47
    im = im.rotate(angle, resample=Image.BICUBIC, fillcolor=255).filter(ImageFilter.GaussianBlur(0.75))
    a = np.asarray(im, np.float32) / 255
    paper = np.array([0.955, 0.935, 0.885], np.float32)
    x = np.linspace(-1, 1, w)[None, :]
    yy = np.linspace(-1, 1, h)[:, None]
    light = 1 - 0.05 * (x**2 + yy**2) - 0.10 * np.exp(-(((yy - 0.02) / 0.006) ** 2)) - 0.12 * smooth_edge(x)
    noise = r.normal(0, 0.012, (h, w))
    out = (a * 0.86 + 0.14)[..., None] * paper * light[..., None] + noise[..., None]
    out = Image.fromarray((np.clip(out, 0, 1) * 255).astype(np.uint8))
    d = ImageDraw.Draw(out)
    for _ in range(70):
        px, py, s = r.integers(0, w), r.integers(0, h), r.random() * 2.2
        d.ellipse((px, py, px + s, py + s), fill=(120, 112, 100))
    for py in (0.25, 0.72):
        d.ellipse((60, h * py - 26, 112, h * py + 26), fill=(196, 190, 178), outline=(150, 144, 132))
    return out


def smooth_edge(x):
    return np.clip((np.abs(x) - 0.965) / 0.035, 0, 1)


SCAN = [
    ("BRANNOCH PARISH COUNCIL", ["", "Minutes of the meeting in the reading room", "9 March 1894", "", "Present: the Reverend A. Mackeller, Mr. T. Oyster,", "Mrs. E. Halvorsen, Mr. J. Pike (clerk).", "", "1. The clerk read the letter of the surveyor, who has", "   finished fourteen sheets of the parish map and asks for", "   a further sum of 6 pounds for the fifteenth.", "", "2. Mrs. Halvorsen said that the fifteenth sheet shows only", "   water. The surveyor holds that the water is the point.", "", "3. It was agreed, by three to one, to pay for the water.", "", "4. Mr. Pike will see to a dry cupboard for the sheets.", "", "", "There being nothing else, the meeting closed at", "a quarter past nine.", "", "", "                               J. Pike, clerk"]),
    ("LIST OF THE SHEETS", ["", " 1   Brannoch, the town and the pier", " 2   The market cross and the mill", " 3   Eider Bay", " 4   The Anvil, north side", " 5   The Anvil, south side", " 6   Peat roads", " 7   The common", " 8   Farms from Hill End to the ford", " 9   The ford", "10   The narrows, with depths", "11   Gull Rocks", "12   The kelp shore", "13   The new road (not yet built)", "14   The new road (as built)", "15   Water", "", "", "Sheets 1 to 14 seen and counted, 2 April 1894.", "Sheet 15 is lent to Mr. T. Oyster."]),
]


def scan():
    p = place(S + "Projects/Brannoch parish map/Minutes 1894 (scan).pdf")
    c = begin(p, "Scan", author="Brannoch Library Trust")
    for i, (title, lines) in enumerate(SCAN):
        im = scanned_page(lines, 40 + i, title=title, angle=(0.7, -0.5)[i])
        c.drawImage(ImageReader(_jpeg(im, 78)), 0, 0, A4[0], A4[1])
        c.showPage()
    c.save()
    stamp(p, "2025-02-18 11:25")
    im = scanned_page(SCAN[1][1], 77, title=SCAN[1][0], angle=1.3).resize((1240, 1754))
    q = place(S + "Projects/Brannoch parish map/scan-0002.tiff")
    im.save(q, compression="tiff_lzw", dpi=(150, 150))
    stamp(q, "2025-02-18 11:31")


def ticket():
    """Smaller PDFs: a boarding pass and a certificate."""
    p = place("Documents/Travel/Boarding pass PAV-KEL.pdf")
    c = begin(p, "Boarding pass", author="Skerrow Ferries", size=(180 * mm, 75 * mm))
    c.setFillColor(TERN)
    c.rect(0, 0, 180 * mm, 75 * mm, stroke=0, fill=1)
    c.setFillColor(colors.white)
    c.roundRect(6 * mm, 6 * mm, 118 * mm, 63 * mm, 4 * mm, stroke=0, fill=1)
    c.roundRect(127 * mm, 6 * mm, 47 * mm, 63 * mm, 4 * mm, stroke=0, fill=1)
    c.setFillColor(TERN)
    c.setFont("Helvetica-Bold", 12)
    c.drawString(12 * mm, 58 * mm, "SKERROW FERRIES")
    c.setFont("Helvetica-Bold", 27)
    c.drawString(12 * mm, 41 * mm, "PAV")
    c.drawString(66 * mm, 41 * mm, "KEL")
    c.setStrokeColor(RUST)
    c.setLineWidth(1.6)
    c.setDash(4, 3)
    c.line(35 * mm, 44.4 * mm, 62 * mm, 44.4 * mm)
    c.setDash()
    c.setFont("Helvetica", 8)
    c.setFillColor(GREY)
    for x, y, k, v in ((12, 32, "PASSENGER", "HALVORSEN / MAYA"), (66, 32, "DATE", D("2025-09-18").strftime("%-d %b %Y").upper()), (12, 19, "LEAVES", "14:05"), (40, 19, "ARRIVES", "16:40"), (66, 19, "DECK", "Car, lane 2"), (133, 50, "SEAT", "None needed"), (133, 38, "WITH", "1 car, 3 cases")):
        c.setFont("Helvetica", 6.6)
        c.setFillColor(GREY)
        c.drawString(x * mm, y * mm, k)
        c.setFont("Helvetica-Bold", 10)
        c.setFillColor(INK)
        c.drawString(x * mm, (y - 5) * mm, v)
    r = rng("ticket")
    x = 133 * mm
    c.setFillColor(INK)
    while x < 167 * mm:
        bar = float(r.integers(1, 4)) * 0.55
        c.rect(x, 11 * mm, bar, 15 * mm, stroke=0, fill=1)
        x += bar + float(r.integers(1, 4)) * 0.55
    c.save()
    stamp(p, "2025-09-10 12:44")
    p = place("Documents/Health/First aid certificate.pdf")
    c = begin(p, "First aid", author="Averil Sound Lifeboat", size=(A4[1], A4[0]))
    w, h = A4[1], A4[0]
    c.setStrokeColor(RUST)
    for i, lw in ((10, 2.4), (13, 0.7)):
        c.setLineWidth(lw)
        c.rect(i * mm, i * mm, w - 2 * i * mm, h - 2 * i * mm)
    c.setFillColor(INK)
    for y, f, s, t in ((160, "Times-Roman", 15, "Averil Sound Lifeboat"), (136, "Times-Bold", 38, "First Aid at Sea"), (112, "Times-Italic", 16, "Maya Halvorsen"), (100, "Times-Roman", 13, "has taken part in the course of two days, and got the dummy to breathe."), (52, "Times-Roman", 12, T("Port Averil, {{2025-03-23|%-d %B %Y}}"))):
        c.setFont(f, s)
        c.drawCentredString(w / 2, y * mm, t)
    tern(c, w / 2 - 12 * mm, 64 * mm, 24 * mm, RUST)
    c.save()
    stamp(p, "2025-03-23 17:30")


def tax_return(year, rows):
    """The yearly summary: what the tables say, on one page."""
    p = place(f"Documents/Taxes/{year}/Summary {year}.pdf")
    c = begin(p, f"Summary {year}")
    w, h = A4
    tern(c, 25 * mm, h - 32 * mm, 14 * mm)
    c.setFillColor(INK)
    c.setFont("Times-Bold", 22)
    c.drawString(45 * mm, h - 28 * mm, f"Summary for {year}")
    t = grid([["", "Amount"], *[[k, money(v)] for k, v in rows]], [110, 50])
    _, th = t.wrap(0, 0)
    t.drawOn(c, 25 * mm, h - 50 * mm - th)
    c.setFont("Helvetica", 9)
    c.setFillColor(GREY)
    c.drawString(25 * mm, h - 60 * mm - th, "Sums of all invoices by their date. Costs are from the ledger.")
    c.save()
    stamp(p, back(date(year + 1, 3, 14)))

