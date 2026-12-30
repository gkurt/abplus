"""The tide gauges: a year of readings, and what is made of them. The night of the incident is in all of them."""

import json
import sqlite3
from datetime import datetime, timedelta

import numpy as np

from .core import D, DT, T, place, put, rng, stamp
from .isles import GAUGES, lonlat, towns

BASE = "Projects/tide-analysis/"
# Hours of a period, then height in metres and phase at each gauge.
PARTS = [("M2", 12.4206012), ("S2", 12.0), ("N2", 12.65834751), ("K1", 23.93447213), ("O1", 25.81933871), ("M4", 6.2103006)]
SIZES = {"PAV": (1.42, 0.48, 0.29, 0.11, 0.09, 0.05), "BRN": (1.31, 0.45, 0.27, 0.10, 0.08, 0.04), "LSR": (1.36, 0.46, 0.28, 0.12, 0.09, 0.07), "KEL": (1.18, 0.40, 0.24, 0.10, 0.08, 0.03)}
LAG = {"PAV": 0.0, "BRN": 0.42, "LSR": 0.25, "KEL": -0.35}
MEAN = {"PAV": 2.60, "BRN": 2.45, "LSR": 2.52, "KEL": 2.20}
EPOCH = datetime(2024, 1, 1)


def predicted(gauge, hours):
    h = np.full_like(hours, MEAN[gauge])
    for (_, period), size, phase in zip(PARTS, SIZES[gauge], (0.3, 1.1, 2.0, 0.7, 2.9, 1.6)):
        h = h + size * np.cos(2 * np.pi * (hours - LAG[gauge]) / period - phase)
    return h


def hours_of(when):
    return (when - EPOCH).total_seconds() / 3600


def surge(r, n):
    """Weather that comes and goes over days."""
    a = np.zeros(n)
    steps = r.normal(0, 0.0105, n)
    x = 0.0
    for i in range(n):
        x = x * 0.9965 + steps[i]
        a[i] = x
    return a


def readings():
    """Every ten minutes at four gauges, for a year up to the end of the story."""
    end = DT("2026-12-18 08:00")
    count = 365 * 144 + 1
    start = end - timedelta(minutes=10 * (count - 1))
    hours = hours_of(start) + np.arange(count) / 6
    out = {}
    weather = surge(rng("weather"), count)
    # The storm of 5 December, which the report speaks of.
    storm = np.exp(-(((hours - hours_of(DT("2026-12-05 03:20"))) / 7.65) ** 2))
    for g, _ in GAUGES:
        r = rng("gauge" + g)
        should = predicted(g, hours)
        calm = 1 - 0.93 * np.exp(-(((hours - hours_of(DT("2026-12-05 03:20"))) / 22) ** 4))
        extra = (weather * (0.9 + 0.2 * r.random()) + surge(r, count) * 0.12) * calm + storm * {"PAV": 0.90, "BRN": 0.84, "LSR": 0.78, "KEL": 1.03}[g]
        level = should + extra + r.normal(0, 0.008, count)
        season = 9.4 + 3.6 * np.sin(2 * np.pi * (hours / 8766 - 0.40))
        temp = season + 0.35 * np.sin(2 * np.pi * hours / 24) + r.normal(0, 0.06, count)
        battery = 12.9 - (hours - hours[0]) % 2900 / 2900 * 1.1 + 0.12 * np.sin(2 * np.pi * hours / 24)
        good = np.full(count, "ok", dtype=object)
        good[r.random(count) < 0.0012] = "suspect"
        gone = np.zeros(count, bool)
        for _ in range(3):
            a = int(r.integers(count - 200))
            gone[a : a + int(r.integers(4, 40))] = True
        if g == "KEL":
            a = hours_of(DT("2026-11-12 02:10"))
            good[(hours >= a) & (hours <= a + 50 / 60)] = "clock"
        out[g] = (should, level, temp, battery, good, gone)
    return start, count, out


def tables():
    start, count, all_ = readings()
    times = [(start + timedelta(minutes=10 * i)).strftime("%Y-%m-%dT%H:%MZ") for i in range(count)]
    rows = []
    for i, t in enumerate(times):
        for g, (should, level, temp, battery, good, gone) in all_.items():
            if not gone[i]:
                rows.append((t, g, round(level[i], 3), round(should[i], 3), round(level[i] - should[i], 3), round(temp[i], 1), round(battery[i], 2), good[i]))
    head = "time_utc,gauge,level_m,predicted_m,surge_m,water_temp_c,battery_v,quality"
    put(BASE + "data/readings.csv", head + "\n" + "".join(f"{a},{b},{c:.3f},{d:.3f},{e:.3f},{f:.1f},{h:.2f},{q}\n" for a, b, c, d, e, f, h, q in rows), "2026-12-18 08:02")
    parquet(rows)
    database(rows)
    return all_, start


def parquet(rows):
    import pyarrow as pa
    import pyarrow.parquet as pq

    cols = list(zip(*rows))
    utc = pa.timestamp("ms", tz="UTC")
    table = pa.table({
        "time": pa.array([datetime.strptime(t, "%Y-%m-%dT%H:%MZ") for t in cols[0]], pa.timestamp("ms")).cast(utc),
        "gauge": pa.array(cols[1]).dictionary_encode(),
        "level_m": pa.array(cols[2], pa.float32()), "predicted_m": pa.array(cols[3], pa.float32()), "surge_m": pa.array(cols[4], pa.float32()),
        "water_temp_c": pa.array(cols[5], pa.float32()), "battery_v": pa.array(cols[6], pa.float32()), "quality": pa.array(cols[7]).dictionary_encode(),
    })
    p = place(BASE + "data/readings.parquet")
    pq.write_table(table, p, compression="zstd", row_group_size=50_000)
    stamp(p, "2026-12-18 08:03")


def tide_table(gauge, first, days):
    """High and low water: time, height and which."""
    start = datetime.combine(first, datetime.min.time())
    h0 = hours_of(start)
    t = h0 + np.arange(days * 1440) / 60
    h = predicted(gauge, t)
    turn = np.nonzero((h[1:-1] - h[:-2]) * (h[2:] - h[1:-1]) <= 0)[0] + 1
    return [(start + timedelta(minutes=int(i)), round(float(h[i]), 2), "high" if h[i] > h[i - 1] or h[i] > h[i + 1] else "low") for i in turn]


STATIONS = [("PAV", "Port Averil", "customs quay, on the north steps", "2024-02-06"), ("BRN", "Brannoch", "ferry pier", "2024-02-19"), ("LSR", "Little Sorrel", "old maltings wharf", "2024-06-03"), ("KEL", "Kelda Point", "below the lighthouse", "2025-09-20")]

ALERTS = [
    ("2026-01-14 05:40", "PAV", "surge", 0.61, "sent"), ("2026-02-03 17:20", "BRN", "surge", 0.55, "sent"), ("2026-03-22 21:10", "KEL", "battery", 11.78, "sent"),
    ("2026-10-28 14:30", "LSR", "surge", 0.52, "sent"), ("2026-11-12 02:21", "KEL", "surge", 1.42, "false alarm"), ("2026-12-04 20:50", "KEL", "surge", 0.51, "sent"),
    ("2026-12-05 00:40", "BRN", "surge", 0.74, "sent"), ("2026-12-05 00:50", "PAV", "surge", 0.81, "sent"), ("2026-12-05 03:20", "KEL", "surge", 1.03, "sent"),
]


def database(rows):
    p = place(BASE + "data/tidewatch.sqlite")
    p.unlink(missing_ok=True)
    db = sqlite3.connect(p)
    db.executescript(
        """
        CREATE TABLE gauges (code TEXT PRIMARY KEY, name TEXT NOT NULL, place TEXT, installed DATE, lat REAL, lon REAL);
        CREATE TABLE daily (day DATE, gauge TEXT REFERENCES gauges(code), highest_m REAL, lowest_m REAL, mean_surge_m REAL, water_temp_c REAL, readings INTEGER, PRIMARY KEY (day, gauge));
        CREATE TABLE alerts (id INTEGER PRIMARY KEY, raised TEXT, gauge TEXT REFERENCES gauges(code), kind TEXT, value REAL, outcome TEXT);
        CREATE TABLE subscribers (id INTEGER PRIMARY KEY, name TEXT, email TEXT, gauges TEXT, since DATE);
        CREATE TABLE high_waters (time TEXT, gauge TEXT REFERENCES gauges(code), height_m REAL, kind TEXT);
        CREATE VIEW storms AS SELECT * FROM alerts WHERE kind = 'surge' AND value > 0.7;
        CREATE INDEX daily_gauge ON daily (gauge);
        """
    )
    at = {t[0]: lonlat(t[1], t[2]) for t in towns()}
    db.executemany("INSERT INTO gauges VALUES (?,?,?,?,?,?)", [(c, n, w, D(d).isoformat(), at[n][1], at[n][0]) for c, n, w, d in STATIONS])
    days = {}
    for t, g, level, _, extra, temp, _, q in rows:
        days.setdefault((t[:10], g), []).append((level, extra, temp))
    db.executemany("INSERT INTO daily VALUES (?,?,?,?,?,?,?)", [(d, g, max(v[0] for v in vs), min(v[0] for v in vs), round(sum(v[1] for v in vs) / len(vs), 3), round(sum(v[2] for v in vs) / len(vs), 1), len(vs)) for (d, g), vs in days.items()])
    db.executemany("INSERT INTO alerts (raised, gauge, kind, value, outcome) VALUES (?,?,?,?,?)", [(DT(a).strftime("%Y-%m-%d %H:%M"), *rest) for a, *rest in ALERTS])
    from .world import CUSTOMERS

    people = [(c[2], c[3], g, D(d).isoformat()) for c, g, d in zip(CUSTOMERS, ("PAV", "BRN,KEL", "PAV,BRN,LSR,KEL", "KEL", "BRN", "LSR", "LSR"), ("2024-02-08", "2024-06-11", "2024-06-04", "2025-09-22", "2025-03-01", "2025-09-02", "2026-03-10"))]
    db.executemany("INSERT INTO subscribers (name, email, gauges, since) VALUES (?,?,?,?)", people)
    for g, _ in GAUGES:
        db.executemany("INSERT INTO high_waters VALUES (?,?,?,?)", [(t.strftime("%Y-%m-%d %H:%M"), g, h, k) for t, h, k in tide_table(g, D("2026-12-01"), 62)])
    db.commit()
    db.execute("VACUUM")
    db.close()
    stamp(p, "2026-12-18 08:03")


# The logs

ROUTES = [("/v1/gauges", 6), ("/v1/gauges/PAV/latest", 22), ("/v1/gauges/BRN/latest", 13), ("/v1/gauges/LSR/latest", 10), ("/v1/gauges/KEL/latest", 11), ("/v1/predict?gauge=PAV&days=2", 14), ("/v1/predict?gauge=BRN&days=7", 6), ("/v1/predict?gauge=KEL&days=2", 5), ("/tiles/winter/7/60/37.png", 9), ("/v1/ferries/today", 12), ("/healthz", 14)]
AGENTS = ["ferry-board/1.8", "web", "ios-app/3.2", "harbour-display/2.0", "uptime-check"]
FAILED = 1284
TRACE = """Traceback (most recent call last):
  File "/srv/tidewatch/api/routes.py", line 88, in latest
    return summary(gauge, store.latest(gauge))
  File "/srv/tidewatch/api/summary.py", line 41, in summary
    surge = reading.level - predictor.at(gauge, reading.time)
  File "/srv/tidewatch/predict/harmonic.py", line 63, in at
    raise ReadingInFuture(gauge, reading_time, now)
tidewatch.errors.ReadingInFuture: KEL: reading is 86397 s ahead of this server
"""


def log_line(t, level, part, text):
    return f"{t.strftime('%Y-%m-%dT%H:%M:%S')}.{t.microsecond // 1000:03}Z {level:<5} {part:<9} {text}\n"


def request(r, t, status=None, route=None):
    names, weights = zip(*ROUTES)
    route = route or names[int(np.searchsorted(CUM, r.random() * CUM[-1]))]
    ms = int(r.gamma(2.2, 9)) + 2 + (40 if "predict" in route else 0)
    if status is None:
        x = r.random()
        status = 404 if x < 0.004 else 304 if x < 0.11 else 200
    ident = f"{int(r.integers(16**8)):08x}"
    return f"GET {route} {status} {ms}ms req={ident} client={AGENTS[int(r.integers(5))]}"


CUM = np.cumsum([w for _, w in ROUTES])


def logs(size=50_000_000):
    """A month of the service, about 50 MB, with the bad night in the middle and the storm near the end."""
    r = rng("log")
    start, end = DT("2026-11-09 00:00:03"), DT("2026-12-18 08:41:50")
    bad, fixed = DT("2026-11-12 02:14:07"), DT("2026-11-12 03:02:11")
    wanted = int(size / 104)
    at = np.sort(r.random(wanted)) * (end - start).total_seconds()
    lines = []
    for s in at:
        t = start + timedelta(seconds=float(s))
        inside = bad < t < fixed
        x = r.random()
        if x < 0.90:
            text = request(r, t)
            if inside and "KEL" in text:
                continue
            level = "WARN" if " 404 " in text else "INFO"
            lines.append((t, log_line(t, level, "http", text)))
        elif x < 0.955:
            g = GAUGES[int(r.integers(4))][0]
            if inside and g == "KEL":
                continue
            h = float(predicted(g, np.array([hours_of(t)]))[0]) + float(r.normal(0, 0.05))
            lines.append((t, log_line(t, "INFO", "ingest", f"reading gauge={g} level={h:.3f} battery={12.9 - r.random():.2f}")))
        elif x < 0.985:
            lines.append((t, log_line(t, "DEBUG", "cache", f"kept predictions gauge={GAUGES[int(r.integers(4))][0]} hits={int(r.integers(40, 900))} age={int(r.integers(1, 590))}s")))
        elif x < 0.9985:
            lines.append((t, log_line(t, "INFO", "tiles", f"rendered style=winter zoom=7 count={int(r.integers(4, 64))} in {int(r.integers(90, 1400))}ms")))
        else:
            lines.append((t, log_line(t, "WARN", "ingest", f"gauge={GAUGES[int(r.integers(4))][0]} is late by {int(r.integers(61, 400))} s, trying again")))
    say = lambda when, level, part, text: lines.append((DT(when), log_line(DT(when), level, part, text)))
    say("2026-11-12 02:12:40", "WARN", "ingest", "gauge=KEL has not reported for 620 s")
    say("2026-11-12 02:14:06", "INFO", "ingest", "gauge=KEL is back after a battery change, firmware 1.4.2")
    say("2026-11-12 02:14:08", "INFO", "ingest", T("reading gauge=KEL level=3.614 battery=12.88 time={{2026-11-13|%Y-%m-%d}}T02:14:05Z"))
    span = (DT("2026-11-12 03:02:06") - DT("2026-11-12 02:14:11")).total_seconds()
    for i, s in enumerate(np.sort(r.random(FAILED)) * span):
        t = DT("2026-11-12 02:14:11") + timedelta(seconds=float(s))
        text = log_line(t, "ERROR", "http", request(r, t, 500, "/v1/gauges/KEL/latest"))
        lines.append((t, text + (TRACE if i % 9 == 0 else "")))
    say("2026-11-12 02:21:33", "WARN", "alerts", "surge at KEL is 1.42 m above the prediction, sending to 3 subscribers")
    say("2026-11-12 02:21:34", "INFO", "alerts", "sent alert=5 to hana@skerrowferries.example")
    say("2026-11-12 02:21:34", "INFO", "alerts", "sent alert=5 to amara@keldapoint.example")
    say("2026-11-12 02:21:35", "INFO", "alerts", "sent alert=5 to walter@mosslantern.example")
    say("2026-11-12 02:31:02", "ERROR", "watch", "error rate is 31% over 15 minutes, calling jonas@ternhollow.example")
    say("2026-11-12 02:48:19", "WARN", "admin", "jonas set gauge=KEL offline")
    say("2026-11-12 02:56:44", "INFO", "deploy", "stopping v2.3.0")
    say("2026-11-12 02:56:52", "INFO", "deploy", "started v2.3.1: readings more than 120 s ahead are refused")
    say("2026-11-12 03:02:07", "WARN", "ingest", "refused a reading from gauge=KEL, 86396 s ahead")
    say("2026-11-12 03:02:11", "INFO", "admin", "jonas set gauge=KEL online, clock is right again")
    say("2026-11-12 03:04:30", "INFO", "alerts", "sent correction for alert=5 to 3 subscribers")
    for when, gauge, value in (("2026-12-04 20:50:12", "KEL", 0.51), ("2026-12-05 00:40:11", "BRN", 0.74), ("2026-12-05 00:50:09", "PAV", 0.81), ("2026-12-05 03:20:08", "KEL", 1.03)):
        say(when, "WARN", "alerts", f"surge at {gauge} is {value:.2f} m above the prediction, sending to 3 subscribers")
    lines.sort(key=lambda p: p[0])
    put("Projects/tidewatch-logs/tidewatch-api.log", "".join(x[1] for x in lines), "2026-12-18 08:41:50")
    json_logs(r)
    access(r)


def json_logs(r):
    out = []
    jobs = ["send_alerts", "nightly_report", "refresh_predictions", "thin_old_readings", "backup"]
    t = DT("2026-11-11 00:00:02")
    while t < DT("2026-11-13 00:00:00"):
        t += timedelta(seconds=float(r.exponential(46)))
        job = jobs[int(r.integers(5))]
        out.append((t, {"time": t.isoformat(timespec="milliseconds") + "Z", "level": "info", "logger": "worker", "msg": "job done", "job": job, "ms": int(r.gamma(2, 180)), "attempt": 1, "host": "tide-2"}))
    for i in range(41):
        t = DT("2026-11-12 02:15:10") + timedelta(seconds=68 * i + float(r.random() * 5))
        out.append((t, {"time": t.isoformat(timespec="milliseconds") + "Z", "level": "error", "logger": "worker", "msg": "job failed", "job": "refresh_predictions", "attempt": 1 + i % 5, "host": "tide-2", "error": {"type": "ReadingInFuture", "gauge": "KEL", "ahead_s": 86397}, "next_try_s": 2 ** (i % 5 + 1)}))
    t = DT("2026-11-12 02:21:33")
    out.append((t, {"time": t.isoformat(timespec="milliseconds") + "Z", "level": "warn", "logger": "alerts", "msg": "surge alert", "gauge": "KEL", "surge_m": 1.42, "subscribers": 3, "host": "tide-2"}))
    out.sort(key=lambda p: p[0])
    put("Projects/tidewatch-logs/worker.{{2026-11-12}}.jsonl", "".join(json.dumps(x[1]) + "\n" for x in out), "2026-11-13 00:00")


def access(r):
    """The website's own log, in the format of web servers."""
    pages = ["/", "/work", "/work/skerrow-atlas", "/about", "/contact", "/journal/reading-contours", "/journal/the-1894-parish-map", "/assets/site.css", "/assets/map.svg", "/assets/ternhollow-sans.woff", "/favicon.ico", "/feed.xml"]
    nets = ["192.0.2.", "198.51.100.", "203.0.113."]
    seen = ["Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Safari/605.1.15", "Mozilla/5.0 (X11; Linux x86_64) Firefox/145.0", "Mozilla/5.0 (iPhone; CPU iPhone OS 26_1 like Mac OS X) Mobile Safari/604.1", "FeedReader/2.4 (+https://reader.example)"]
    t, out = DT("2026-12-15 00:00:09"), []
    while t < DT("2026-12-18 08:30:00"):
        t += timedelta(seconds=float(r.exponential(34)))
        page = pages[min(int(r.exponential(3)), 11)]
        status = 200 if r.random() > 0.03 else 404
        if status == 404:
            page = ["/wp-login.php", "/work/harbour-chart", "/robots.txt"][int(r.integers(3))]
        out.append(f'{nets[int(r.integers(3))]}{int(r.integers(2, 250))} - - [{t.strftime("%d/%b/%Y:%H:%M:%S")} +0000] "GET {page} HTTP/2.0" {status} {int(r.integers(400, 60000))} "-" "{seen[int(r.integers(4))]}"\n')
    put("Projects/tidewatch-logs/ternhollow.example.access.log", "".join(out), "2026-12-18 08:30")
