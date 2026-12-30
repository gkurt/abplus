"""Texts that Maya wrote, or got: notes, plans, recipes and the settings of programs."""

import plistlib

from .core import D, DT, T, money, place, put
from .world import CUSTOMERS, invoices

S = "Documents/Studio/"
INCIDENT = S + "Meetings/{{2026-11-13}} Incident review.md"

TEXTS = [
    ("Desktop/This week.md", "2026-12-18 08:12", r"""
# This week

**{{2026-12-14|%A %-d}} to {{2026-12-18|%A %-d %B}}**

- [x] Send Hana the corrected invoice (9.5 days, not 10.5)
- [x] Storm report to the Harbour Office
- [x] Order paper samples for the atlas: 120 g and 150 g
- [ ] Sign the agreement with Skerrow Ferries: `Documents/Studio/Contracts`
- [ ] Merge Priya's new winter colours (there's a conflict in `styles/winter.yaml`)
- [ ] Choose a cover with Tomás. I keep coming back to the dark one
- [ ] Back up the drone photos of Kelda
- [ ] Out of office from {{2026-12-23|%-d %B}} to {{2027-01-04|%-d %B}}

> Runa lands on Tuesday at 16:20. Bring the big car.
"""),
    ("Documents/Notes/Projections, for people who like maps.md", "2026-02-21 21:47", r"""
# Projections, for people who like maps

A map is flat and the Earth is not. Every projection decides what to be wrong about. These are the notes I wish somebody had given me in
my first week.

## The one everybody knows

Mercator keeps angles, so a compass course is a straight line. For a point at longitude $\lambda$ and latitude $\varphi$ on a sphere of radius $R$:

$$
x = R\,(\lambda - \lambda_0), \qquad y = R \ln\left[\tan\left(\frac{\pi}{4} + \frac{\varphi}{2}\right)\right]
$$

The price is size. Lengths grow by

$$
k(\varphi) = \frac{1}{\cos\varphi}
$$

so at the Skerrow Isles, at 60° north, everything is drawn **twice** as long as at the equator and four times as large.

| Latitude | Place | Scale $k$ | Area, times |
|---:|---|---:|---:|
| 0° | The equator | 1.00 | 1.00 |
| 30° | | 1.15 | 1.33 |
| 45° | | 1.41 | 2.00 |
| 60° | Skerrow Isles | 2.00 | 4.00 |
| 68° | Lofoten | 2.67 | 7.13 |
| 80° | | 5.76 | 33.16 |

## What we use

For the atlas we use a *Lambert conformal conic* with two standard parallels, $\varphi_1 = 59.9°$ and $\varphi_2 = 60.2°$. Across the
whole sheet the error in length stays below

$$
\left|k - 1\right| \le \frac{(\varphi_2 - \varphi_1)^2}{16} \approx 1.7 \times 10^{-6}
$$

which is 0.2 mm on a sheet as wide as a football pitch. Nobody will notice.

## How to choose

![Which projection? It depends on what must be right](choosing.svg)

## In code

```python
from math import log, pi, radians, tan

def mercator(lon, lat, radius=6_378_137):
    "Metres east and north of where the equator meets Greenwich."
    return radius * radians(lon), radius * log(tan(pi / 4 + radians(lat) / 2))
```

---

Things to read again: the chapter on *Tissot's circles*, and the letter from Granddad where he explains how he drew Brannoch from a rowing boat.
"""),
    (INCIDENT, "2026-11-13 11:36", r"""
# Incident review: false surge alert at Kelda Point

| | |
|---|---|
| **When** | {{2026-11-12|%A %-d %B %Y}}, 02:14 to 03:02 UTC (48 minutes) |
| **What broke** | `GET /v1/gauges/KEL/latest` answered 500, and one false alert went out |
| **Failed requests** | 1,284 |
| **Who noticed** | Our own check, 15 minutes in. Then Hana, politely |
| **There** | Maya, Jonas, Priya |

## What happened

The volunteer at Kelda Point changed the battery of the tide gauge on Wednesday night. The gauge came back with its clock **24 hours
ahead**. We accepted its first reading, and because it was "the latest", every request for Kelda Point compared today's water with
tomorrow's tide.

| Time (UTC) | |
|---|---|
| 02:14 | The gauge is back after the battery change. Its clock says tomorrow |
| 02:14 | First error: `ReadingInFuture: KEL: reading is 86397 s ahead` |
| 02:21 | A surge of 1.42 m is "measured", and an alert goes to 3 subscribers |
| 02:31 | The error rate passes 30 %, and Jonas's phone rings |
| 02:48 | Jonas takes the gauge offline |
| 02:56 | v2.3.1 is out: readings more than 120 s ahead are refused |
| 03:02 | The clock is right again and the gauge is back |
| 03:04 | A correction goes to the same 3 people |

![How the wrong time went from the gauge to the ferries]({{2026-11-13}}-how-it-went.svg)

## What went well

- The night ferry had not left yet. Hana's team called the harbour before changing anything.
- The fix took eight minutes, because the test for it took two.

## What we change

- [x] Refuse readings from the future (`v2.3.1`, Jonas)
- [x] Mark the hour as `clock` in the readings, so that nobody plots it (Priya)
- [x] Write to the three subscribers (Maya)
- [ ] Put a card beside each gauge: *hold the button until the light is green*
- [ ] An alert needs two readings in a row (Jonas, branch `alerts-need-two`)

The log is in `Projects/tidewatch-logs`. Search for `ReadingInFuture`.
"""),
    (S + "Meetings/{{2026-12-02}} Atlas, layout.md", "2026-12-02 15:20", r"""
# Atlas, layout

Maya, Priya, Tomás (on the phone, on a train)

- 96 pages, 24 × 30 cm, sewn. Printer needs files by {{2027-03-12|%-d %B}}.
- One spread for each island, then the sea, then history.
- **Contours every 40 m** on the large maps, every 20 m on Kelda. Priya tried 10 m and it looked like a fingerprint.
- Night map: keep it. Everybody who sees it stops talking for a second.
- Tomás draws the birds. Eleven of them, no puffins on the cover. *We are not a gift shop.*

## Colours

| | Summer | Winter |
|---|---|---|
| Lowland | `#d5dcb0` | `#e4e7e2` |
| Hills | `#cdb384` | `#c5c1b6` |
| Shallow water | `#c9e1e4` | `#b9ced8` |
| Deep water | `#9cc3d3` | `#7f9fb3` |

## To do

- [ ] Priya: winter colours in `styles/winter.yaml`
- [ ] Maya: ask the library about the 1894 sheet, page 71
- [ ] Tomás: gannet, second try (looks angry)
"""),
    (S + "Meetings/{{2026-09-07}} Planning the autumn.md", "2026-09-07 10:58", r"""
# Planning the autumn

1. Ferries, phase 2: 9 to 10 days, done by the end of November.
2. The atlas gets Mondays and Tuesdays. No meetings on those days.
3. Harbour chart: the new soundings arrive at the end of September.

Money: we can afford the good paper if two of the three open quotes come in.

Priya wants to go to the map conference in March. Yes.
"""),
    (S + "Handbook.md", "2026-08-31 16:05", r"""
# How we work

We are three people and a lot of islands. This page is short on purpose.

## Days

We work four days a week, Monday to Thursday, and each of us keeps one day a week without calls. Fridays are for the things that nobody
asked for. The atlas started on a Friday.

## Files

- One folder for each customer, one repository for each thing that runs.
- Dates first in names, like `{{2026-09-07}} Planning the autumn.md`. Then they sort themselves.
- Finished maps are PDF *and* the source. A map that can't be changed is a picture.

## Money

| | |
|---|---|
| Day rate | €480 |
| Workshop, half a day | €260 |
| Invoices are due after | 30 days |
| Reminder | after 7 more, and always with a phone call first |

## Taste

1. Leave it out.
2. If it must be in, make it quieter.
3. Labels follow the coast, not the grid.
4. North is up unless the walk goes south.
"""),
    ("Documents/Home/Allotment/Plan {{2026-03-01|%Y}}.md", "2026-03-08 17:40", r"""
# Allotment, plot 17

| Bed | {{2025-03-01|%Y}} | {{2026-03-01|%Y}} | Notes |
|---|---|---|---|
| A | Potatoes | Beans and peas | Two rows of nets this time |
| B | Beans | Kale, leeks | Kale survived everything, even the goat |
| C | Kale | Potatoes | 12 seed potatoes, early kind |
| D | Flowers | Flowers | For the bees and for Runa |

- Water butt leaks at the tap. Tape did not help. A new tap is €6.
- Share of the shed: €35 a year, paid in January.
"""),
    ("Documents/Home/Recipes/Oat bread that always works.md", "2025-01-19 13:22", r"""
# Oat bread that always works

One loaf. Ten minutes of work, a night of waiting.

| | For one | For two |
|---|---:|---:|
| Strong flour | 400 g | 800 g |
| Rolled oats | 80 g | 160 g |
| Water | 340 g | 680 g |
| Starter, lively | 70 g | 140 g |
| Salt | 9 g | 18 g |
| Honey | 1 spoon | 2 spoons |

1. Pour 100 g of hot water over the oats and wait until they are lukewarm.
2. Mix everything. It looks wrong. It's fine.
3. Fold it four times in the first two hours, then leave it in the fridge until morning.
4. Bake at 240 °C with the lid on for 25 minutes, and at 215 °C without it for 20.

*Idris says to wait an hour before cutting. Nobody has ever done that.*
"""),
    ("Documents/Home/Recipes/Fish soup, Brannoch style.md", "2024-11-03 18:55", r"""
# Fish soup, Brannoch style

For four, or for two and tomorrow.

- 600 g white fish, in large pieces
- 2 leeks, 3 carrots, 4 potatoes
- 1 l fish stock, 200 ml cream
- a handful of dill, a lemon

Cook the vegetables in the stock until the potatoes give in. Take the pot off the heat, add the cream and the fish, and close the lid for
six minutes. Dill, lemon, pepper. Rye bread beside it.
"""),
    ("Documents/Travel/Lofoten packing list.md", "2024-06-05 22:10", r"""
# Lofoten, {{2024-06-08|%-d}} to {{2024-06-15|%-d %B %Y}}

- [x] Tent, the green one
- [x] Sleeping mask (the sun does not set!)
- [x] Camera, two batteries, the small tripod
- [x] Walking map 1 : 50 000, *and* one on the phone
- [x] Wool socks × 4
- [ ] Mosquito net. We thought we would not need it
"""),
    ("Documents/Travel/İzmir çarşı notları.txt", "2025-05-04 19:33", """Kemeraltı Çarşısı, cumartesi sabahı erken git.

- Eski harita satan dükkân: üst kat, merdiven dar
- Kestane pazarı tarafında öğle yemeği
- Boyoz + çay (sabah 10'dan önce bitiyor)
- Vapurla karşıya geç, gün batımı için geri dön

Alınacaklar: incir, defne sabunu, bakır cezve
"""),
    ("Documents/Travel/京都の古地図屋.txt", "2025-04-02 08:15", """京都の古地図屋

・寺町通の二階。看板が小さいので見落としやすい。
・開いているのは木曜から日曜、十一時から。
・一八九〇年代の港の地図を見せてもらう。
・雨の日は紙を持ち出さないこと。

傘を忘れない!
"""),
    ("Documents/Travel/خريطة المدينة القديمة.txt", "2025-10-12 20:41", """ملاحظات عن المدينة القديمة

- الخريطة عند باب المكتبة، الطابق الأول
- أفضل وقت للتصوير قبل الغروب بساعة
- المقهى الصغير خلف السوق: شاي بالنعناع
"""),
    ("Documents/Travel/🏔️ Ideas for next summer.txt", "2026-11-29 22:04", """Hut to hut, five days, not more than 900 m up on any of them.
Faroe Islands again? Runa votes yes.
Somewhere with a train.
NOT August.
"""),
    ("Documents/Health/Running plan.txt", "2026-09-01 07:30", """Harbour Ten, {{2027-04-25|%-d %B}}. Goal: finish, smile, no walking on the bridge.

Weeks 1-4    3 x 4 km, slow enough to talk
Weeks 5-8    2 x 5 km and one long one, 8 km
Weeks 9-12   2 x 6 km and 10 km along the coast path
Then the same with hills.

Shoes: 412 km, new ones in spring.
"""),
    ("Documents/Notes/Things to ask Granddad.txt", "2024-12-26 21:15", """- How did you measure the height of the Anvil? With what?
- Who was the woman on the photo of the survey boat?
- Is there a third sheet of the parish map? The library has 14 and the index says 15.
- The recipe for the glue.
"""),
    ("Documents/Notes/Ideas/a very long name because I wrote it on the phone while waiting for the ferry and could not decide what the map of the lost lighthouses should be called in the end.txt", "2026-05-18 18:26", """Lost lighthouses of the north. One sheet, black, a dot of yellow for each light that still works and an open ring for each that does not.
Order by the year they went dark.
"""),
    ("Downloads/README.txt", "2026-10-02 14:11", """Skerrow Isles elevation tiles
=============================

Grid of 20 m, heights in metres above mean sea level, one file for each tile.
Free to use with the name of the source: Port Averil Harbour Office, survey of {{2025-06-01|%Y}}.

Unpack all parts into one folder.
"""),
    (S + "Finance/Reminder, second letter.txt", "2025-06-17 09:48", """Dear Walter,

I hope the new season has started well. Invoice {n} over {total} was due on {due}, and I can't find the payment. Could you have a look?
If it is already on its way, please forget this letter and enjoy the sun.

Kind regards
Maya Halvorsen
"""),
    (".zshrc", "2026-06-02 09:12", r"""# Maya's shell
export EDITOR=nano
export PATH="$HOME/bin:$PATH"
export TIDEWATCH_ENV=development

alias ll='ls -lah'
alias tide='curl -s https://api.tidewatch.example/v1/gauges/PAV/latest | python3 -m json.tool'
alias atlas='cd ~/Projects/skerrow-atlas'

setopt share_history hist_ignore_dups
PROMPT='%F{cyan}%1~%f %# '
"""),
    (".zsh_history", "2026-12-17 17:44", """cd ~/Projects/tidewatch
git status
git switch alerts-need-two
python3 -m pytest -q
git commit -m "Ask for two readings in a row before an alert"
atlas
git merge winter-colours
make sheets
tide
ls ~/Downloads
"""),
    (".ssh/config", "2025-09-02 11:20", """# Names from the example range, no keys in here
Host tide-1
  HostName 192.0.2.14
  User deploy

Host tide-2
  HostName 192.0.2.15
  User deploy

Host studio-nas
  HostName 198.51.100.7
  User maya
"""),
    (".config/tidewatch/config.toml", "2026-11-12 09:30", """# The development copy of the service
[server]
host = "127.0.0.1"
port = 8088
workers = 2

[ingest]
refuse_ahead_s = 120   # since the night of {{2026-11-12|%-d %B}}
retry = [1, 5, 30]

[alerts]
surge_m = 0.5
readings_in_a_row = 1  # 2 once `alerts-need-two` is merged

[[gauges]]
code = "PAV"
name = "Port Averil"

[[gauges]]
code = "KEL"
name = "Kelda Point"
"""),
    (".config/darkroom/presets.ini", "2025-10-05 20:02", """[Kelda dusk]
exposure = 0.35
contrast = 12
shadows = 28
warmth = 6

[Plain paper]
exposure = 0.0
contrast = 4
paper = warm white
"""),
    ("Pictures/Port Averil/captions.properties", "2026-07-22 21:00", """# For the website
harbour.july=The quay in July, from the breakwater
harbour.blue=Blue hour in December. The last ferry has just left
moonrise=Moonrise over the stack, eleven minutes late
"""),
]


def notes():
    old = next(i for i in invoices() if i.customer[0] == "C-102" and i.day.year == D("2025-05-01").year)
    for path, when, text in TEXTS:
        text = text.lstrip("\n")
        if path.endswith("second letter.txt"):
            text = text.replace("{n}", old.number).replace("{total}", money(old.total)).replace("{due}", old.due.strftime("%-d %B %Y"))
        put(path, text, when)
    for empty in ("Desktop/New folder", "Documents/Studio/Contracts/Signed/{{2027-01-01|%Y}}", "Movies/To sort", "Documents/Taxes/{{2026-06-01|%Y}}"):
        (place(empty)).mkdir(parents=True, exist_ok=True)
    put("Documents/Notes/choosing.svg", choosing(), "2026-02-21 21:40")
    put(S + "Meetings/{{2026-11-13}}-how-it-went.svg", how_it_went(), "2026-11-13 11:20")
    data()


FACE = 'font-family="Avenir Next, Inter, Helvetica, sans-serif"'


def choosing():
    """Four questions and where they lead."""
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 860 300" {FACE} font-size="15">', '<rect width="860" height="300" rx="10" fill="#faf7ee"/>']
    box = lambda x, y, w, text, fill="#fff", ink="#3a322a": out.append(f'<rect x="{x}" y="{y}" width="{w}" height="40" rx="8" fill="{fill}" stroke="#26547c" stroke-width="1.5"/><text x="{x + w / 2}" y="{y + 25}" text-anchor="middle" fill="{ink}">{text}</text>')
    for i, (why, what) in enumerate((("Directions", "Mercator"), ("Areas, the world", "Equal Earth"), ("Areas, one country", "Albers"), ("A small region", "Lambert conic"), ("Nothing", "Robinson"))):
        x = 20 + i * 166
        out.append(f'<path d="M430 64C430 120 {x + 78} 90 {x + 78} 152M{x + 78} 176V216" fill="none" stroke="#8a8276" stroke-width="1.5"/>')
        out.append(f'<text x="{x + 78}" y="169" text-anchor="middle" fill="#be5c3e">{why}</text>')
        box(x, 216, 156, what, "#e6e3c6" if i == 3 else "#fff")
    box(320, 24, 220, "What must be right?", "#26547c", "#fff")
    return "\n".join([*out, "</svg>", ""])


def how_it_went():
    """Who told what to whom, from top to bottom."""
    names = ["Gauge at Kelda", "Ingest", "API", "Skerrow Ferries"]
    at = lambda i: 110 + i * 200
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 820 400" {FACE} font-size="14">', '<rect width="820" height="400" rx="10" fill="#faf7ee"/>']
    for i, n in enumerate(names):
        out.append(f'<path d="M{at(i)} 60V380" stroke="#c9c2b0" stroke-dasharray="4 4"/><rect x="{at(i) - 75}" y="22" width="150" height="38" rx="8" fill="#26547c"/><text x="{at(i)}" y="46" text-anchor="middle" fill="#fff">{n}</text>')
    for y, a, b, text, bad in ((105, 0, 1, "02:14  3.614 m, tomorrow", 0), (155, 1, 2, "the latest is tomorrow", 0), (205, 2, 3, "02:21  surge of 1.42 m", 1), (305, 0, 1, "02:56  3.598 m, tomorrow", 0), (345, 1, 0, "refused, 86396 s ahead", 1)):
        ink = "#be5c3e" if bad else "#3a322a"
        s = 1 if b > a else -1
        out.append(f'<path d="M{at(a)} {y}H{at(b) - 9 * s}" stroke="{ink}" stroke-width="2"/><path d="M{at(b)} {y}l{-11 * s} -5v10z" fill="{ink}"/><text x="{(at(a) + at(b)) / 2}" y="{y - 8}" text-anchor="middle" fill="{ink}" font-size="13">{text}</text>')
    out.append('<rect x="235" y="238" width="350" height="34" rx="6" fill="#e6e3c6"/><text x="410" y="260" text-anchor="middle" fill="#3a322a">02:56  v2.3.1 is out</text>')
    return "\n".join([*out, "</svg>", ""])


def data():
    """Data and config files that people keep."""
    put(S + "Brand/colours.json", {
        "name": "Ternhollow", "updated": T("{{2026-08-20}}"),
        "colours": {"ink": {"hex": "#3a322a", "use": "text and lines"}, "tern": {"hex": "#26547c", "use": "links, ferries, the logo"}, "rust": {"hex": "#be5c3e", "use": "roads and one thing on each page"}, "shore": {"hex": "#e6e3c6", "use": "paper"}, "shallow": {"hex": "#c9e1e4", "use": "water, never text"}},
        "type": {"headings": "Baskerville", "text": "Avenir Next", "maps": {"names": "Ternhollow Sans", "water": "italic, letters apart"}},
        "logo": {"files": ["logo.svg", "logo.png", "logo.icns"], "smallest_px": 24, "never": ["on photos", "in red"]},
    }, "2026-08-20 14:31")
    put(S + "customers.json", [
        {"id": c, "name": n, "contact": {"name": who, "email": mail, "phone": phone}, "address": {"street": street, "town": town}, "since": T("{{%s}}" % since), "tags": tags}
        for (c, n, who, mail, phone, street, town, since), tags in zip(CUSTOMERS, (["harbour", "hosting"], ["print"], ["web", "print"], ["print", "drone"], ["archive"], ["workshop"], ["illustration"]))
    ], "2026-12-08 10:10")
    put("Documents/Studio/Contracts/clauses.yaml", """# The parts that our agreements are put together from
version: 7
changed: {{2026-11-30}}
defaults: &defaults
  currency: EUR
  due_days: 30
  day_rate: 480
agreements:
  - customer: Skerrow Ferries
    <<: *defaults
    starts: {{2027-01-01}}
    ends: {{2027-12-31}}
    included:
      - winter and summer timetable maps
      - route diagrams for four ships
      - the web map, kept running
    days_per_quarter: 6
    notice: |
      Either side can end this with two months' notice,
      in writing, to the end of a quarter.
  - customer: Port Averil Harbour Office
    <<: *defaults
    day_rate: 450   # they were first
    starts: {{2024-02-01}}
    ends: null
    included: [tide gauge hosting, harbour chart]
""", "2026-11-30 15:02")
    put("Documents/Home/Boiler/settings.xml", """<?xml version="1.0" encoding="UTF-8"?>
<!-- Copied from the display, so that nobody has to look for the manual again -->
<boiler model="Hearth 24" installed="{{2023-10-12}}">
  <heating curve="1.2">
    <period from="06:00" to="08:30" target="20.5"/>
    <period from="17:00" to="22:30" target="21"/>
    <night target="16"/>
  </heating>
  <water target="52" legionella="{{2026-12-06|%A}}"/>
  <service last="{{2026-10-08}}" by="Callum" phone="555-0190">
    <note>Pressure was 0.9 bar, filled to 1.6. Look at it in January.</note>
  </service>
</boiler>
""", "2026-10-08 12:15")
    plist = {"Name": "Skerrow Isles", "Zoom": 9.5, "Center": {"Latitude": 60.03, "Longitude": -10.4}, "Layers": ["coast", "contours", "ferries", "tide gauges"], "Contours": {"Every": 40, "Labels": True}, "Changed": DT("2026-12-10 16:20"), "Recent": ["Kelda Point", "Averil Sound", "Tern Bank"]}
    put("Library/Preferences/example.mapdesk.plist", plistlib.dumps(plist, fmt=plistlib.FMT_BINARY), "2026-12-10 16:20")
    put("Projects/models/mapdesk-view.plist", plistlib.dumps(plist), "2026-12-10 16:21")
    put("Documents/Travel/Coast path.gpx", gpx(), "2026-05-24 19:05")


def gpx():
    from .isles import heights, lonlat, roads, sample

    pts = roads()[0]
    out = ['<?xml version="1.0" encoding="UTF-8"?>', '<gpx version="1.1" creator="Trailpad 5" xmlns="http://www.topografix.com/GPX/1/1">', "  <trk>", "    <name>Port Averil to Northwick</name>", "    <trkseg>"]
    for i, (x, y) in enumerate(pts):
        lon, lat = lonlat(x, y)
        out.append(f'      <trkpt lat="{lat}" lon="{lon}"><ele>{max(sample(heights(), x, y), 3):.1f}</ele><time>{T("{{2026-05-24}}")}T{9 + i // 30:02}:{i % 30 * 2:02}:00Z</time></trkpt>')
    return "\n".join([*out, "    </trkseg>", "  </trk>", "</gpx>", ""])
