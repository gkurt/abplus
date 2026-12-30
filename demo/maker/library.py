"""A book, notebooks, web pages, mails and archives."""

import base64
import gzip
import io
import os
import re
import lzma
import plistlib
import shutil
import tarfile
import tempfile
from datetime import timedelta
from email.message import EmailMessage
from email.policy import SMTP
from html import escape
from pathlib import Path

import numpy as np

from .core import MAC, D, DT, T, money, place, put, run, stamp
from .packs import pack
from .world import JONAS, MAIL, MAYA, PRIYA, TOMAS, ferry_invoice

S = "Documents/Studio/"

# The book

CHAPTERS = [
    ("January", "The Matches", [
        "The lamp at Kelda Point has two hundred and twelve steps below it, and I was told on my first evening that everybody counts two hundred and eleven. I counted them in the dark with a box of matches between my teeth. There were two hundred and eleven.",
        "“You missed the one you were standing on,” said Mr. Tallow, who had kept the light for thirty-one years and was leaving in the morning. He said it kindly. He had been waiting all day to say it.",
        "He showed me the wick, the oil and the clockwork. He showed me the book in which one writes the hour of lighting, the hour of putting out, and the weather in one word. He had written <i>grey</i> for the whole of November.",
        "“And if something happens?” I asked.",
        "“Then you write it down,” he said, “and light the lamp.”",
    ]),
    ("February", "One Word for the Weather", [
        "One word is not enough, and it is also too many. In the first week I wrote <i>wind</i> four times, and then felt that I had used it up.",
        "The supply boat came on the ninth with flour, oil, a letter from my sister, and a hen. Nobody had ordered the hen. The men in the boat said that it had been standing on the pier at Port Averil with a label on its leg, and that the label said <i>Kelda</i>.",
        "I looked at the label. It did say Kelda, in a neat hand, in ink. I have named her Monday, which was the day, and I have put her in the oil store, where it is warm.",
        "In the book I wrote: <i>hen</i>.",
    ]),
    ("March", "The Ship That Thanked Us", [
        "At ten minutes past three in the night of the fourteenth a ship passed close under the stacks, much too close, and I stood at the rail with my hands around the iron as if I could hold it off.",
        "It went by. A small light on its deck went out, came back, went out, came back. I did not know the signal and looked for it in the red book, and then in the older one with the broken spine.",
        "It was not in either. I asked the harbour master when the boat came again, and he scratched his neck for a while.",
        "“That's no signal,” he said. “That's somebody taking his hat off in front of a lantern.”",
    ]),
    ("April", "Paint", [
        "The tower is painted in April, red and white, and it takes nineteen days if the weather is dry. The weather was not dry.",
        "One paints from the top. One hangs in a chair that is a plank, with a bucket on either side, and learns a great deal about the character of the person who tied the knots. I had tied them myself.",
        "By the end of the month I had finished the white. From the sea, I was told, it looked like a tower that had lost its scarf. Two captains wrote to complain. A third wrote that he had never been able to tell red from any other colour, that he had navigated by the shape for twenty years, and that I should take my time.",
    ]),
    ("May", "Visitors", [
        "People come in May. They climb the steps, count them, and tell me the number. I have learned to say “very good”.",
        "A girl of about seven asked whether the light goes out to the ships or the ships come in to the light. I said that I had never thought about it. She said that she would think about it, and let me know.",
        "Monday has laid an egg every day since the fourth, except on the Sunday when the bishop came.",
    ]),
    ("June", "The Night That Didn't Come", [
        "In June there is hardly any night. I light the lamp at a quarter to twelve, and before the tea is cold I put it out. The book looks like the work of somebody who cannot make up his mind.",
        "There was a letter from the girl. It was short. <i>The light stays where it is,</i> she had written. <i>It is the dark that moves.</i>",
        "I have copied it into the back of the book, where Mr. Tallow keeps his recipe for soap.",
    ]),
]


def book():
    from .pictures import tern_book_cover

    out = io.BytesIO()
    tern_book_cover().save(out, "JPEG", quality=90)
    css = "body{font-family:Georgia,serif;line-height:1.55;margin:0 6%}h1{font-weight:normal;font-size:1.9em;margin:2.2em 0 .1em}h2{font-weight:normal;font-style:italic;color:#8a5a44;margin:0 0 2em;font-size:1.15em}p{margin:0;text-indent:1.4em}p.first{text-indent:0}p.first::first-letter{font-size:2.9em;float:left;line-height:.85;padding:.06em .08em 0 0;color:#8a5a44}.cover{margin:0;text-align:center}.cover img{max-width:100%}.sep{text-align:center;margin:2em 0;color:#8a5a44}"
    page = lambda title, body: f'<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE html>\n<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="en"><head><title>{title}</title><link rel="stylesheet" href="style.css"/></head><body>{body}</body></html>'
    files = [("mimetype", "application/epub+zip"), ("META-INF/container.xml", '<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>')]
    texts = [("cover", "Cover", '<div class="cover"><img src="cover.jpg" alt="The Lamplighter\'s Year"/></div>'), ("front", "To the reader", "<h1>The Lamplighter's Year</h1><h2>being the notes of a keeper of the light at Kelda Point</h2><p class=\"first\">I found these pages behind the oil store in the summer of my retirement, in a tin that had held biscuits. I have changed nothing but the spelling, and only where it was mine.</p><p class=\"sep\">E. M. H.-P.</p>")]
    for i, (month, name, paras) in enumerate(CHAPTERS, 1):
        body = f"<h1>{month}</h1><h2>{escape(name)}</h2>" + "".join(f'<p{" class=" + chr(34) + "first" + chr(34) if k == 0 else ""}>{p}</p>' for k, p in enumerate(paras))
        texts.append((f"c{i}", f"{month}: {name}", body))
    manifest = "".join(f'<item id="{i}" href="{i}.xhtml" media-type="application/xhtml+xml"/>' for i, *_ in texts)
    files.append(("OEBPS/book.opf", T(f'<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">urn:uuid:00000000-0000-4000-8000-000000001868</dc:identifier><dc:title>The Lamplighter\'s Year</dc:title><dc:creator>E. M. Holloway-Pike</dc:creator><dc:language>en</dc:language><dc:publisher>Pike &amp; Daughter</dc:publisher><dc:date>{{{{2023-11-06}}}}</dc:date><meta property="dcterms:modified">{{{{2023-11-06}}}}T09:00:00Z</meta><meta name="cover" content="cover-image"/></metadata><manifest><item id="cover-image" href="cover.jpg" media-type="image/jpeg" properties="cover-image"/><item id="css" href="style.css" media-type="text/css"/><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>{manifest}</manifest><spine>' + "".join(f'<itemref idref="{i}"/>' for i, *_ in texts) + "</spine></package>")))
    files.append(("OEBPS/nav.xhtml", page("Contents", '<nav epub:type="toc"><h1>Contents</h1><ol>' + "".join(f'<li><a href="{i}.xhtml">{escape(t)}</a></li>' for i, t, _ in texts[1:]) + "</ol></nav>")))
    files += [("OEBPS/style.css", css), ("OEBPS/cover.jpg", out.getvalue())]
    files += [(f"OEBPS/{i}.xhtml", page(escape(t), b)) for i, t, b in texts]
    put("Documents/Books/The Lamplighter's Year.epub", pack(files, "2024-12-24 10:00", ("mimetype",)), "2024-12-24 10:00")


# Notebooks

def notebooks(all_, start):
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.dates as md
    import matplotlib.pyplot as plt

    from .isles import GAUGES

    plt.rcParams.update({"font.size": 11, "axes.spines.top": False, "axes.spines.right": False, "axes.edgecolor": "#8a8276", "figure.dpi": 110, "savefig.facecolor": "white"})
    colours = {"PAV": "#26547c", "BRN": "#be5c3e", "LSR": "#6c8f4e", "KEL": "#b58a2c"}
    count = len(all_["PAV"][0])
    when = np.datetime64(start) + np.arange(count) * np.timedelta64(10, "m")

    def shot(fig):
        out = io.BytesIO()
        fig.savefig(out, format="png", bbox_inches="tight", metadata={"Software": "matplotlib"})
        plt.close(fig)
        return base64.b64encode(out.getvalue()).decode()

    cells, n = [], 0

    def text(t):
        cells.append({"cell_type": "markdown", "id": f"c{len(cells):02}", "metadata": {}, "source": T(t).splitlines(True)})

    def code(t, *outputs):
        nonlocal n
        n += 1
        outs = []
        for o in outputs:
            if isinstance(o, tuple):
                outs.append({"output_type": "execute_result", "execution_count": n, "metadata": {}, "data": {"text/html": o[0].splitlines(True), "text/plain": ["<table>"]}})
            elif o.startswith("PNG"):
                outs.append({"output_type": "display_data", "metadata": {}, "data": {"image/png": o[3:], "text/plain": ["<Figure size 990x440 with 1 Axes>"]}})
            else:
                outs.append({"output_type": "stream", "name": "stdout", "text": o.splitlines(True)})
        cells.append({"cell_type": "code", "id": f"c{len(cells):02}", "execution_count": n, "metadata": {}, "source": T(t).splitlines(True), "outputs": outs})

    def save(path, when_):
        put(path, {"cells": list(cells), "metadata": {"kernelspec": {"display_name": "Python 3", "language": "python", "name": "python3"}, "language_info": {"name": "python", "version": "3.14.2"}}, "nbformat": 4, "nbformat_minor": 5}, when_)

    a = int((DT("2026-12-04 00:00") - start).total_seconds() / 600)
    cut = slice(a, a + 288)
    diffs = {g: v[1] - v[0] for g, v in all_.items()}
    text("# The storm of {{2026-12-05|%-d %B}}\n\nHow high was the surge, and when did each island see it? The numbers come from `readings.parquet`, which has a year of readings of our four gauges.")
    total = sum(int((~v[5]).sum()) for v in all_.values())
    code('import pandas as pd\nimport matplotlib.pyplot as plt\n\nreadings = pd.read_parquet("data/readings.parquet")\nlen(readings), readings["gauge"].unique().tolist()', f"({total}, ['PAV', 'BRN', 'LSR', 'KEL'])\n")
    rows = ""
    for g, v in all_.items():
        rows += f"<tr><th>{g}</th><td>{v[1].mean():.2f}</td><td>{v[1].max():.2f}</td><td>{v[1].min():.2f}</td><td>{diffs[g].max():.2f}</td></tr>"
    code('readings.groupby("gauge").agg(mean=("level_m", "mean"), highest=("level_m", "max"), lowest=("level_m", "min"), surge=("surge_m", "max")).round(2)', (f'<table border="1" class="dataframe"><thead><tr><th></th><th>mean</th><th>highest</th><th>lowest</th><th>surge</th></tr></thead><tbody>{rows}</tbody></table>',))
    text("## What is a surge?\n\nThe tide is a sum of waves whose periods are known to the second, because the moon and the sun are on time:\n\n$$h(t) = h_0 + \\sum_{i} A_i \\cos\\left(\\frac{2\\pi t}{T_i} - \\phi_i\\right)$$\n\nWhat is left when we take $h(t)$ away from what was measured is the weather. That is the **surge**.")
    fig, ax = plt.subplots(figsize=(9, 4))
    for g, name in GAUGES:
        ax.plot(when[cut], diffs[g][cut], color=colours[g], lw=2, label=name)
    ax.axhline(0.5, color="#8a8276", lw=1, ls=":")
    ax.text(when[a + 3], 0.52, "alert", color="#8a8276", fontsize=9)
    ax.set_ylabel("Surge, m")
    ax.xaxis.set_major_formatter(md.DateFormatter("%d %b\n%H:%M"))
    ax.legend(frameon=False)
    code('storm = readings.set_index("time").loc["{{2026-12-04}}":"{{2026-12-05}}"]\n\nfig, ax = plt.subplots(figsize=(9, 4))\nfor gauge, part in storm.groupby("gauge", sort=False):\n    ax.plot(part.index, part["surge_m"], label=NAMES[gauge], color=COLOURS[gauge])\nax.axhline(0.5, color="grey", ls=":")\nax.set_ylabel("Surge, m")\nax.legend(frameon=False)', "PNG" + shot(fig))
    g = "PAV"
    fig, ax = plt.subplots(figsize=(9, 4))
    ax.fill_between(when[cut], all_[g][0][cut], all_[g][1][cut], color="#be5c3e", alpha=0.25, lw=0)
    ax.plot(when[cut], all_[g][0][cut], color="#8a8276", lw=1.4, label="Tide alone")
    ax.plot(when[cut], all_[g][1][cut], color="#26547c", lw=2.2, label="Measured")
    ax.axhline(5.2, color="#be5c3e", lw=1)
    ax.text(when[a + 3], 5.26, "the quay floods", color="#be5c3e", fontsize=9)
    ax.set_ylim(0, 5.9)
    ax.set_ylabel("Port Averil, m")
    ax.xaxis.set_major_formatter(md.DateFormatter("%d %b\n%H:%M"))
    ax.legend(frameon=False, loc="lower left")
    text(f"## How close was it?\n\nThe quay in Port Averil floods at 5.20 m. We came within **{round((5.2 - all_[g][1][cut].max()) * 100)} cm** of it.")
    code('port = storm[storm["gauge"] == "PAV"]\nplt.fill_between(port.index, port["predicted_m"], port["level_m"], alpha=0.25)\nplt.axhline(5.20)\nprint(f"{5.20 - port[\'level_m\'].max():.2f} m to spare")', f"{5.2 - all_[g][1][cut].max():.2f} m to spare\n", "PNG" + shot(fig))
    order = sorted(diffs, key=lambda q: -diffs[q][cut].max())
    text("## In words\n\n" + "\n".join(f"{i}. {dict(GAUGES)[q]}: {diffs[q][cut].max():.2f} m" for i, q in enumerate(order, 1)) + "\n\n> Next: the same for the storms of last winter. Ask Ingrid for the logbook.")
    code('assert storm["quality"].eq("ok").mean() > 0.99\nstorm.to_csv("data/storm.csv")')
    save("Projects/tide-analysis/Storm of {{2026-12-05|%-d %B}}.ipynb", "2026-12-14 17:32")

    cells.clear()
    n = 0
    pav = all_["PAV"]
    text("# A year at the quay\n\nIs the sea getting warmer in the harbour, or do I only want it to be?")
    fig, ax = plt.subplots(figsize=(9, 3.6))
    days = pav[2][: count // 144 * 144].reshape(-1, 144)
    ax.fill_between(when[::144][: len(days)], days.min(1), days.max(1), color="#26547c", alpha=0.25, lw=0)
    ax.plot(when[::144][: len(days)], days.mean(1), color="#26547c", lw=1.8)
    ax.set_ylabel("Water, °C")
    ax.xaxis.set_major_formatter(md.DateFormatter("%b"))
    code('water = readings[readings["gauge"] == "PAV"].set_index("time")["water_temp_c"]\ndaily = water.resample("D").agg(["min", "mean", "max"])\nplt.fill_between(daily.index, daily["min"], daily["max"], alpha=0.25)\nplt.plot(daily.index, daily["mean"])', "PNG" + shot(fig))
    h, bins = np.histogram(diffs["PAV"], 60)
    fig, ax = plt.subplots(figsize=(9, 3.6))
    ax.bar(bins[:-1], h, width=np.diff(bins), color="#be5c3e", align="edge")
    ax.set_yscale("log")
    ax.set_xlabel("Surge, m")
    ax.set_ylabel("Readings")
    text("## How often is the water where it should not be?")
    code('plt.hist(port["surge_m"], bins=60, log=True)\nprint(f"{(port[\'surge_m\'] > 0.5).mean():.2%} of the year above the limit for an alert")', f"{(diffs['PAV'] > 0.5).mean():.2%} of the year above the limit for an alert\n", "PNG" + shot(fig))
    code('trend(water, years=10)', "\x1b[31mValueError\x1b[0m: one year is not a trend, Maya\n")
    save("Projects/tide-analysis/A year at the quay.ipynb", "2026-10-30 16:11")


# Web pages

PAGE = """<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>How to read a tide table</title>
<style>
  body {{ font: 18px/1.65 Georgia, serif; color: #2b2b2b; background: #fbfaf6; max-width: 42rem; margin: 3rem auto; padding: 0 1.5rem }}
  h1 {{ font-size: 2.4rem; line-height: 1.15; font-weight: normal; margin-bottom: .3rem }}
  .by {{ color: #8a8276; font: 14px Helvetica, sans-serif; margin-bottom: 2rem }}
  h2 {{ font: 600 1.15rem Helvetica, sans-serif; margin-top: 2.2rem }}
  table {{ border-collapse: collapse; width: 100%; font: 15px Helvetica, sans-serif }}
  td, th {{ text-align: left; padding: .5rem .6rem; border-bottom: 1px solid #ddd6c4 }}
  figure {{ margin: 2rem 0 }} img {{ width: 100%; border-radius: 6px }} figcaption {{ color: #8a8276; font-size: 15px }}
  .tip {{ background: #e8f0f2; padding: 1rem 1.2rem; border-left: 4px solid #26547c }}
</style>
</head>
<body>
<h1>How to read a tide table</h1>
<div class="by">The Averil Sound Almanac · {date}</div>
<p>There are four numbers for each day, and most people only look at two of them. That is how they get wet.</p>
<figure><img src="{src}" alt="The harbour at blue hour"><figcaption>High water at the customs quay. Two hours earlier you could have walked under it.</figcaption></figure>
<h2>The four numbers</h2>
<table><tr><th>In the table</th><th>What it means</th></tr>
<tr><td>High water</td><td>The time when the sea stops coming in, and how high it is then</td></tr>
<tr><td>Low water</td><td>The same, the other way round</td></tr>
<tr><td>Range</td><td>High less low. When it is large, the water also runs faster</td></tr>
<tr><td>Springs, neaps</td><td>The large tides after a full or new moon, and the small ones between</td></tr></table>
<h2>The rule of twelfths</h2>
<p>In six hours the sea rises by one twelfth, two, three, three, two and one. So in the middle two hours half of all the water arrives. Don't be on the sandbank then.</p>
<p class="tip">The table doesn't know about the wind. A strong one from the west adds half a metre, and the table will still look very sure of itself.</p>
</body>
</html>
"""


def web():
    from PIL import Image

    from .photos import BLUE, HARBOUR
    from .places import Fjord

    im = Image.fromarray(Fjord(seed=71, houses=HARBOUR, quay=184.0, eye=7.0, at=(26.0, 0.0), shore_w=6.0, fine=(180, 215, 0.1), snow=2500.0, peak=340.0, cloud=0.6, fov=44.0, **BLUE).picture(1200, 700))
    out = io.BytesIO()
    im.save(out, "JPEG", quality=86)
    jpg = out.getvalue()
    date = T("{{2026-11-02|%-d %B %Y}}")
    url = "https://almanac.example/how-to-read-a-tide-table"
    put("Downloads/How to read a tide table.html", PAGE.format(date=date, src="data:image/jpeg;base64," + base64.b64encode(jpg).decode()), "2026-11-02 21:14")
    archive = {"WebMainResource": {"WebResourceData": PAGE.format(date=date, src="harbour.jpg").encode(), "WebResourceURL": url, "WebResourceMIMEType": "text/html", "WebResourceTextEncodingName": "UTF-8", "WebResourceFrameName": ""}, "WebSubresources": [{"WebResourceData": jpg, "WebResourceURL": "https://almanac.example/harbour.jpg", "WebResourceMIMEType": "image/jpeg"}]}
    put("Documents/Notes/Saved pages/How to read a tide table.webarchive", plistlib.dumps(archive, fmt=plistlib.FMT_BINARY), "2026-11-02 21:20")
    mark = "----=_page_boundary"
    wrap = lambda b: base64.encodebytes(b).decode().replace("\n", "\r\n")
    order = PAGE.format(date=date, src="harbour.jpg").replace("How to read a tide table", "Your order of paper samples").split("<p>")[0] + "<p>Thank you, Maya. Order <b>PD-20418</b> left our shop today.</p><table><tr><th>Paper</th><th>Sheets</th><th>Price</th></tr><tr><td>Matt, 120 g, 24 × 30 cm</td><td>25</td><td>€9.50</td></tr><tr><td>Matt, 150 g, 24 × 30 cm</td><td>25</td><td>€11.00</td></tr><tr><td>Post</td><td></td><td>€4.20</td></tr><tr><th>Together</th><th></th><th>€24.70</th></tr></table><p>Pike &amp; Daughter, printers since 1871</p></body></html>"
    order = order.replace("The Averil Sound Almanac · " + date, T("Pike &amp; Daughter · {{2026-12-11|%-d %B %Y}}"))
    head = f"From: <Saved by a browser>\r\nSnapshot-Content-Location: https://pikeprinters.example/orders/PD-20418\r\nSubject: Your order of paper samples\r\nDate: {DT('2026-12-11 14:02').strftime('%a, %d %b %Y %H:%M:%S')} -0000\r\nMIME-Version: 1.0\r\nContent-Type: multipart/related; type=\"text/html\"; boundary=\"{mark}\"\r\n\r\n"
    put("Downloads/Your order PD-20418.mhtml", (head + f"--{mark}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\nContent-Location: https://pikeprinters.example/orders/PD-20418\r\n\r\n{wrap(order.encode())}\r\n--{mark}--\r\n").encode(), "2026-12-11 14:03")


# Mail

def mail(path, when, sender, to, subject, text, attach=(), html=None, cc=None, reply=None):
    m = EmailMessage(policy=SMTP)
    name = lambda who: f"{who} <{ADDRESS[who]}>"
    m["From"], m["To"] = name(sender), ", ".join(name(t) for t in ([to] if isinstance(to, str) else to))
    if cc:
        m["Cc"] = name(cc)
    m["Subject"] = T(subject)
    m["Date"] = DT(when).strftime("%a, %d %b %Y %H:%M:%S +0000")
    ident = lambda w: f"<{DT(w).strftime('%Y%m%d.%H%M%S')}@{ADDRESS[sender].split('@')[1]}>"
    m["Message-ID"] = ident(when)
    if reply:
        m["In-Reply-To"] = m["References"] = f"<{DT(reply).strftime('%Y%m%d.%H%M%S')}@ternhollow.example>"
    m.set_content(T(text))
    if html:
        m.add_alternative(T(html), subtype="html")
    for file, kind in attach:
        p = place(file)
        m.add_attachment(p.read_bytes(), *kind.split("/"), filename=p.name) if kind != "text/csv" else m.add_attachment(p.read_bytes(), "text", "csv", filename=p.name)
    data = m.as_bytes()
    for i in range(9):
        # Python makes up a new mark for the parts each time.

        found = re.search(rb'boundary="(={5,}[^"]+)"', data)
        if not found:
            break
        data = data.replace(found[1], b"=_part_%d_ternhollow" % i)
    put(path, data, when)


HANA, INGRID, WALTER, AMARA, COLM, RUNA = "Hana Kobayashi", "Ingrid Solheim", "Walter Oyelaran", "Amara Nwosu", "Colm Rafferty", "Runa Halvorsen"
ADDRESS = {**MAIL, HANA: "hana@skerrowferries.example", INGRID: "ingrid@harbour-office.example", WALTER: "walter@mosslantern.example", AMARA: "amara@keldapoint.example", COLM: "colm@brannochlibrary.example", RUNA: "runa@halvorsen.example"}


def mails():
    inv = ferry_invoice()
    n, total, before = inv.number, money(inv.total), money(round((inv.net + 480) * 1.2, 2))
    P = S + "Mail/"
    y = "{{2027-01-01|%Y}}"
    mail(P + f"{{{{2026-11-25}}}} Invoice {n}.eml", "2026-11-25 16:44", MAYA, HANA, f"Invoice {n}", f"Dear Hana,\n\nthe winter maps are on the ships, and here is the invoice for phase 2: {n} over {before}.\n\nIt was a pleasure. Priya says the Kelda line is her favourite two millimetres of the year.\n\nMaya\n", [("Downloads/invoice.pdf", "application/pdf")])
    mail(P + f"{{{{2026-11-26}}}} Re Invoice {n}.eml", "2026-11-26 09:12", HANA, MAYA, f"Re: Invoice {n}", f"Hi Maya,\n\nthe maps are lovely. Two passengers have asked if they can buy them.\n\nOne thing on the invoice: it says 10.5 days for the timetable map, but your hours add up to 76, and that makes 9.5. Could you send me a new one? I'd like to have it paid before the holidays.\n\nHana\n\n> the winter maps are on the ships, and here is the invoice for phase 2: {n} over {before}.\n", reply="2026-11-25 16:44")
    mail(P + f"{{{{2026-11-27}}}} Corrected invoice {n}.eml", "2026-11-27 10:09", MAYA, HANA, f"Corrected: Invoice {n}", f"Dear Hana,\n\nyou are right, and I can't add. 76 hours are 9.5 days. Here is the corrected invoice with the same number, now {total}, and the list of hours.\n\nPlease throw the old one away.\n\nMaya\n", [("Downloads/invoice (1).pdf", "application/pdf"), (S + "Projects/Ferries, phase 2/Hours.xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")], cc=JONAS)
    mail(P + "{{2026-11-12}} False alarm last night.eml", "2026-11-12 08:20", MAYA, [HANA, AMARA, WALTER], "False alarm last night, and why", "Dear Hana, dear Amara, dear Walter,\n\nat 02:21 we told you that the sea at Kelda Point stood 1.42 m too high. It did not. The sea was fine. A clock was wrong.\n\nThe gauge had a new battery, and it came back thinking that it was already tomorrow. We compared the water of today with the tide of tomorrow. From 02:56 on, readings like that are refused.\n\nI am sorry that we woke you. The whole story will be in our notes tomorrow, and I will send them to you.\n\nMaya Halvorsen\nTernhollow, 555-0114\n")
    mail(P + "{{2026-12-14}} Agreement for next year.eml", "2026-12-14 17:31", HANA, MAYA, f"The agreement for {y}", f"Hi Maya,\n\nour side has signed. Please sign on page 3 and send it back before the {{{{2026-12-23|%-d}}}}rd, because after that nobody is here but the cat.\n\nI kept the four hours for stopped lines. The captains insisted.\n\nHana\n", [(S + f"Contracts/Skerrow Ferries, agreement {y}.pdf", "application/pdf")])
    html = """<div style="font-family:Helvetica,sans-serif;max-width:560px;color:#2b2b2b"><div style="background:#1f4e4a;color:#fff;padding:22px 26px;font-size:21px">Port Averil Harbour Office</div><div style="padding:24px 26px;border:1px solid #dfe6e4;border-top:0;line-height:1.55"><p>Dear Maya,</p><p>thank you for the report. I read it at my desk, and then again on the quay with a tape measure. <b>The lowest step is 31 cm below the others.</b> You said 30.</p><table style="border-collapse:collapse;width:100%;margin:14px 0"><tr style="background:#eef4f3"><td style="padding:8px">Raise the north steps</td><td style="padding:8px;text-align:right"><b>January</b></td></tr><tr><td style="padding:8px">Second gauge, on the breakwater</td><td style="padding:8px;text-align:right"><b>Send me an offer</b></td></tr><tr style="background:#eef4f3"><td style="padding:8px">Who closes the quay</td><td style="padding:8px;text-align:right"><b>I do</b></td></tr></table><p>Come by for coffee. The good machine is working again.</p><p>Ingrid Solheim<br><span style="color:#8a8276">Harbour master, 555-0121</span></p></div></div>"""
    mail(P + "{{2026-12-16}} Your report.eml", "2026-12-16 11:05", INGRID, MAYA, "Your report on the storm", "Dear Maya,\n\nthank you for the report. The lowest step is 31 cm below the others. You said 30.\n\nRaise the north steps: January\nSecond gauge: send me an offer\nWho closes the quay: I do\n\nCome by for coffee.\n\nIngrid Solheim\n", html=html)
    mail("Downloads/Bird no. 7.eml", "2026-12-10 19:26", TOMAS, [MAYA, PRIYA], "Bird no. 7 has landed", "Hola,\n\nthe gannet no longer looks angry. Now it looks disappointed, which is worse, but Priya will like it.\n\nFour to go. ¡Un abrazo!\nTomás\n")
    mail("Documents/Travel/Runa, flights.eml", "2026-12-12 20:48", RUNA, MAYA, "Tuesday!", "I land at 16:20 on {{2026-12-22|%A}}. I have two suitcases and a sledge. Don't ask.\n\nIs there still soup?\n\nR.\n")


# Archives

def archives():
    from .isles import HIGH, WIDE, heights, lonlat

    h = heights(1200)
    tiles = []
    for r in range(3):
        for c in range(4):
            part = h[r * 266 : r * 266 + 266 : 4, c * 300 : c * 300 + 300 : 4]
            lon, lat = lonlat(c * WIDE / 4, (r + 1) * HIGH / 3)
            text = f"ncols {part.shape[1]}\nnrows {part.shape[0]}\nxllcorner {lon}\nyllcorner {lat}\ncellsize 0.004\nNODATA_value -9999\n" + "\n".join(" ".join(f"{v:.1f}" for v in row) for row in part) + "\n"
            tiles.append((f"elevation/{'ABC'[r]}{c + 1}.asc", text))
    readme = place("Downloads/README.txt").read_text()
    inner = pack(tiles[:6], "2026-10-02 14:00")
    inner2 = tar([(n, t.encode()) for n, t in tiles[6:]], "2026-10-02 14:00", "gz")
    put("Downloads/skerrow-elevation.zip", pack([("skerrow-elevation/README.txt", readme), ("skerrow-elevation/north.zip", inner), ("skerrow-elevation/south.tar.gz", inner2), ("skerrow-elevation/licence.md", "# Licence\n\nUse it for anything. Say where it is from: *Port Averil Harbour Office*.\n")], "2026-10-02 14:05"), "2026-10-02 14:10")
    jar = [("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\nMain-Class: example.tiles.Main\nCreated-By: 21 (Ternhollow)\n"), ("example/tiles/Main.class", bytes.fromhex("cafebabe00000041") + b"\0" * 60), ("example/tiles/styles/winter.json", '{"land": "#e4e7e2", "water": "#b9ced8"}\n')]
    put("Downloads/tile-viewer-2.1.jar", pack(jar, "2026-05-11 12:00"), "2026-05-11 12:20")
    wheel = [("tidewatch/__init__.py", '__version__ = "2.3.1"\n'), ("tidewatch/errors.py", 'class ReadingInFuture(ValueError):\n    """A gauge says that it is later than it is."""\n'), ("tidewatch-2.3.1.dist-info/METADATA", "Metadata-Version: 2.4\nName: tidewatch\nVersion: 2.3.1\nSummary: The tide gauges of the Skerrow Isles\nAuthor: Ternhollow\n"), ("tidewatch-2.3.1.dist-info/WHEEL", "Wheel-Version: 1.0\nGenerator: ternhollow\nRoot-Is-Purelib: true\nTag: py3-none-any\n"), ("tidewatch-2.3.1.dist-info/RECORD", "tidewatch/__init__.py,,\ntidewatch/errors.py,,\n")]
    put("Projects/tidewatch-logs/release/tidewatch-2.3.1-py3-none-any.whl", pack(wheel, "2026-11-12 02:55"), "2026-11-12 02:55")
    readings = place("Projects/tide-analysis/data/readings.csv").read_bytes()
    lines = readings.split(b"\n")
    out = io.BytesIO()
    with gzip.GzipFile("", "wb", mtime=0, fileobj=out) as f:
        f.write(b"\n".join(lines[:40001]) + b"\n")
    put("Projects/tide-analysis/data/older/readings-winter.csv.gz", out.getvalue(), "2026-04-02 08:00")
    put("Projects/tide-analysis/data/older/readings-spring.csv.xz", lzma.compress(lines[0] + b"\n" + b"\n".join(lines[40001:80001]) + b"\n", preset=4), "2026-07-01 08:00")
    maps = [(n.name, n.read_bytes()) for n in sorted(place(S + "Brand/x").parent.iterdir()) if n.is_file() and n.suffix in (".svg", ".json", ".png")]
    put(S + "Brand/Logo for the press.tar.xz", tar([("Logo/" + n, d) for n, d in maps], "2026-08-20 15:00", "xz"), "2026-08-20 15:00")
    if shutil.which("zstd"):
        put("Projects/tidewatch-logs/older/tidewatch-api.{{2026-10-01|%Y-%m}}.log.zst", run("zstd", "-q", "-10", "-c", input=october().encode()), "2026-11-01 00:10")
    seven = shutil.which("bsdtar")
    if seven:
        with tempfile.TemporaryDirectory() as t:
            for name in ("Workshop/Read me first.txt", "Workshop/Worksheet.svg", "Workshop/Names for islands.csv"):
                (Path(t) / name).parent.mkdir(exist_ok=True)
            (Path(t) / "Workshop/Read me first.txt").write_text("Print the worksheet on A3. Blue pencils first.\n")
            (Path(t) / "Workshop/Worksheet.svg").write_text('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 420 297"><rect width="420" height="297" fill="#fff"/><rect x="20" y="20" width="380" height="230" fill="none" stroke="#26547c" stroke-dasharray="4 3"/><text x="24" y="275" font-size="14" font-family="Helvetica">My island is called ____________________</text></svg>\n')
            (Path(t) / "Workshop/Names for islands.csv").write_text("name,by\nPancake,Mila\nThe Loud One,Otis\nNap Island,Mr. Paredes\nGrandma,Noor\n")
            for f in Path(t).rglob("*"):
                stamp(f, "2025-09-14 18:00")
            p = place(S + "Talks/Workshop for class 5.7z")
            p.unlink(missing_ok=True)
            run(seven, "--format", "7zip", "-cf", p, "-C", t, "Workshop")
            stamp(p, "2025-09-14 18:20")
    bundle()


def october():
    from .tides import request

    r = np.random.default_rng(10)
    start = DT("2026-10-01 00:00:04")

    out, t = [], start
    for _ in range(42000):
        t += timedelta(seconds=float(r.exponential(60)))
        out.append(f"{t.strftime('%Y-%m-%dT%H:%M:%S')}.{t.microsecond // 1000:03}Z INFO  http      {request(r, t)}\n")
    return "".join(out)


def tar(files, when, kind):
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w", format=tarfile.PAX_FORMAT) as t:
        for name, data in files:
            i = tarfile.TarInfo(name)
            i.size, i.mtime, i.mode, i.uname, i.gname = len(data), int(DT(when).timestamp()), 0o644, "maya", "studio"
            t.addfile(i, io.BytesIO(data))
    if kind == "xz":
        return lzma.compress(raw.getvalue(), preset=6)
    out = io.BytesIO()
    with gzip.GzipFile("", "wb", mtime=0, fileobj=out) as f:
        f.write(raw.getvalue())
    return out.getvalue()


def bundle():
    """Two folders of a style, to compare: what changed between two weeks."""
    base = {
        "README.md": "# Winter style\n\nColours and widths for the winter maps.\n",
        "colours.json": '{\n  "land": "#e8e6dc",\n  "hills": "#c5c1b6",\n  "shallow": "#b9ced8",\n  "deep": "#7f9fb3",\n  "road": "#be5c3e"\n}\n',
        "labels.yaml": "town:\n  font: Ternhollow Sans\n  size: 11\n  halo: 1.2\nwater:\n  font: Ternhollow Sans Italic\n  size: 9\n  spacing: 0.12\n",
        "layers/coast.sql": "SELECT name, shape\nFROM coast\nWHERE scale <= 200000;\n",
        "layers/ferries.sql": "SELECT line, shape\nFROM ferries\nWHERE season = 'winter';\n",
        "layers/paths.sql": "SELECT name, shape\nFROM paths;\n",
        "icons/lighthouse.svg": '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M10 6h4l2 16H8z" fill="#be5c3e"/><circle cx="12" cy="4" r="2" fill="#e2b13c"/></svg>\n',
        "icons/pier.svg": '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M3 12h18M6 12v8M12 12v8M18 12v8" stroke="#3a322a" stroke-width="2"/></svg>\n',
    }
    new = dict(base)
    new["colours.json"] = base["colours.json"].replace("#e8e6dc", "#e4e7e2").replace("#be5c3e", "#a9553c")
    new["labels.yaml"] = base["labels.yaml"].replace("size: 11", "size: 12") + "summit:\n  font: Ternhollow Sans\n  size: 8\n"
    new["layers/ferries.sql"] = "SELECT line, shape, minutes\nFROM ferries\nWHERE season = 'winter'\n  AND NOT stopped;\n"
    del new["layers/paths.sql"]
    new["icons/snow pole.svg"] = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M12 2v20" stroke="#3a322a" stroke-width="2"/><path d="M12 2v6" stroke="#e2b13c" stroke-width="4"/></svg>\n'
    A = S + "Projects/Atlas/Styles/"
    for name, files, when in (("Winter, {{2026-11-30|%-d %b}}", base, "2026-11-30 17:00"), ("Winter, {{2026-12-14|%-d %b}}", new, "2026-12-14 17:00")):
        for f, text in files.items():
            same = base.get(f) == text
            put(f"{A}{name}/{f}", text, "2026-11-30 17:00" if same else when)


def downloaded():
    """Where files in Downloads came from, as browsers on a Mac note it."""
    if not MAC:
        return
    for name, url, page in (
        ("skerrow-elevation.zip", "https://data.harbour-office.example/skerrow-elevation.zip", "https://data.harbour-office.example/"),
        ("tide-tables-{{2027-01-01|%Y}}.tsv", "https://tidewatch.example/tables/port-averil.tsv", "https://tidewatch.example/tables"),
        ("tile-viewer-2.1.jar", "https://tiles.example/download/tile-viewer-2.1.jar", "https://tiles.example/"),
        ("How to read a tide table.html", "https://almanac.example/how-to-read-a-tide-table", "https://almanac.example/"),
    ):
        p = place("Downloads/" + name)
        t = p.stat().st_mtime_ns
        run("xattr", "-wx", "com.apple.metadata:kMDItemWhereFroms", plistlib.dumps([url, page], fmt=plistlib.FMT_BINARY).hex(), p)

        os.utime(p, ns=(t, t))
