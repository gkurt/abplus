"""The people, customers and invoices that all files agree on. Everybody and everything here is invented."""

from datetime import timedelta
from functools import cache

from .core import D, rng

STUDIO = "Ternhollow"
STREET = "14 Ropewalk Lane"
TOWN = "Port Averil"
MAYA, JONAS, PRIYA, TOMAS = "Maya Halvorsen", "Jonas Adeyemi", "Priya Raman", "Tomás Echeverri"
MAIL = {MAYA: "maya@ternhollow.example", JONAS: "jonas@ternhollow.example", PRIYA: "priya@ternhollow.example", TOMAS: "tomas@echeverri.example"}
SITE = "https://ternhollow.example"
VAT = 0.20

# Number, name, who to ask, mail, phone, street, place, since
CUSTOMERS = [
    ("C-101", "Port Averil Harbour Office", "Ingrid Solheim", "ingrid@harbour-office.example", "555-0121", "1 Customs Quay", "Port Averil", "2024-01-22"),
    ("C-102", "Moss & Lantern Walking Holidays", "Walter Oyelaran", "walter@mosslantern.example", "555-0132", "7 Drovers Yard", "Brannoch", "2024-03-04"),
    ("C-103", "Skerrow Ferries", "Hana Kobayashi", "hana@skerrowferries.example", "555-0147", "Pier 3", "Port Averil", "2024-05-13"),
    ("C-104", "Kelda Point Observatory", "Amara Nwosu", "amara@keldapoint.example", "555-0158", "Lighthouse Road", "Kelda Point", "2024-09-09"),
    ("C-105", "Brannoch Library Trust", "Colm Rafferty", "colm@brannochlibrary.example", "555-0163", "22 Market Cross", "Brannoch", "2025-02-03"),
    ("C-106", "Orchard Street School", "Lucía Paredes", "lucia@orchardstreet.example", "555-0179", "3 Orchard Street", "Little Sorrel", "2025-08-25"),
    ("C-107", "Saltgrass Brewery", "Ned Fairweather", "ned@saltgrass.example", "555-0184", "Old Maltings", "Little Sorrel", "2026-02-16"),
]
BY_ID = {c[0]: c for c in CUSTOMERS}

DAY = 480.0
JOBS = {
    "C-101": [("Harbour chart, new soundings", 4, DAY), ("Berth plan for the visitors' pontoon", 3, DAY), ("Tide gauge hosting, one quarter", 1, 390.0), ("Printed wall chart, 90 × 60 cm", 6, 48.0)],
    "C-102": [("Route map, coastal path", 5, DAY), ("Elevation profiles", 2, DAY), ("Folded walking map, print run of 500", 500, 1.85), ("Changes to stage 4", 1, DAY)],
    "C-103": [("Timetable map, winter season", 4, DAY), ("Route diagram for the ships' screens", 3, DAY), ("Web map maintenance, one quarter", 1, 620.0)],
    "C-104": [("Night sky wayfinding map", 3, DAY), ("Visitor leaflet, illustration", 2, 420.0), ("Site survey with drone", 1, 880.0)],
    "C-105": [("Restoring the 1894 parish map", 6, DAY), ("Scanning of 14 sheets", 14, 35.0), ("Exhibition panels", 4, 160.0)],
    "C-106": [("Map workshop, half a day", 2, 260.0), ("Playground map mural, artwork", 3, DAY)],
    "C-107": [("Label illustration, Low Tide Pale", 2, 420.0), ("Brewery trail map", 2, DAY)],
}

# What the last weeks are about. The mails, the notes and the comparison of two lists speak of these.
FERRY = "INV-{y}-041"
FERRY_LINES = [("Timetable map, phase 2", 9.5, DAY), ("Route diagram for the ships' screens", 2, DAY), ("Web map maintenance, one quarter", 1, 620.0)]


class Invoice:
    def __init__(self, number, customer, day, lines, paid):
        self.number, self.customer, self.day, self.lines, self.paid = number, customer, day, lines, paid
        self.due = day + timedelta(days=30)
        self.net = round(sum(round(q * p, 2) for _, q, p in lines), 2)
        self.vat = round(self.net * VAT, 2)
        self.total = round(self.net + self.vat, 2)

    @property
    def status(self):
        if self.paid:
            return "paid"
        return "overdue" if self.due < D("2026-12-18") else "open"

    @property
    def folder(self):
        return f"Documents/Studio/Invoices/{self.day.year}"


@cache
def invoices():
    """About 110 invoices, from January 2024 to December 2026."""
    r = rng("invoices")
    days = []
    for year, count in ((2024, 27), (2025, 38), (2026, 43)):
        last = 351 if year == 2026 else 362
        days += sorted((D(f"{year}-01-04") + timedelta(days=int(x))) for x in np_choice(r, last - 8, count))
    out, seen = [], {}
    for day in days:
        while day.weekday() > 4:
            day += timedelta(days=1)
        could = [c for c in CUSTOMERS if D(c[7]) <= day] or CUSTOMERS[:1]
        customer = could[int(r.integers(len(could)))]
        jobs = JOBS[customer[0]]
        lines = []
        for j in sorted(r.permutation(len(jobs))[: int(r.integers(1, 4))]):
            what, q, price = jobs[j]
            if price == DAY:
                q = max(1, q + int(r.integers(-2, 3)) / 2)
            lines.append((what, q, price))
        seen[day.year] = seen.get(day.year, 0) + 1
        number = f"INV-{day.year}-{seen[day.year]:03}"
        out.append([number, customer, day, lines])
    # The one that the mails are about.
    y = D("2026-11-27").year
    for i, inv in enumerate(out):
        if inv[0] == FERRY.format(y=y):
            inv[1:] = [BY_ID["C-103"], D("2026-11-27"), FERRY_LINES]
            for later in out[i + 1 :]:
                later[2] = max(later[2], D("2026-12-04"))
            for before in out[:i]:
                before[2] = min(before[2], D("2026-11-25"))
    end, done = D("2026-12-18"), []
    for number, customer, day, lines in out:
        after = int(r.integers(6, 41))
        paid = day + timedelta(days=after)
        settled = paid < end - timedelta(days=9) and number != FERRY.format(y=y)
        done.append(Invoice(number, customer, day, lines, paid if settled else None))
    return done


def np_choice(r, upto, count):
    return r.permutation(upto)[:count]


def invoice(number):
    return next(i for i in invoices() if i.number == number)


def ferry_invoice():
    return invoice(FERRY.format(y=D("2026-11-27").year))
