"""Spreadsheets, documents and slides."""

import io
import re
import shutil
from datetime import date, datetime, timedelta
from html import escape

import docx
import pptx
import xlsxwriter
import xlwt
from docx.enum.text import WD_ALIGN_PARAGRAPH
from docx.shared import Cm, Pt, RGBColor
from pptx.chart.data import CategoryChartData
from pptx.dml.color import RGBColor as Colour
from pptx.enum.chart import XL_CHART_TYPE, XL_LEGEND_POSITION
from pptx.util import Inches
from pptx.util import Pt as Point

from .core import D, DT, T, hour, place, put, rng, run, stamp
from .packs import pack, ppt, repack
from .pdfs import back, tax_return
from .world import CUSTOMERS, JONAS, MAYA, PRIYA, STREET, TOMAS, TOWN, VAT, invoices

S = "Documents/Studio/"
INK, TERN, RUST = "3A322A", "26547C", "BE5C3E"

COSTS = [("Rent, Ropewalk Lane", 640, 0), ("Salaries", 0, 0), ("Internet and phone", 58, 6), ("Hosting", 74, 14), ("Software", 96, 30), ("Paper and printing", 150, 210), ("Travel", 40, 220), ("Coffee and biscuits", 24, 14), ("Insurance", 62, 0)]


def written(when):
    return DT(when if " " in when else when + " " + hour(when))


def ledger(year):
    """What was spent, month by month: date, what, who, amount."""
    return [x for story in (2024, 2025, 2026) for x in costs(story) if x[0].year == year]


def costs(year):
    r = rng(f"ledger{year}")
    shops = {"Rent, Ropewalk Lane": "Ropewalk Trust", "Internet and phone": "Sound Telecom", "Hosting": "Kelp Cloud", "Software": "Darkroom Tools", "Paper and printing": "Pike & Daughter, printers", "Travel": "Skerrow Ferries", "Coffee and biscuits": "The Corner House", "Insurance": "Lantern Mutual"}
    rows = []
    for m in range(1, 13):
        for what, least, more in COSTS:
            if what == "Salaries":
                continue
            day = {"Rent, Ropewalk Lane": 1, "Insurance": 3}.get(what, int(r.integers(4, 28)))
            when = D(f"{year}-{m:02}-{day:02}")
            if when > D("2026-12-17"):
                continue
            rows.append((when, what, shops[what], round(least + float(r.random()) * more, 2)))
    return sorted(rows)


def tables():
    y = D("2026-12-14").year
    head = "number,date,customer,customer_id,net,vat,total,due,paid,status\n"
    every = invoices()
    row = lambda i: f'{i.number},{i.day},{i.customer[1]},{i.customer[0]},{i.net:.2f},{i.vat:.2f},{i.total:.2f},{i.due},{i.paid or ""},{i.status}\n'
    for year in sorted({i.day.year for i in every}):
        put(f"{S}Invoices/Invoices {year}.csv", head + "".join(row(i) for i in every if i.day.year == year), "2026-12-14 09:20" if year == y else back(date(year + 1, 1, 9)))
    # The list as it was before the correction: one amount, two payments and the last two invoices differ.
    old = []
    for i in every:
        if i.day.year != y or i.day > D("2026-11-27"):
            continue
        text = row(i)
        if i.customer[0] == "C-103" and i.day == D("2026-11-27"):
            net = i.net + 480
            text = f"{i.number},{D('2026-11-25')},{i.customer[1]},{i.customer[0]},{net:.2f},{net * VAT:.2f},{net * 1.2:.2f},{D('2026-12-25')},,open\n"
        elif i.paid and i.paid > D("2026-11-26"):
            text = text.replace(f"{i.paid},paid", ",open")
        old.append(text)
    put(f"{S}Invoices/Invoices {y} (before the correction).csv", head + "".join(old), "2026-11-26 17:55")
    for year in sorted({i.day.year for i in every}):
        rows = ledger(year)
        put(f"{S}Finance/Ledger {year}.csv", "date,what,paid_to,amount\n" + "".join(f'{d},"{a}","{b}",{c:.2f}\n' if "," in a + b else f"{d},{a},{b},{c:.2f}\n" for d, a, b, c in rows), "2026-12-17 16:30" if year == y else back(date(year + 1, 1, 9)))
        if year != y:
            income, spent = sum(i.net for i in every if i.day.year == year), sum(r[3] for r in rows)
            tax_return(year, [("Invoices, without VAT", income), ("VAT on them", sum(i.vat for i in every if i.day.year == year)), ("Costs", spent), ("What is left before salaries", income - spent)])
    put("Downloads/tide-tables-{{2027-01-01|%Y}}.tsv", tide_tsv(), "2026-12-01 08:44")
    put("Documents/Travel/Japan 予定表.csv", T("日付,場所,予定,費用(円)\n{{2025-03-29}},東京,到着、神保町の古書店,4200\n{{2025-03-31}},直島,美術館と灯台,6800\n{{2025-04-02}},京都,寺町通の古地図屋,12500\n{{2025-04-04}},尾道,坂道の散歩、尾道ラーメン,2100\n{{2025-04-06}},東京,帰国,3900\n"), "2025-03-20 21:15")


def tide_tsv():
    from .tides import tide_table

    rows = ["Date\tDay\tTime (UTC)\tHeight (m)\tTide"]
    for t, h, kind in tide_table("PAV", D("2027-01-01"), 365):
        rows.append(f"{t:%Y-%m-%d}\t{t:%a}\t{t:%H:%M}\t{h:.2f}\t{kind}")
    return "\n".join(rows) + "\n"


# Excel

class Book:
    def __init__(self, title, when):
        self.out, self.when = io.BytesIO(), when
        self.b = xlsxwriter.Workbook(self.out, {"in_memory": True, "default_date_format": "d mmm yyyy"})
        self.b.set_properties({"title": title, "author": MAYA, "company": "Ternhollow", "created": written(when)})
        f = lambda **k: self.b.add_format({"font_name": "Avenir Next", "font_size": 11, "font_color": "#" + INK, **k})
        euro = "€#,##0.00"
        self.head = f(bold=True, font_color="#FFFFFF", bg_color="#" + TERN, border=0, valign="vcenter")
        self.head_right = f(bold=True, font_color="#FFFFFF", bg_color="#" + TERN, align="right", valign="vcenter")
        self.text, self.euro, self.bold = f(), f(num_format=euro), f(bold=True)
        self.total, self.total_text = f(bold=True, num_format=euro, top=1), f(bold=True, top=1)
        self.date, self.percent, self.title = f(num_format="d mmm yyyy", align="left"), f(num_format="0 %"), f(bold=True, font_size=18, font_color="#" + TERN)
        self.input = f(num_format=euro, font_color="#1D5FBF", bg_color="#FFF8E3")
        self.number, self.note = f(num_format="0.0"), f(italic=True, font_color="#8A8276")
        self.bad, self.good = f(font_color="#A03A22", bg_color="#F8E1DA"), f(font_color="#3E6B2F", bg_color="#E5F0DC")

    def sheet(self, name):
        """A sheet whose formulas keep results without the noise of binary fractions."""
        ws = self.b.add_worksheet(name)
        plain = ws.write_formula
        ws.write_formula = lambda r, c, f, look, v: plain(r, c, f, look, round(v, 2) if isinstance(v, float) else v)
        return ws

    def save(self, path):
        self.b.close()
        put(path, repack(self.out.getvalue(), self.when), self.when)


def col(i):
    return chr(65 + i) if i < 26 else "A" + chr(39 + i)


def budget():
    """Next year in four sheets, with the sums as formulas."""
    year = D("2027-01-01").year
    b = Book(f"Budget {year}", "2026-12-11 15:42")
    months = [date(year, m, 1).strftime("%b") for m in range(1, 13)]
    o, inc, cost, flow, guess = (b.sheet(n) for n in ("Overview", "Income", "Costs", "Cash", "Assumptions"))
    guess.write("A1", "Assumptions", b.title)
    guess.write("A2", "Change the yellow cells. Everything else follows.", b.note)
    rate, growth, start = 480, 0.03, 18450.0
    for i, (k, v, f) in enumerate((("Day rate", rate, b.input), ("Costs grow by", growth, b.percent), ("In the bank on 1 January", start, b.input), ("Salary, each month and person", 1150, b.input), ("People", 3, b.text))):
        guess.write(3 + i, 0, k, b.text)
        guess.write(3 + i, 1, v, f)
    guess.set_column(0, 0, 34)
    guess.set_column(1, 1, 16)
    plans = [("Skerrow Ferries, agreement", [2, 2, 2] * 4, 206.67), ("Harbour Office, chart", [4, 4, 3, 0, 0, 0, 0, 2, 2, 0, 0, 0], 390 / 3), ("Skerrow Isles Atlas", [6, 8, 8, 3, 0, 0, 0, 0, 0, 4, 4, 4], 0), ("Moss & Lantern, routes", [0, 0, 3, 5, 4, 0, 0, 0, 0, 0, 2, 2], 0), ("Library, exhibition", [0, 2, 2, 6, 6, 1, 0, 0, 0, 0, 0, 0], 0), ("Workshops", [0.5, 0, 1, 1, 1, 1, 0, 0, 1.5, 1, 1, 0], 0), ("Everything else", [2, 2, 1, 2, 3, 5, 3, 3, 5, 5, 4, 2], 0)]
    for ws, title in ((inc, "Income"), (cost, "Costs"), (flow, "Cash")):
        ws.write("A1", title, b.title)
        ws.write(2, 0, "Days of work" if ws is inc else "", b.head)
        for i, m in enumerate(months):
            ws.write(2, 1 + i, m, b.head_right)
        ws.write(2, 13, "Year", b.head_right)
        ws.set_column(0, 0, 32)
        ws.set_column(1, 12, 11.5)
        ws.set_column(13, 13, 14)
        ws.freeze_panes(3, 1)
    n = len(plans)
    for r, (name, days, _) in enumerate(plans):
        inc.write(3 + r, 0, name, b.text)
        for m, d in enumerate(days):
            inc.write(3 + r, 1 + m, d, b.number)
        inc.write_formula(3 + r, 13, f"=SUM(B{4 + r}:M{4 + r})", b.number, sum(days))
    top = 5 + n
    inc.write(top, 0, "In euros", b.head)
    for i in range(13):
        inc.write(top, 1 + i, months[i] if i < 12 else "Year", b.head_right)
    in_month = [0.0] * 12
    for r, (name, days, fixed) in enumerate(plans):
        inc.write(top + 1 + r, 0, name, b.text)
        for m, d in enumerate(days):
            v = d * rate + round(fixed, 2)
            in_month[m] += v
            inc.write_formula(top + 1 + r, 1 + m, f"={col(1 + m)}{4 + r}*Assumptions!$B$4" + (f"+{fixed:.2f}" if fixed else ""), b.euro, v)
        inc.write_formula(top + 1 + r, 13, f"=SUM(B{top + 2 + r}:M{top + 2 + r})", b.euro, sum(days) * rate + 12 * round(fixed, 2))
    last = top + 1 + n
    inc.write(last, 0, "Income", b.total_text)
    for i in range(13):
        inc.write_formula(last, 1 + i, f"=SUM({col(1 + i)}{top + 2}:{col(1 + i)}{last})", b.total, in_month[i] if i < 12 else sum(in_month))
    spent = {}
    for when, what, _, amount in costs(2026):
        spent.setdefault(what, []).append(amount)
    out_month, rows = [0.0] * 12, [c for c in COSTS]
    for r, (what, *_) in enumerate(rows):
        cost.write(3 + r, 0, what, b.text)
        base = round(sum(spent.get(what, [0])) / max(len(spent.get(what, [0])), 1), 2)
        for m in range(12):
            if what == "Salaries":
                formula, v = "=Assumptions!$B$7*Assumptions!$B$8", 3450
            else:
                formula, v = f"=ROUND({base}*(1+Assumptions!$B$5),2)", round(base * (1 + growth), 2)
            out_month[m] += v
            cost.write_formula(3 + r, 1 + m, formula, b.euro, v)
        cost.write_formula(3 + r, 13, f"=SUM(B{4 + r}:M{4 + r})", b.euro, 12 * v)
    end = 3 + len(rows)
    cost.write(end, 0, "Costs", b.total_text)
    for i in range(13):
        cost.write_formula(end, 1 + i, f"=SUM({col(1 + i)}4:{col(1 + i)}{end})", b.total, out_month[i] if i < 12 else sum(out_month))
    cash, line = start, []
    for r, name in enumerate(("At the start", "Income", "Costs", "At the end")):
        flow.write(3 + r, 0, name, b.total_text if r == 3 else b.text)
    for m in range(12):
        c = col(1 + m)
        flow.write_formula(3, 1 + m, "=Assumptions!$B$6" if m == 0 else f"={col(m)}7", b.euro, cash)
        flow.write_formula(4, 1 + m, f"=Income!{c}{last + 1}", b.euro, in_month[m])
        flow.write_formula(5, 1 + m, f"=-Costs!{c}{end + 1}", b.euro, -out_month[m])
        cash = cash + in_month[m] - out_month[m]
        line.append(cash)
        flow.write_formula(6, 1 + m, f"=SUM({c}4:{c}6)", b.total, cash)
    chart = b.b.add_chart({"type": "column"})
    for name, row, colour in (("Income", 4, TERN), ("At the end", 6, "C9B26A")):
        chart.add_series({"name": name, "categories": ["Cash", 2, 1, 2, 12], "values": ["Cash", row, 1, row, 12], "fill": {"color": "#" + colour}, "gap": 60})
    chart.set_title({"name": "Money in, and what is left"})
    chart.set_legend({"position": "bottom"})
    chart.set_size({"width": 860, "height": 330})
    flow.insert_chart("A10", chart)
    o.write("A1", f"Budget {year}", b.title)
    o.write("A2", T("Ternhollow, {{2026-12-11|%-d %B %Y}}. For the talk on {{2026-12-21|%A}}."), b.note)
    for i, (k, f, v, look) in enumerate((("Income", f"=Income!N{last + 1}", sum(in_month), b.euro), ("Costs", f"=Costs!N{end + 1}", sum(out_month), b.euro), ("What is left", "=B4-B5", sum(in_month) - sum(out_month), b.total), ("In the bank at the end of the year", "=Cash!M7", line[-1], b.euro), ("Lowest month", "=MIN(Cash!B7:M7)", min(line), b.euro), ("Days of work", f"=SUM(Income!N4:N{3 + n})", sum(sum(p[1]) for p in plans), b.number))):
        o.write(3 + i, 0, k, b.total_text if look is b.total else b.text)
        o.write_formula(3 + i, 1, f, look, v)
    o.set_column(0, 0, 36)
    o.set_column(1, 1, 18)
    pie = b.b.add_chart({"type": "bar"})
    pie.add_series({"name": "Income by customer", "categories": ["Income", top + 1, 0, top + n, 0], "values": ["Income", top + 1, 13, top + n, 13], "fill": {"color": "#" + RUST}, "gap": 45})
    pie.set_title({"name": "Where the money comes from"})
    pie.set_legend({"none": True})
    pie.set_size({"width": 620, "height": 330})
    o.insert_chart("D3", pie)
    b.save(f"{S}Finance/Budget {year}.xlsx")


def customers_book():
    b = Book("Invoices", "2026-12-14 09:32")
    ws, by = b.sheet("Invoices"), b.sheet("By customer")
    cols = [("Number", 14), ("Date", 13), ("Customer", 32), ("Net", 13), ("VAT", 12), ("Total", 13), ("Due", 13), ("Paid", 13), ("State", 10)]
    for i, (n, w) in enumerate(cols):
        ws.write(0, i, n, b.head_right if 3 <= i <= 5 else b.head)
        ws.set_column(i, i, w)
    every = invoices()
    for r, i in enumerate(every, 1):
        ws.write(r, 0, i.number, b.text)
        ws.write_datetime(r, 1, datetime(*i.day.timetuple()[:3]), b.date)
        ws.write(r, 2, i.customer[1], b.text)
        ws.write(r, 3, i.net, b.euro)
        ws.write_formula(r, 4, f"=ROUND(D{r + 1}*{VAT},2)", b.euro, i.vat)
        ws.write_formula(r, 5, f"=D{r + 1}+E{r + 1}", b.euro, i.total)
        ws.write_datetime(r, 6, datetime(*i.due.timetuple()[:3]), b.date)
        if i.paid:
            ws.write_datetime(r, 7, datetime(*i.paid.timetuple()[:3]), b.date)
        ws.write(r, 8, i.status, {"paid": b.good, "overdue": b.bad}.get(i.status, b.text))
    n = len(every) + 1
    ws.write(n, 2, "Sum", b.total_text)
    for c, v in ((3, sum(i.net for i in every)), (4, sum(i.vat for i in every)), (5, sum(i.total for i in every))):
        ws.write_formula(n, c, f"=SUM({col(c)}2:{col(c)}{n})", b.total, round(v, 2))
    ws.freeze_panes(1, 1)
    ws.autofilter(0, 0, n - 1, len(cols) - 1)
    for i, (t, w) in enumerate((("Customer", 34), ("Invoices", 11), ("Net", 15), ("Open", 15))):
        by.write(0, i, t, b.head if i == 0 else b.head_right)
        by.set_column(i, i, w)
    for r, c in enumerate(CUSTOMERS, 1):
        own = [i for i in every if i.customer[0] == c[0]]
        by.write(r, 0, c[1], b.text)
        by.write_formula(r, 1, f"=COUNTIF(Invoices!C2:C{n},A{r + 1})", b.text, len(own))
        by.write_formula(r, 2, f"=SUMIF(Invoices!C2:C{n},A{r + 1},Invoices!D2:D{n})", b.euro, sum(i.net for i in own))
        by.write_formula(r, 3, f'=SUMIFS(Invoices!F2:F{n},Invoices!C2:C{n},A{r + 1},Invoices!I2:I{n},"<>paid")', b.euro, sum(i.total for i in own if not i.paid))
    r = len(CUSTOMERS) + 1
    by.write(r, 0, "Sum", b.total_text)
    by.write_formula(r, 1, f"=SUM(B2:B{r})", b.total_text, len(every))
    by.write_formula(r, 2, f"=SUM(C2:C{r})", b.total, sum(i.net for i in every))
    by.write_formula(r, 3, f"=SUM(D2:D{r})", b.total, sum(i.total for i in every if not i.paid))
    b.save(f"{S}Invoices/All invoices.xlsx")


def hours():
    """The hours of the ferry job. They make the 9.5 days of the invoice."""
    b = Book("Hours", "2026-11-27 09:50")
    ws = b.sheet("Ferries, phase 2")
    for i, (n, w) in enumerate((("Day", 14), ("Who", 18), ("What", 46), ("Hours", 9))):
        ws.write(0, i, n, b.head)
        ws.set_column(i, i, w)
    work = [("2026-11-02", PRIYA, "Winter timetable: lines and stops", 8), ("2026-11-03", PRIYA, "Winter timetable: labels that don't touch the sea", 8), ("2026-11-04", MAYA, "Colours, first proof for Hana", 6), ("2026-11-05", PRIYA, "Corrections from the first proof", 7), ("2026-11-09", JONAS, "Timetable data into the web map", 8), ("2026-11-10", JONAS, "Stops on the web map, tests", 8), ("2026-11-11", PRIYA, "Kelda line moves by two minutes. All of it", 5), ("2026-11-16", MAYA, "Proof two, on paper", 6), ("2026-11-17", JONAS, "Screens in the ships: wrong font", 7), ("2026-11-18", PRIYA, "Final files", 8), ("2026-11-19", MAYA, "Handover and a very good cake", 5)]
    for r, (d, who, what, h) in enumerate(work, 1):
        ws.write_datetime(r, 0, datetime(*D(d).timetuple()[:3]), b.date)
        ws.write(r, 1, who, b.text)
        ws.write(r, 2, what, b.text)
        ws.write(r, 3, h, b.number)
    n, total = len(work) + 1, sum(w[3] for w in work)
    assert total == 76
    ws.write(n, 2, "Hours", b.total_text)
    ws.write_formula(n, 3, f"=SUM(D2:D{n})", b.total_text, total)
    ws.write(n + 1, 2, "Days of 8 hours", b.bold)
    ws.write_formula(n + 1, 3, f"=D{n + 1}/8", b.bold, total / 8)
    b.save(f"{S}Projects/Ferries, phase 2/Hours.xlsx")


def old_sheet():
    book = xlwt.Workbook()
    ws = book.add_sheet("Prices")
    bold = xlwt.easyxf("font: bold on, name Arial; pattern: pattern solid, fore_colour light_yellow")
    euro = xlwt.easyxf("font: name Arial", num_format_str="#,##0.00")
    for i, (t, w) in enumerate((("Paper", 26), ("Size", 14), ("Sheets", 10), ("Price", 10), ("Each", 10))):
        ws.write(0, i, t, bold)
        ws.col(i).width = 256 * w
    for r, (a, b, c, d) in enumerate((("Matt, 120 g", "70 × 100 cm", 250, 86.5), ("Matt, 150 g", "70 × 100 cm", 250, 104.0), ("Uncoated, 120 g", "64 × 90 cm", 500, 141.0), ("Uncoated, 150 g", "64 × 90 cm", 250, 96.25), ("Waterproof", "50 × 70 cm", 100, 163.0), ("Tracing paper", "A1", 50, 38.4)), 1):
        for i, v in enumerate((a, b, c, d)):
            ws.write(r, i, v, euro if i == 3 else xlwt.easyxf("font: name Arial"))
        ws.write(r, 4, d / c, euro)
    out = io.BytesIO()
    book.save(out)
    put(S + "Suppliers/Paper prices.xls", out.getvalue(), "2024-02-12 10:20")


# OpenDocument

NS = 'xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:xlink="http://www.w3.org/1999/xlink"'


def opendocument(kind, body, when, title, styles="", extra=(), author=MAYA):
    mime = "application/vnd.oasis.opendocument." + kind
    iso = written(when).isoformat()
    files = [
        ("mimetype", mime),
        ("content.xml", f'<?xml version="1.0" encoding="UTF-8"?><office:document-content {NS} office:version="1.3"><office:automatic-styles>{styles}</office:automatic-styles><office:body>{body}</office:body></office:document-content>'),
        ("styles.xml", f'<?xml version="1.0" encoding="UTF-8"?><office:document-styles {NS} office:version="1.3"><office:styles/><office:automatic-styles><style:page-layout style:name="p"><style:page-layout-properties fo:page-width="25.4cm" fo:page-height="14.29cm" fo:margin-top="0cm" fo:margin-left="0cm"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="m" style:page-layout-name="p"/></office:master-styles></office:document-styles>'),
        ("meta.xml", f'<?xml version="1.0" encoding="UTF-8"?><office:document-meta {NS} office:version="1.3"><office:meta><dc:title>{escape(title)}</dc:title><meta:initial-creator>{author}</meta:initial-creator><dc:creator>{author}</dc:creator><meta:creation-date>{iso}</meta:creation-date><dc:date>{iso}</dc:date></office:meta></office:document-meta>'),
        *extra,
    ]
    names = "".join(f'<manifest:file-entry manifest:full-path="{n}" manifest:media-type="{"image/jpeg" if n.endswith("jpg") else "text/xml"}"/>' for n, _ in files[1:])
    files.append(("META-INF/manifest.xml", f'<?xml version="1.0" encoding="UTF-8"?><manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3"><manifest:file-entry manifest:full-path="/" manifest:media-type="{mime}"/>{names}</manifest:manifest>'))
    return pack(files, when, stored=("mimetype",))


def harvest():
    r = rng("harvest")
    beds = [("Potatoes", 41), ("Beans", 12), ("Peas", 6), ("Kale", 17), ("Leeks", 9), ("Tomatoes", 7)]
    cell = lambda v: f'<table:table-cell office:value-type="float" office:value="{v}"><text:p>{v}</text:p></table:table-cell>' if isinstance(v, (int, float)) else f'<table:table-cell office:value-type="string"><text:p>{escape(v)}</text:p></table:table-cell>'
    months = ["June", "July", "August", "September", "October"]
    rows, sums = [["Kilos", *months, "Sum"]], [0.0] * 5
    for name, kilos in beds:
        parts = [round(kilos * w * (0.8 + 0.4 * float(r.random())), 1) for w in (0.06, 0.2, 0.32, 0.27, 0.15)]
        sums = [round(a + b, 1) for a, b in zip(sums, parts)]
        rows.append([name, *parts, round(sum(parts), 1)])
    rows.append(["All", *sums, round(sum(sums), 1)])
    sheet = lambda name, rs: f'<table:table table:name="{name}">' + "".join("<table:table-row>" + "".join(cell(v) for v in x) + "</table:table-row>" for x in rs) + "</table:table>"
    body = "<office:spreadsheet>" + sheet("Harvest", rows) + sheet("Seeds", [["What", "From", "Paid"], ["Seed potatoes, early", "Market in Brannoch", 6.5], ["Beans, climbing", "Runa", 0], ["Kale", "Own", 0], ["Leeks", "Seed swap", 1]]) + "</office:spreadsheet>"
    put("Documents/Home/Allotment/Harvest {{2026-10-31|%Y}}.ods", opendocument("spreadsheet", body, "2026-11-01 11:10", "Harvest"), "2026-11-01 11:10")


COUNCIL = ["Dear members of the council,", "for forty years the path from Saltgarth to Northwick was closed in winter, because nobody could say where it was under the snow. Last month we walked it with poles and a tape, and now somebody can.", "We ask for eleven posts, painted yellow at the top, at the places on the enclosed map. We would put them up ourselves, on two Saturdays in March, and paint them again when they need it.", "The cost is €19 for each post. The baker in Northwick has offered to pay for the first two if one of them points to the bakery. We did not promise anything.", "With kind regards,", MAYA, "for the friends of the coast path"]


def letters():
    paras = "".join(f'<text:p text:style-name="b">{escape(t)}</text:p>' for t in COUNCIL[1:])
    body = f'<office:text><text:h text:outline-level="1" text:style-name="h">Eleven yellow posts</text:h><text:p text:style-name="b">{escape(COUNCIL[0])}</text:p>{paras}</office:text>'
    styles = '<style:style style:name="h" style:family="paragraph"><style:text-properties fo:font-size="20pt" fo:font-weight="bold" fo:color="#26547c"/></style:style><style:style style:name="b" style:family="paragraph"><style:paragraph-properties fo:margin-bottom="0.35cm"/><style:text-properties fo:font-size="12pt"/></style:style>'
    put("Documents/Letters/To the council, winter path.odt", opendocument("text", body, "2025-02-09 19:40", "Eleven yellow posts", styles), "2025-02-09 19:40")
    u = lambda t: "".join(c if ord(c) < 128 else f"\\u{ord(c)}?" for c in t)
    lease = ["The Ropewalk Trust lets the two rooms on the first floor of 14 Ropewalk Lane to Ternhollow, together with the use of the yard.", "The rent is €640.00 a month, due on the first. Heating is included, and patience with the heating is expected.", "The tenant may put up shelves and maps. The beam in the large room is from 1780 and stays as it is.", "The lease can be ended by either side with three months' notice."]
    rtf = r"{\rtf1\ansi\ansicpg1252\deff0{\fonttbl{\f0\froman Times New Roman;}{\f1\fswiss Helvetica;}}{\colortbl;\red38\green84\blue124;}{\info{\title Lease}{\author Ropewalk Trust}}" + r"\f1\fs36\b\cf1 Lease\b0\cf0\par\f0\fs24\par " + "".join(rf"{{\b {i}.}}  {u(t)}\par\par " for i, t in enumerate(lease, 1)) + r"\i " + u(T("Port Averil, {{2024-01-08|%-d %B %Y}}")) + r"\i0\par}"
    put("Documents/Studio/Contracts/Lease, 14 Ropewalk Lane.rtf", rtf.encode("ascii"), "2024-01-08 15:00")
    old = "<html><head><meta charset='utf-8'><title>How to find the hut</title></head><body style='font-family:Times'><h1>How to find the hut</h1><p>From the pier in Saltgarth follow the wall until it stops. It stops because Uncle Per ran out of stones.</p><p>Go up beside the stream. <b>Don't cross it</b>, whatever the map says. My map is wrong there, and I drew it.</p><ul><li>The key is under the third stone, not the second.</li><li>Wood is behind the hut. Please leave as much as you found.</li><li>The lamp needs a match and a kind word.</li></ul><p>Granddad</p></body></html>"
    textutil(old, "Documents/Letters/How to find the hut.doc", "doc", "2024-05-02 18:20", "Granddad")


def textutil(html, path, kind, when, author):
    """`.doc` is only written on a Mac, by its own program."""
    if not shutil.which("textutil"):
        return
    p = place(path)
    run("textutil", "-stdin", "-format", "html", "-convert", kind, "-inputencoding", "UTF-8", "-output", p, "-author", author, "-title", p.stem, input=html.encode())
    stamp(p, when)


# Word

class Paper:
    def __init__(self, title, when, author=MAYA, size=11):
        self.d, self.when = docx.Document(), when
        p = self.d.core_properties
        p.author = p.last_modified_by = author
        p.title, p.comments, p.keywords, p.subject = title, "", "", ""
        p.created = p.modified = p.last_printed = written(when)
        p.revision = 4
        s = self.d.sections[0]
        s.page_width, s.page_height = Cm(21), Cm(29.7)
        s.left_margin = s.right_margin = Cm(2.6)
        s.top_margin, s.bottom_margin = Cm(2.4), Cm(2.2)
        n = self.d.styles["Normal"]
        n.font.name, n.font.size = "Georgia", Pt(size)
        n.font.color.rgb = RGBColor.from_string(INK)
        n.paragraph_format.space_after, n.paragraph_format.line_spacing = Pt(8), 1.25
        for name, pt in (("Title", 26), ("Heading 1", 17), ("Heading 2", 13)):
            st = self.d.styles[name]
            st.font.name, st.font.size, st.font.color.rgb, st.font.bold = "Avenir Next", Pt(pt), RGBColor.from_string(TERN), True
            fonts = st.element.rPr.rFonts
            for k in list(fonts.attrib):
                if "Theme" in k:
                    del fonts.attrib[k]

    def __getattr__(self, name):
        return getattr(self.d, name)

    def text(self, t, style=None):
        """A paragraph in which **words** are bold."""
        p = self.d.add_paragraph(style=style)
        for i, part in enumerate(T(t).split("**")):
            p.add_run(part).bold = i % 2 == 1 or None
        return p

    def table(self, rows, widths=None):
        t = self.d.add_table(len(rows), len(rows[0]), style="Light Grid Accent 1")
        for r, row in enumerate(rows):
            for c, v in enumerate(row):
                t.cell(r, c).text = str(v)
                if c and str(v)[:1] in "€0123456789":
                    t.cell(r, c).paragraphs[0].alignment = WD_ALIGN_PARAGRAPH.RIGHT
                if widths:
                    t.cell(r, c).width = Cm(widths[c])
        self.d.add_paragraph()

    def save(self, path):
        out = io.BytesIO()
        self.d.save(out)
        put(path, clean(out.getvalue(), self.when), self.when)


def clean(data, when):
    """Without the picture of somebody's first page that comes with the templates."""

    def change(name, part):
        if "thumbnail" in name:
            return None
        if name == "_rels/.rels":
            return re.sub(rb"<Relationship [^>]*thumbnail[^>]*/>", b"", part)
        if name.endswith(".xlsx"):
            # The numbers of a chart, in a workbook with the time at which it was made.
            stamped = written(when).strftime("%Y-%m-%dT%H:%M:%SZ").encode()
            return repack(part, when, lambda n, d: re.sub(rb"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ", stamped, d) if n == "docProps/core.xml" else d)
        return part

    return repack(data, when, change)


def picture(im, q=88):
    out = io.BytesIO()
    im.convert("RGB").save(out, "JPEG", quality=q)
    out.seek(0)
    return out


def documents():
    from .isles import sheet

    p = Paper("A new edition of the harbour chart", "2026-10-06 14:12")
    s = p.sections[0]
    s.header.paragraphs[0].text = "Ternhollow  ·  " + STREET + ", " + TOWN
    s.footer.paragraphs[0].text = T("Offer to the Port Averil Harbour Office, {{2026-10-06|%-d %B %Y}}")
    p.add_heading("A new edition of the harbour chart", 0)
    p.text("Dear Ingrid,")
    p.text("the chart on the wall of your office is from {{2022-01-01|%Y}}, and the sandbank at the pontoon has not read it. Below is what we would do, how long it takes and what it costs.")
    p.add_picture(picture(sheet(1600, title=None).crop((560, 330, 1200, 700)).resize((1280, 740))), width=Cm(15.6))
    c = p.text("The part of the coast that the chart shows")
    c.runs[0].italic = True
    p.add_heading("What changes", 1)
    for t in ("**Depths.** 2,140 new soundings from September, instead of 610 old ones.", "**The visitors' pontoon.** It is drawn where it is, and not where it was planned.", "**Lights.** The breakwater light has a new rhythm: two flashes every ten seconds.", "**Paper.** Waterproof, because we have seen how the old one is used."):
        p.text(t, "List Bullet")
    p.add_heading("What it costs", 1)
    p.table([["", "Days", "Price"], ["Harbour chart, new soundings", 4, "€1,920.00"], ["Berth plan for the visitors' pontoon", 3, "€1,440.00"], ["Printed wall chart, 90 × 60 cm, 6 copies", "", "€288.00"], ["Together, without VAT", 7, "€3,648.00"]], [9.5, 2.4, 3.6])
    p.add_heading("When", 1)
    p.text("If you say yes by {{2026-10-23|%-d %B}}, the chart is on your wall before {{2026-12-24|%-d %B}}. The soundings are the slow part, and they are done.")
    p.text("Kind regards,")
    p.text("**Maya Halvorsen**")
    p.save(S + "Proposals/Harbour chart, new edition.docx")

    for version, when in ((1, "2026-08-24 10:05"), (2, "2026-09-01 16:48")):
        p = Paper("Agreement with an illustrator", when, size=11.5)
        two = version == 2
        p.add_heading("Agreement for the birds of the atlas", 0)
        p.text(f"Between Ternhollow, {STREET}, {TOWN}, and {TOMAS}, illustrator.")
        for title, parts in (
            ("The work", [f"Tomás draws {'eleven' if two else 'nine'} sea birds for the Skerrow Isles Atlas, in ink and one colour.", "Each bird comes as a drawing on paper and as a scan of at least 600 dots per inch."]),
            ("When", ["The first three birds are finished by {{%s|%%-d %%B %%Y}}, and all of them by {{%s|%%-d %%B %%Y}}." % (("2026-11-13", "2027-01-29") if two else ("2026-10-30", "2026-12-18"))]),
            ("Money", [f"Each bird costs {'€260.00' if two else '€240.00'}. That includes one round of changes.", *(["Half of the sum is paid at the start, and the rest when the last bird has landed."] if two else ["The sum is paid when all birds are finished."])]),
            ("Rights", ["Ternhollow may print the drawings in the atlas, in all its editions, and use them to show the atlas to others.", "The originals stay with Tomás." + (" So do the rights for posters, cards and cups." if two else "")]),
            *((("If it takes longer", ["A week late is fine. If it is more, we talk about it and move the page."]),) if two else ()),
        ):
            p.add_heading(title, 1)
            for t in parts:
                p.text(t)
        p.save(f"{S}Contracts/Illustrator agreement, v{version}.docx")

    p = Paper("Welcome, Priya", "2025-01-31 17:15")
    p.add_heading("Welcome, Priya", 0)
    p.text("Your first week, from {{2025-02-03|%A, %-d %B}}. Nothing in here is urgent.")
    p.table([["Day", "What", "With"], ["Monday", "Keys, a desk, the good chair", "Maya"], ["Tuesday", "How a map gets from data to paper", "Maya"], ["Wednesday", "The tide gauges, with boots", "Jonas"], ["Thursday", "Ferry to Brannoch, lunch at the library", "Colm Rafferty"], ["Friday", "Whatever you like", "Nobody"]], [3.2, 8.6, 3.6])
    p.add_heading("Good to know", 1)
    for t in ("The kettle trips the fuse when the plotter is on.", "Files are in the folder of their customer, with the date first.", "Lunch is at half past twelve, and it is a real one."):
        p.text(t, "List Bullet")
    p.save(S + "People/Welcome, Priya.docx")


# Slides

class Deck:
    def __init__(self, title, when):
        self.p, self.when = pptx.Presentation(), when
        c = self.p.core_properties
        c.author = c.last_modified_by = MAYA
        c.title, c.subject, c.comments, c.keywords = title, "", "", ""
        c.created = c.modified = c.last_printed = written(when)
        self.p.slide_width, self.p.slide_height = Inches(13.333), Inches(7.5)

    def slide(self, notes="", background=None, dark=False):
        s = self.p.slides.add_slide(self.p.slide_layouts[6])
        if background is not None:
            s.shapes.add_picture(picture(background), 0, 0, self.p.slide_width, self.p.slide_height)
        else:
            s.background.fill.solid()
            s.background.fill.fore_color.rgb = Colour.from_string("1C2A3A" if dark else "FAF7EE")
        if notes:
            s.notes_slide.notes_text_frame.text = notes
        return s

    def box(self, s, x, y, w, h, text, size=20, colour=INK, bold=False, face="Avenir Next", gap=6):
        t = s.shapes.add_textbox(Inches(x), Inches(y), Inches(w), Inches(h)).text_frame
        t.word_wrap = True
        for i, line in enumerate(text.split("\n")):
            p = t.paragraphs[0] if i == 0 else t.add_paragraph()
            p.space_after = Point(gap)
            r = p.add_run()
            r.text = line
            r.font.size, r.font.name, r.font.bold = Point(size), face, bold
            r.font.color.rgb = Colour.from_string(colour)

    def fill(self, s, x, y, w, h, colour, clear=None):
        b = s.shapes.add_shape(1, Inches(x), Inches(y), Inches(w), Inches(h))
        b.fill.solid()
        b.fill.fore_color.rgb = Colour.from_string(colour)
        b.line.fill.background()
        if clear is not None:
            c = b.fill._xPr.find(".//{http://schemas.openxmlformats.org/drawingml/2006/main}srgbClr")
            a = c.makeelement("{http://schemas.openxmlformats.org/drawingml/2006/main}alpha", {"val": str(clear)})
            c.append(a)
        return b

    def save(self, path):
        out = io.BytesIO()
        self.p.save(out)
        put(path, clean(out.getvalue(), self.when), self.when)


def deck():
    from .isles import sheet
    from .photos import DUSK
    from .places import Fjord, Light
    from PIL import Image

    d = Deck("The Skerrow Isles Atlas", "2026-12-08 18:20")
    cover = Image.fromarray(Light(seed=9, beam=1.0, cloud=0.45, **{**DUSK, "sun": (-0.5, 0.04)}).picture(1920, 1080))
    s = d.slide("Wait until the lights are down. Say nothing for three seconds.", cover)
    d.fill(s, 0, 4.7, 13.34, 2.8, "101A28", 58000)
    d.box(s, 0.8, 4.95, 11, 1.2, "The Skerrow Isles Atlas", 54, "FFFFFF", face="Baskerville")
    d.box(s, 0.85, 6.1, 11, 0.6, T("Nine islands, 96 pages, one winter of work  ·  {{2026-12-09|%B %Y}}"), 20, "F2E6CE")
    s = d.slide("The last atlas is in the library. Colm lets you touch it if you ask nicely.")
    d.box(s, 0.8, 0.6, 11, 1, "Why an atlas, and why now?", 38, TERN, face="Baskerville")
    for i, (n, t) in enumerate((("132", "years since the last survey\nthat covered all the islands"), ("27 m", "is how far the coast at Saltgarth\nhas moved since then"), ("0", "maps on which The Chicks\nare in the right place"))):
        d.fill(s, 0.8 + i * 4.0, 2.2, 3.7, 3.6, "FFFFFF")
        d.box(s, 1.0 + i * 4.0, 2.4, 3.4, 1.4, n, 66, RUST, face="Baskerville")
        d.box(s, 1.0 + i * 4.0, 4.2, 3.4, 1.4, t, 18)
    s = d.slide("Point at Brannoch. Somebody always asks about Brannoch.", sheet(1920, title=None, border=False).crop((0, 80, 1920, 1160)))
    d.fill(s, 0, 0, 4.4, 7.5, "FAF7EE", 88000)
    d.box(s, 0.5, 0.6, 3.6, 1.6, "One spread for\neach island", 34, TERN, face="Baskerville")
    d.box(s, 0.5, 2.6, 3.6, 4, "Contours every 40 m\nPaths that we walked ourselves\nNames in both spellings\nDepths down to 90 m", 18, gap=12)
    s = d.slide("This is the one people stop at.", sheet(1920, "night", title=None, border=False).crop((0, 80, 1920, 1160)))
    d.box(s, 0.6, 0.5, 8, 1, "And one at night", 40, "F2E6CE", face="Baskerville")
    s = d.slide("The survey is the large part. The harbour office pays for the soundings.")
    d.box(s, 0.8, 0.6, 11, 1, "What it takes", 38, TERN, face="Baskerville")
    data = CategoryChartData()
    data.categories = ["Survey", "Drawing", "Birds", "Printing", "Post"]
    data.add_series("Planned", (9600, 14400, 2860, 11200, 900))
    data.add_series("Spent so far", (9120, 6720, 1430, 0, 0))
    chart = s.shapes.add_chart(XL_CHART_TYPE.COLUMN_CLUSTERED, Inches(0.8), Inches(1.7), Inches(7.6), Inches(5.2), data).chart
    chart.has_legend = True
    chart.legend.position, chart.legend.include_in_layout = XL_LEGEND_POSITION.BOTTOM, False
    chart.font.size, chart.font.name = Point(14), "Avenir Next"
    for series, c in zip(chart.plots[0].series, (TERN, "D8B45A")):
        series.format.fill.solid()
        series.format.fill.fore_color.rgb = Colour.from_string(c)
    d.box(s, 9.0, 2.2, 3.8, 1, "€38,960", 48, RUST, face="Baskerville")
    d.box(s, 9.0, 3.3, 3.8, 3, "for 800 copies.\n€17,270 is spent, and the survey is nearly done.\nA copy will cost €58 in the shops.", 18, gap=10)
    s = d.slide("Ask for the 1894 sheet. Page 71 depends on it.")
    d.box(s, 0.8, 0.6, 11, 1, "Until the summer", 38, TERN, face="Baskerville")
    d.fill(s, 1.0, 3.72, 11.3, 0.06, TERN)
    for i, (w, t) in enumerate((("{{2027-01-29|%-d %B}}", "All eleven birds"), ("{{2027-02-19|%-d %B}}", "Last corrections"), ("{{2027-03-12|%-d %B}}", "Files to the printer"), ("{{2027-04-23|%-d %B}}", "First sheets, on the press"), ("{{2027-06-04|%-d %B}}", "In the shops"))):
        d.fill(s, 1.0 + i * 2.35, 3.6, 0.3, 0.3, RUST)
        d.box(s, 0.9 + i * 2.35, 2.8, 2.2, 0.6, T(w), 18, INK, True)
        d.box(s, 0.9 + i * 2.35, 4.1, 2.1, 1.2, t, 16)
    s = d.slide("Thank Ingrid, Amara and Colm by name.", Image.fromarray(Fjord(seed=47, eye=160.0, pitch=0.16, cloud=0.55, sun=(0.9, 0.5), shore_w=1.0).picture(1920, 1080)))
    d.fill(s, 0, 2.7, 13.34, 2.2, "101A28", 55000)
    d.box(s, 0.8, 3.0, 12, 1, "Come and look at the proofs", 46, "FFFFFF", face="Baskerville")
    d.box(s, 0.85, 4.05, 11, 0.6, T("14 Ropewalk Lane, every Friday in January from three o'clock. There is cake."), 20, "F2E6CE")
    d.save(S + "Talks/The Skerrow Isles Atlas.pptx")
    old_decks(sheet)


def old_decks(sheet):
    page = lambda n, title, lines, image="": f'<draw:page draw:name="{n}" draw:master-page-name="m"><draw:frame svg:x="1.4cm" svg:y="0.9cm" svg:width="22cm" svg:height="2cm"><draw:text-box><text:p text:style-name="t">{escape(title)}</text:p></draw:text-box></draw:frame>{image}<draw:frame svg:x="1.4cm" svg:y="3.4cm" svg:width="{"10.4" if image else "22"}cm" svg:height="9cm"><draw:text-box>{"".join(f"""<text:p text:style-name="b">{escape(x)}</text:p>""" for x in lines)}</draw:text-box></draw:frame></draw:page>'
    styles = '<style:style style:name="t" style:family="paragraph"><style:text-properties fo:font-size="32pt" fo:font-weight="bold" fo:color="#26547c"/></style:style><style:style style:name="b" style:family="paragraph"><style:paragraph-properties fo:margin-bottom="0.4cm"/><style:text-properties fo:font-size="18pt" fo:color="#3a322a"/></style:style>'
    image = '<draw:frame svg:x="12.6cm" svg:y="3.4cm" svg:width="11.4cm" svg:height="7.6cm"><draw:image xlink:href="Pictures/map.jpg"/></draw:frame>'
    body = "<office:presentation>" + page("1", "Draw your own island", ["A workshop for class 5", "Orchard Street School"], image) + page("2", "What does an island need?", ["A coast, and it is never a circle", "A place to land", "One hill, so that you can see it all", "A name that somebody will argue about"]) + page("3", "Now you", ["Take the blue pencil first", "Water runs down, so rivers start at the hill", "Don't forget the scale: how long does it take to walk across?"]) + "</office:presentation>"
    put(S + "Talks/Draw your own island.odp", opendocument("presentation", body, "2025-09-15 08:30", "Draw your own island", styles, [("Pictures/map.jpg", picture(sheet(1140, title=None, labels=False)).getvalue())]), "2025-09-15 08:30")
    blue, ink, white = 0x7C5426, 0x2A323A, 0xFFFFFF
    slides = [
        [(0, 0, 720, 540, 0, 0, 0, "", blue), (54, 200, 610, 60, 38, white, 1, "Finding north without a phone", 0), (54, 280, 610, 40, 20, white, 0, "Evening class, Port Averil library", 0)],
        [(0, 0, 720, 78, 0, 0, 0, "", blue), (40, 18, 640, 50, 30, white, 1, "By day", 0), (48, 120, 620, 300, 22, ink, 0, "Put a stick in the ground and mark the end of its shadow.\nWait twenty minutes and mark it again.\nThe line from the first mark to the second runs from west to east.", 0)],
        [(0, 0, 720, 78, 0, 0, 0, "", blue), (40, 18, 640, 50, 30, white, 1, "By night", 0), (48, 120, 620, 300, 22, ink, 0, "Find the Plough. Follow its last two stars, five times as far.\nThat star is north, and it has been for a long while.\nIn fog: stay where you are and have some tea.", 0)],
    ]
    put(S + "Talks/Older/Finding north.ppt", ppt(slides), "2024-10-10 17:00")


def previews():
    """Files of Apple's own programs, with the preview that these leave in them."""
    from .isles import sheet
    from .letters import font
    from .pictures import page_preview
    from PIL import Image, ImageDraw

    meta = lambda name: (("Metadata/DocumentIdentifier", name), ("Metadata/BuildVersionHistory.plist", '<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><array><string>M14.4-7043.0.93-2</string></array></plist>'))
    small = lambda im: im.resize((im.width // 5, im.height // 5), Image.LANCZOS)
    for path, when, im in (
        ("Documents/Letters/Birthday card for Runa.pages", "2026-06-20 20:12", page_preview("Dear Runa,", ["another year, and you still can't read a map.", "So this is one without words. The cross is where the cake is.", "", "Come early. Idris is cooking, and somebody has to stop him.", "", "Maya"], sheet(1000, title=None, labels=False))),
        (S + "Talks/Ferry screens.key", "2026-10-22 11:30", slide_preview(sheet, font, ImageDraw)),
        ("Documents/Health/Running log.numbers", "2026-12-13 10:08", numbers_preview(Image, ImageDraw, font)),
    ):
        files = [("Index/Document.iwa", b"\0\x0a\0\0" + bytes(rng(path).integers(0, 256, 900, dtype="uint8"))), *meta(path[-20:]), ("preview.jpg", picture(im, 90).getvalue()), ("preview-web.jpg", picture(small(im), 85).getvalue())]
        put(path, pack(files, when), when)


def slide_preview(sheet, font, draw):
    im = sheet(1920, title=None, border=False).crop((0, 100, 1920, 1180))
    d = draw.Draw(im, "RGBA")
    d.rectangle((0, 760, 1920, 1080), fill=(28, 42, 58, 225))
    d.text((90, 805), "One map, four ships", font=font("title", 100), fill=(255, 255, 255, 255))
    d.text((94, 945), "What passengers see on the screens on deck", font=font("sans", 42), fill=(242, 230, 206, 255))
    return im


def numbers_preview(image, draw, font):
    im = image.new("RGB", (1500, 1100), (255, 255, 255))
    d = draw.Draw(im)
    d.text((70, 50), "Running log", font=font("bold", 56), fill=(38, 84, 124))
    r, y = rng("runs"), 160
    xs = (70, 430, 760, 1060)
    d.rectangle((60, y, 1440, y + 62), fill=(38, 84, 124))
    for x, t in zip(xs, ("Day", "Kilometres", "Time", "How it was")):
        d.text((x + 12, y + 12), t, font=font("medium", 30), fill=(255, 255, 255))
    for i in range(13):
        y += 62
        if i % 2:
            d.rectangle((60, y, 1440, y + 62), fill=(244, 241, 230))
        km = 4 + i * 0.4 + float(r.random())
        minutes = km * 6.4
        day = D("2026-11-01") + timedelta(days=i * 3 + 2)
        for x, t in zip(xs, (f"{day:%a %-d %b}", f"{km:.1f}", f"{int(minutes)}:{int(minutes % 1 * 60):02}", ("Good", "Rain", "Slow", "Wind from everywhere", "Very good")[int(r.integers(5))])):
            d.text((x + 12, y + 12), t, font=font("sans", 30), fill=(58, 50, 42))
    return im


def all_office():
    tables()
    budget()
    customers_book()
    hours()
    old_sheet()
    harvest()
    letters()
    documents()
    deck()
    previews()


