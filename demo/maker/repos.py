"""Git repositories with a past: several people, branches, merges, tags, a stash, worktrees and a merge that is not finished."""

import os
import shutil
import subprocess

from . import core
from .core import DT, T, place, put, stamp
from .world import JONAS, MAIL, MAYA, PRIYA, TOMAS

INGRID = "Ingrid Solheim"
WHO = {**MAIL, INGRID: "ingrid@harbour-office.example"}
SERVER = ".local/share/git-server"
P = "Projects/"


class Repo:
    def __init__(self, name, remote):
        self.dir = place(P + name)
        self.name = name
        shutil.rmtree(self.dir, ignore_errors=True)
        self.bare = place(f"{SERVER}/{remote}")
        shutil.rmtree(self.bare, ignore_errors=True)
        self.bare.mkdir(parents=True)
        self.dir.mkdir(parents=True)
        self.when = "2024-01-01 09:00"
        self.git("init", "-q", "--bare", "-b", "main", "--template=", at=self.bare)
        self.git("init", "-q", "-b", "main", "--template=")
        host = "git." + remote.split("/")[0] + ".example"
        self.git("remote", "add", "origin", f"https://{host}/{remote.split('/', 1)[1]}")
        self.server = ["-c", f"url.{self.bare}.insteadOf=https://{host}/{remote.split('/', 1)[1]}"]
        put(f"{SERVER}/{remote}/description", f"{name}\n", "2024-01-01 09:00")

    def git(self, *args, who=MAYA, at=None, ok=(0,), when=None):
        date = DT(when or self.when).strftime("%Y-%m-%dT%H:%M:%S+0000")
        env = {
            "PATH": os.environ["PATH"], "HOME": str(core.ROOT), "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1", "TZ": "UTC", "LC_ALL": "C", "GIT_EDITOR": ":",
            "GIT_AUTHOR_NAME": who, "GIT_AUTHOR_EMAIL": WHO[who], "GIT_COMMITTER_NAME": who, "GIT_COMMITTER_EMAIL": WHO[who], "GIT_AUTHOR_DATE": date, "GIT_COMMITTER_DATE": date,
        }
        done = subprocess.run(["git", "-c", "gc.auto=0", "-c", "maintenance.auto=false", "-c", "core.autocrlf=false", *map(str, args)], cwd=at or self.dir, env=env, capture_output=True)
        if done.returncode not in ok:
            raise RuntimeError(f"git {args}: {done.stderr.decode()}{done.stdout.decode()}")
        return done.stdout.decode().strip()

    def write(self, files, at=None):
        for name, text in files.items():
            p = (at or self.dir) / name
            if text is None:
                p.unlink()
                continue
            if callable(text):
                text = text(p.read_text())
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(text if isinstance(text, bytes) else T(text).encode())
            stamp(p, self.when)

    def commit(self, who, when, message, files=None, at=None):
        self.when = when
        self.write(files or {}, at)
        self.git("add", "-A", at=at)
        self.git("commit", "-q", "--allow-empty", "-m", T(message), who=who, at=at)

    def branch(self, name, start=None):
        self.git("switch", "-q", "-c", name, *([start] if start else []))

    def switch(self, name):
        self.git("switch", "-q", name)

    def merge(self, who, when, name, message=None, delete=True):
        self.when = when
        self.git("merge", "-q", "--no-ff", "-m", message or f"Merge branch '{name}'", name, who=who)
        if delete:
            self.git("branch", "-q", "-d", name)

    def tag(self, name, message):
        self.git("tag", "-a", name, "-m", message)

    def push(self, *what):
        self.git(*self.server, "push", "-q", "-u", "origin", *what)

    def tidy(self, when):
        """One pack in place of thousands of small files, and dates that fit."""
        for d in (self.dir, self.bare):
            self.git("repack", "-adq", at=d)
        for d in (self.dir / ".git", self.bare):
            for f in d.rglob("*"):
                stamp(f, when)


def swap(*pairs):
    def change(text):
        for old, new in pairs:
            assert old in text, old
            text = text.replace(old, new, 1)
        return text

    return change


def plus(more):
    return lambda text: text + more


HARMONIC = '''"""The tide as a sum of waves."""

import json
from dataclasses import dataclass
from datetime import datetime, timezone
from math import cos, pi
from pathlib import Path

EPOCH = datetime(2024, 1, 1, tzinfo=timezone.utc)


@dataclass(frozen=True)
class Part:
    name: str
    period_h: float
    height_m: float
    phase: float


class Predictor:
    def __init__(self, parts: dict[str, list[Part]], mean: dict[str, float]):
        self.parts = parts
        self.mean = mean

    @classmethod
    def load(cls, path: Path) -> "Predictor":
        raw = json.loads(path.read_text())
        parts = {g: [Part(**p) for p in v["parts"]] for g, v in raw.items()}
        return cls(parts, {g: v["mean_m"] for g, v in raw.items()})

    def at(self, gauge: str, time: datetime) -> float:
        """Metres above the lowest tide of the chart."""
        hours = (time - EPOCH).total_seconds() / 3600
        waves = (p.height_m * cos(2 * pi * hours / p.period_h - p.phase) for p in self.parts[gauge])
        return self.mean[gauge] + sum(waves)
'''

ROUTES = '''"""What the world can ask."""

from datetime import datetime, timedelta, timezone

from starlette.applications import Starlette
from starlette.responses import JSONResponse
from starlette.routing import Route

from tidewatch.api.summary import summary
from tidewatch.predict import predictor
from tidewatch.store import store


async def gauges(request):
    return JSONResponse([g.as_dict() for g in store.gauges()])


async def latest(request):
    gauge = request.path_params["gauge"].upper()
    reading = store.latest(gauge)
    if reading is None:
        return JSONResponse({"error": f"There is no gauge {gauge}"}, status_code=404)
    return JSONResponse(summary(reading))


async def predict(request):
    gauge = request.query_params.get("gauge", "PAV").upper()
    days = min(int(request.query_params.get("days", 2)), 31)
    start = datetime.now(timezone.utc).replace(minute=0, second=0, microsecond=0)
    times = [start + timedelta(minutes=10 * i) for i in range(days * 144)]
    return JSONResponse([{"time": t.isoformat(), "level_m": round(predictor.at(gauge, t), 3)} for t in times])


app = Starlette(
    routes=[
        Route("/v1/gauges", gauges),
        Route("/v1/gauges/{gauge}/latest", latest),
        Route("/v1/predict", predict),
    ]
)
'''

SUMMARY = '''"""One reading in words that a person can use."""

from tidewatch.predict import predictor
from tidewatch.store import Reading


def summary(reading: Reading) -> dict:
    tide = predictor.at(reading.gauge, reading.time)
    return {
        "gauge": reading.gauge,
        "time": reading.time.isoformat(),
        "level_m": round(reading.level_m, 2),
        "tide_m": round(tide, 2),
        "surge_m": round(reading.level_m - tide, 2),
    }
'''

STORE = '''"""Readings in PostgreSQL."""

from dataclasses import asdict, dataclass
from datetime import datetime


@dataclass(frozen=True)
class Reading:
    gauge: str
    time: datetime
    level_m: float
    battery_v: float


@dataclass(frozen=True)
class Gauge:
    code: str
    name: str
    place: str

    def as_dict(self) -> dict:
        return asdict(self)


class Store:
    def __init__(self, pool):
        self.pool = pool

    def latest(self, gauge: str) -> Reading | None:
        row = self.pool.fetchrow(
            "SELECT gauge, time, level_m, battery_v FROM readings WHERE gauge = $1 ORDER BY time DESC LIMIT 1", gauge
        )
        return Reading(**row) if row else None

    def add(self, reading: Reading) -> None:
        self.pool.execute(
            "INSERT INTO readings VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
            reading.gauge, reading.time, reading.level_m, reading.battery_v,
        )
'''

INGEST = '''"""Takes readings from the gauges."""

import logging
from datetime import datetime

from tidewatch.store import Reading, store

log = logging.getLogger("ingest")


def accept(raw: dict) -> Reading:
    """Checks a reading and keeps it."""
    reading = Reading(
        gauge=raw["gauge"].upper(),
        time=datetime.fromisoformat(raw["time"]),
        level_m=float(raw["level"]),
        battery_v=float(raw["battery"]),
    )
    store.add(reading)
    log.info("reading gauge=%s level=%.3f battery=%.2f", reading.gauge, reading.level_m, reading.battery_v)
    return reading
'''

ERRORS = '''"""What can go wrong, by name."""


class TidewatchError(Exception):
    pass


class ReadingInFuture(TidewatchError, ValueError):
    """A gauge says that it is later than it is."""

    def __init__(self, gauge, time, now):
        self.ahead_s = round((time - now).total_seconds())
        super().__init__(f"{gauge}: reading is {self.ahead_s} s ahead of this server")
'''

RULES = '''"""When to wake somebody up."""

from dataclasses import dataclass

from tidewatch.store import Reading

SURGE_M = 0.5
BATTERY_V = 11.8


@dataclass(frozen=True)
class Alert:
    gauge: str
    kind: str
    value: float


def check(reading: Reading, tide_m: float) -> Alert | None:
    surge = reading.level_m - tide_m
    if surge > SURGE_M:
        return Alert(reading.gauge, "surge", round(surge, 2))
    if reading.battery_v < BATTERY_V:
        return Alert(reading.gauge, "battery", reading.battery_v)
    return None
'''

APP = '''import { useEffect, useState } from "react";
import { Chart } from "./Chart";
import { latest, predict, type Level, type Summary } from "./api";

export function App({ gauge }: { gauge: string }) {
  const [now, setNow] = useState<Summary>();
  const [tide, setTide] = useState<Level[]>([]);

  useEffect(() => {
    const load = () => latest(gauge).then(setNow);
    load();
    const timer = setInterval(load, 60_000);
    predict(gauge, 2).then(setTide);
    return () => clearInterval(timer);
  }, [gauge]);

  if (!now) return <p className="waiting">Asking the sea…</p>;
  return (
    <main>
      <h1>{now.name}</h1>
      <p className="level">
        {now.level_m.toFixed(2)} m <Surge value={now.surge_m} />
      </p>
      <Chart tide={tide} now={now} />
    </main>
  );
}

function Surge({ value }: { value: number }) {
  if (Math.abs(value) < 0.1) return null;
  return <span className={value > 0.5 ? "surge high" : "surge"}>{value > 0 ? "+" : "−"}{Math.abs(value).toFixed(2)} m</span>;
}
'''

CHART = '''import type { Level, Summary } from "./api";

const WIDTH = 720;
const HEIGHT = 260;

/** The tide of two days as one line, with a dot for the water right now. */
export function Chart({ tide, now }: { tide: Level[]; now: Summary }) {
  if (tide.length === 0) return null;
  const top = Math.max(...tide.map((t) => t.level_m), now.level_m) + 0.3;
  const x = (i: number) => (i / (tide.length - 1)) * WIDTH;
  const y = (m: number) => HEIGHT - (m / top) * HEIGHT;
  const line = tide.map((t, i) => `${i ? "L" : "M"}${x(i).toFixed(1)} ${y(t.level_m).toFixed(1)}`).join("");
  return (
    <svg viewBox={`0 0 ${WIDTH} ${HEIGHT}`} role="img" aria-label="The tide of the next two days">
      <path d={line} className="tide" />
      <circle cx={0} cy={y(now.level_m)} r={6} className="now" />
    </svg>
  );
}
'''

CSS = ''':root {
  --ink: #3a322a;
  --paper: #faf7ee;
  --tide: #26547c;
  --alert: #be5c3e;
}

body {
  background: var(--paper);
  color: var(--ink);
  font: 18px/1.5 "Avenir Next", system-ui, sans-serif;
}

.level {
  font-size: 3.5rem;
  font-weight: 600;
}

.surge.high {
  color: var(--alert);
}

.tide {
  fill: none;
  stroke: var(--tide);
  stroke-width: 3;
}
'''

TEST_HARMONIC = '''from datetime import datetime, timedelta, timezone

import pytest

from tidewatch.predict.harmonic import Part, Predictor

NOON = datetime(2024, 6, 1, 12, tzinfo=timezone.utc)


@pytest.fixture
def moon():
    return Predictor({"PAV": [Part("M2", 12.4206012, 1.42, 0.3)]}, {"PAV": 2.6})


def test_the_tide_stays_between_its_limits(moon):
    levels = [moon.at("PAV", NOON + timedelta(minutes=m)) for m in range(0, 1500, 7)]
    assert min(levels) == pytest.approx(2.6 - 1.42, abs=0.01)
    assert max(levels) == pytest.approx(2.6 + 1.42, abs=0.01)


def test_it_comes_back_after_twelve_hours_and_a_bit(moon):
    later = NOON + timedelta(hours=12.4206012)
    assert moon.at("PAV", later) == pytest.approx(moon.at("PAV", NOON))
'''


def harmonics():
    import json

    from .tides import MEAN, PARTS, SIZES

    phases = (0.3, 1.1, 2.0, 0.7, 2.9, 1.6)
    return json.dumps({g: {"mean_m": MEAN[g], "parts": [{"name": n, "period_h": t, "height_m": s, "phase": p} for (n, t), s, p in zip(PARTS, SIZES[g], phases)]} for g in SIZES}, indent=2) + "\n"


def tidewatch():
    r = Repo("tidewatch", "ternhollow/ternhollow/tidewatch.git")
    c = r.commit
    c(MAYA, "2024-01-26 14:10", "A page that says how high the water is", {"README.md": "# tidewatch\n\nHow high is the water in Port Averil?\n", ".gitignore": "__pycache__/\n.venv/\nnode_modules/\ndist/\n.env\n"})
    c(MAYA, "2024-01-26 17:42", "Predict the tide with one wave", {"tidewatch/__init__.py": '__version__ = "0.1.0"\n', "tidewatch/predict/harmonic.py": HARMONIC, "tidewatch/predict/__init__.py": 'from pathlib import Path\n\nfrom tidewatch.predict.harmonic import Predictor\n\npredictor = Predictor.load(Path(__file__).parents[2] / "data" / "harmonics.json")\n', "data/harmonics.json": '{\n  "PAV": {\n    "mean_m": 2.6,\n    "parts": [{"name": "M2", "period_h": 12.4206012, "height_m": 1.42, "phase": 0.3}]\n  }\n}\n'})
    c(JONAS, "2024-02-01 10:21", "Tests for the prediction", {"tests/test_harmonic.py": TEST_HARMONIC, "pyproject.toml": '[project]\nname = "tidewatch"\nversion = "0.1.0"\nrequires-python = ">=3.12"\ndependencies = ["starlette", "asyncpg"]\n\n[dependency-groups]\ndev = ["pytest", "ruff"]\n\n[tool.ruff]\nline-length = 120\n'})
    c(JONAS, "2024-02-02 16:03", "Keep readings in a database", {"tidewatch/store.py": STORE, "migrations/001_readings.sql": "CREATE TABLE readings (\n  gauge TEXT NOT NULL,\n  time TIMESTAMPTZ NOT NULL,\n  level_m REAL NOT NULL,\n  battery_v REAL,\n  PRIMARY KEY (gauge, time)\n);\n"})
    c(JONAS, "2024-02-06 11:37", "Take readings from the gauge at Port Averil", {"tidewatch/ingest/gauges.py": INGEST, "tidewatch/ingest/__init__.py": "", "docs/gauges.md": "# Gauges\n\n| Code | Place | Since |\n|---|---|---|\n| PAV | Port Averil, customs quay | {{2024-02-06}} |\n"})
    r.branch("api")
    c(JONAS, "2024-02-08 09:55", "An API with two questions", {"tidewatch/api/routes.py": ROUTES, "tidewatch/api/__init__.py": "", "tidewatch/api/summary.py": SUMMARY})
    c(JONAS, "2024-02-12 13:20", "Say 404 when there is no such gauge", {"tests/test_api.py": 'from starlette.testclient import TestClient\n\nfrom tidewatch.api.routes import app\n\n\ndef test_an_unknown_gauge_is_not_found():\n    answer = TestClient(app).get("/v1/gauges/XYZ/latest")\n    assert answer.status_code == 404\n'})
    r.switch("main")
    c(MAYA, "2024-02-09 15:12", "Brannoch has a gauge now", {"docs/gauges.md": plus("| BRN | Brannoch, ferry pier | {{2024-02-19}} |\n")})
    r.merge(JONAS, "2024-02-14 10:02", "api")
    c(MAYA, "2024-02-19 18:33", "Six waves instead of one", {"data/harmonics.json": harmonics(), "README.md": "# tidewatch\n\nHow high is the water, and how high should it be?\n\nFour gauges in the Skerrow Isles send the level of the sea every ten minutes. `tidewatch` keeps it, compares it with the tide, and tells\npeople when the two are too far apart.\n\n```sh\nmake dev      # on http://127.0.0.1:8088\nmake test\n```\n", "Makefile": "dev:\n\tuvicorn tidewatch.api.routes:app --reload --port 8088\n\ntest:\n\tpytest -q\n\nlint:\n\truff check . && ruff format --check .\n"})
    r.tag("v1.0.0", "The harbour office uses it")
    r.branch("alerts")
    c(JONAS, "2024-03-05 14:44", "Alert when the surge is over half a metre", {"tidewatch/alerts/rules.py": RULES, "tidewatch/alerts/__init__.py": ""})
    c(JONAS, "2024-03-06 11:08", "Send alerts by mail", {"tidewatch/alerts/send.py": '"""Mails to those who asked for them."""\n\nimport logging\nfrom email.message import EmailMessage\n\nlog = logging.getLogger("alerts")\n\nTEXT = """The sea at {name} stands {value:.2f} m higher than the tide.\n\nIt is measured every ten minutes. We write again when it is over.\n"""\n\n\ndef send(alert, gauge, people, mailer):\n    for person in people:\n        m = EmailMessage()\n        m["To"] = person.email\n        m["From"] = "alerts@tidewatch.example"\n        m["Subject"] = f"High water at {gauge.name}"\n        m.set_content(TEXT.format(name=gauge.name, value=alert.value))\n        mailer.send(m)\n        log.info("sent alert to %s", person.email)\n'})
    c(MAYA, "2024-03-07 09:30", "Say it in words that nobody has to look up", {"tidewatch/alerts/send.py": swap(("The sea at {name} stands {value:.2f} m higher than the tide.", "The sea at {name} is {value:.2f} m higher than it should be."))})
    c(JONAS, "2024-03-11 16:51", "Tests for the alerts", {"tests/test_alerts.py": 'from datetime import datetime, timezone\n\nfrom tidewatch.alerts.rules import check\nfrom tidewatch.store import Reading\n\nNOW = datetime(2024, 3, 11, 12, tzinfo=timezone.utc)\n\n\ndef reading(level, battery=12.6):\n    return Reading("PAV", NOW, level, battery)\n\n\ndef test_calm_water_is_quiet():\n    assert check(reading(2.9), tide_m=2.8) is None\n\n\ndef test_a_surge_wakes_somebody():\n    assert check(reading(3.6), tide_m=2.8).value == 0.8\n\n\ndef test_a_tired_battery_does_too():\n    assert check(reading(2.8, battery=11.5), tide_m=2.8).kind == "battery"\n'})
    r.switch("main")
    c(MAYA, "2024-03-08 12:15", "Licence", {"LICENSE": "Copyright {{2024-03-08|%Y}} Ternhollow\n\nUse it for anything that keeps feet dry.\n"})
    r.merge(JONAS, "2024-03-12 10:10", "alerts")
    r.tag("v1.1.0", "Alerts")
    c(JONAS, "2024-05-31 15:22", "Little Sorrel", {"docs/gauges.md": plus("| LSR | Little Sorrel, old maltings wharf | {{2024-06-03}} |\n")})
    c(JONAS, "2024-06-04 09:48", "Run in a container", {"Dockerfile": 'FROM python:3.12-slim\nWORKDIR /srv\nCOPY . .\nRUN pip install --no-cache-dir . uvicorn\nUSER nobody\nCMD ["uvicorn", "tidewatch.api.routes:app", "--host", "0.0.0.0", "--port", "8088"]\n', "deploy/compose.yaml": "services:\n  api:\n    build: ..\n    ports: [\"8088:8088\"]\n    env_file: ../.env\n    depends_on: [db]\n  db:\n    image: postgres:16\n    volumes: [\"readings:/var/lib/postgresql/data\"]\nvolumes:\n  readings:\n", ".env.example": "DATABASE_URL=postgres://tidewatch:change-me@localhost/tidewatch\nMAIL_KEY=put-your-key-here\nALERT_SURGE_M=0.5\n"})
    r.branch("web")
    c(MAYA, "2024-09-16 11:25", "A page with the water level, large enough for the ferry", {"web/src/App.tsx": APP, "web/src/api.ts": 'const API = import.meta.env.VITE_API ?? "https://api.tidewatch.example";\n\nexport interface Summary {\n  gauge: string;\n  name: string;\n  time: string;\n  level_m: number;\n  tide_m: number;\n  surge_m: number;\n}\n\nexport interface Level {\n  time: string;\n  level_m: number;\n}\n\nasync function get<T>(path: string): Promise<T> {\n  const answer = await fetch(API + path);\n  if (!answer.ok) throw new Error(`${path}: ${answer.status}`);\n  return answer.json();\n}\n\nexport const latest = (gauge: string) => get<Summary>(`/v1/gauges/${gauge}/latest`);\nexport const predict = (gauge: string, days: number) => get<Level[]>(`/v1/predict?gauge=${gauge}&days=${days}`);\n', "web/src/main.css": CSS, "web/package.json": '{\n  "name": "tidewatch-web",\n  "private": true,\n  "scripts": {\n    "dev": "vite",\n    "build": "tsc && vite build"\n  },\n  "dependencies": {\n    "react": "^19.0.0",\n    "react-dom": "^19.0.0"\n  },\n  "devDependencies": {\n    "typescript": "^5.6.0",\n    "vite": "^6.0.0"\n  }\n}\n'})
    c(MAYA, "2024-09-18 17:19", "Draw the tide of two days", {"web/src/Chart.tsx": CHART})
    c(JONAS, "2024-09-23 10:37", "Ask again every minute, not every second", {"web/src/App.tsx": swap(("60_000", "60_000"), ("Asking the sea…", "Asking the sea …"))})
    r.switch("main")
    c(JONAS, "2024-09-19 13:05", "Speed: an index for the latest reading", {"migrations/002_latest.sql": "CREATE INDEX readings_latest ON readings (gauge, time DESC);\n"})
    r.merge(MAYA, "2024-09-25 09:12", "web")
    r.tag("v2.0.0", "A page for everybody")
    r.branch("predictions-cache")
    c(PRIYA, "2025-02-20 15:40", "Keep predictions for ten minutes", {"tidewatch/predict/cache.py": '"""The same tide is asked for thousands of times a day."""\n\nfrom datetime import datetime, timedelta\n\nKEEP = timedelta(minutes=10)\n\n\nclass Cache:\n    def __init__(self, compute):\n        self.compute = compute\n        self.kept: dict[tuple[str, datetime], float] = {}\n\n    def at(self, gauge: str, time: datetime) -> float:\n        key = (gauge, time - (time - datetime.min.replace(tzinfo=time.tzinfo)) % KEEP)\n        if key not in self.kept:\n            self.kept[key] = self.compute(gauge, key[1])\n        return self.kept[key]\n'})
    c(PRIYA, "2025-02-21 11:18", "Forget the old ones, or we run out of memory in May", {"tidewatch/predict/cache.py": swap(("        if key not in self.kept:\n", "        if len(self.kept) > 10_000:\n            self.kept.clear()\n        if key not in self.kept:\n"))})
    r.switch("main")
    r.merge(JONAS, "2025-02-24 10:26", "predictions-cache")
    r.tag("v2.1.0", "Faster")
    c(PRIYA, "2025-03-14 16:22", "Colours from the studio's palette", {"web/src/main.css": swap(("#faf7ee", "#fbf9f2"), ("stroke-width: 3;", "stroke-width: 3;\n  stroke-linecap: round;"))})
    r.branch("kelda-gauge")
    c(JONAS, "2025-09-19 18:47", "Kelda Point, from the lighthouse, with cold hands", {"docs/gauges.md": plus("| KEL | Kelda Point, below the lighthouse | {{2025-09-20}} |\n"), "docs/installing.md": "# Putting up a gauge\n\n1. Find a pipe that goes below the lowest tide.\n2. Screw the box above the highest one. Then add a metre.\n3. Hold the button until the light is green. Green means that the clock is right.\n4. Wait for the first reading before you leave. The boat will wait, too.\n"})
    c(MAYA, "2025-09-20 09:31", "Try again for 30 seconds, the network at Kelda is thin", {"tidewatch/ingest/gauges.py": swap(('log = logging.getLogger("ingest")\n', 'log = logging.getLogger("ingest")\n\nRETRY_S = [1, 5, 30]\n'))})
    r.switch("main")
    r.merge(MAYA, "2025-09-22 10:05", "kelda-gauge")
    r.tag("v2.2.0", "Four gauges")
    r.branch("ferries")
    c(PRIYA, "2026-10-20 14:12", "Which ferries leave today", {"tidewatch/api/ferries.py": '"""The lines of Skerrow Ferries, and whether they run."""\n\nfrom dataclasses import dataclass\n\n\n@dataclass(frozen=True)\nclass Line:\n    start: str\n    end: str\n    minutes: int\n    most_surge_m: float\n\n\nLINES = [\n    Line("Port Averil", "Brannoch", 55, 0.8),\n    Line("Port Averil", "Little Sorrel", 40, 0.9),\n    Line("Little Sorrel", "Kelda Point", 95, 0.6),\n    Line("Brannoch", "Kelda Point", 110, 0.6),\n]\n\n\ndef running(surge_m: float) -> list[Line]:\n    return [line for line in LINES if surge_m <= line.most_surge_m]\n'})
    c(PRIYA, "2026-10-21 10:50", "Tests for the ferries", {"tests/test_ferries.py": 'from tidewatch.api.ferries import running\n\n\ndef test_kelda_stops_first():\n    ends = [line.end for line in running(0.7)]\n    assert "Kelda Point" not in ends\n    assert "Brannoch" in ends\n'})
    c(JONAS, "2026-10-22 09:15", "Answer it at /v1/ferries/today", {"tidewatch/api/routes.py": swap(("from tidewatch.api.summary import summary\n", "from tidewatch.api.ferries import running\nfrom tidewatch.api.summary import summary\n"), ("app = Starlette(", 'async def ferries(request):\n    surge = max(summary(store.latest(g.code))["surge_m"] for g in store.gauges())\n    return JSONResponse([{"from": x.start, "to": x.end, "minutes": x.minutes} for x in running(surge)])\n\n\napp = Starlette('), ('        Route("/v1/predict", predict),\n', '        Route("/v1/predict", predict),\n        Route("/v1/ferries/today", ferries),\n'))})
    r.switch("main")
    r.merge(PRIYA, "2026-10-26 11:33", "ferries")
    r.tag("v2.3.0", "Ferries")
    # The night of the incident.
    r.branch("refuse-the-future")
    c(JONAS, "2026-11-12 02:44", "A test for a gauge that lives in tomorrow", {"tidewatch/errors.py": ERRORS, "tests/test_ingest.py": 'from datetime import datetime, timedelta, timezone\n\nimport pytest\n\nfrom tidewatch.errors import ReadingInFuture\nfrom tidewatch.ingest.gauges import accept\n\n\ndef raw(ahead):\n    time = datetime.now(timezone.utc) + ahead\n    return {"gauge": "KEL", "time": time.isoformat(), "level": "3.614", "battery": "12.88"}\n\n\ndef test_tomorrow_is_refused():\n    with pytest.raises(ReadingInFuture):\n        accept(raw(timedelta(hours=24)))\n\n\ndef test_a_clock_may_be_a_minute_fast():\n    assert accept(raw(timedelta(seconds=60))).gauge == "KEL"\n'})
    c(JONAS, "2026-11-12 02:52", "Refuse readings that are more than 120 s ahead\n\nThe gauge at Kelda Point came back from a battery change with its clock\n24 hours ahead. Its reading was the latest one from then on, and the\nsurge was computed with the tide of tomorrow.", {"tidewatch/ingest/gauges.py": swap(("from datetime import datetime\n\n", "from datetime import datetime, timedelta, timezone\n\nfrom tidewatch.errors import ReadingInFuture\n"), ("RETRY_S = [1, 5, 30]\n", "RETRY_S = [1, 5, 30]\nAHEAD = timedelta(seconds=120)\n"), ("    store.add(reading)\n", "    now = datetime.now(timezone.utc)\n    if reading.time - now > AHEAD:\n        raise ReadingInFuture(reading.gauge, reading.time, now)\n    store.add(reading)\n"))})
    r.switch("main")
    r.merge(JONAS, "2026-11-12 02:55", "refuse-the-future")
    r.tag("v2.3.1", "Readings from the future are refused")
    c(PRIYA, "2026-11-12 14:26", "Mark readings with a wrong clock, so that nobody plots them", {"migrations/003_quality.sql": "ALTER TABLE readings ADD COLUMN quality TEXT NOT NULL DEFAULT 'ok';\n\nUPDATE readings SET quality = 'clock'\nWHERE gauge = 'KEL'\n  AND time BETWEEN '{{2026-11-12}} 02:10Z' AND '{{2026-11-12}} 03:00Z';\n"})
    c(MAYA, "2026-11-13 12:02", "Write down what happened", {"docs/incidents/{{2026-11-12}}.md".replace("{{2026-11-12}}", T("{{2026-11-12}}")): "# {{2026-11-12|%-d %B %Y}}: a gauge from tomorrow\n\n02:14 to 03:02 UTC. 1,284 requests failed, and one false alert went to three people.\n\n**Cause.** The clock of the gauge at Kelda Point was 24 hours ahead after a battery change.\n**Fix.** `v2.3.1` refuses readings that are more than 120 seconds ahead.\n**Still to do.** An alert should need two readings in a row.\n"})
    r.push("main", "--tags")
    # Work that is going on.
    r.branch("dark-mode")
    c(PRIYA, "2026-12-01 16:35", "Colours for the night shift", {"web/src/main.css": plus("\n@media (prefers-color-scheme: dark) {\n  :root {\n    --ink: #ece6d6;\n    --paper: #1c2a3a;\n    --tide: #96c8eb;\n    --alert: #f0906c;\n  }\n}\n")})
    c(PRIYA, "2026-12-03 11:20", "The chart is easier to read with a line at zero", {"web/src/Chart.tsx": swap(('      <path d={line} className="tide" />\n', '      <line x1={0} x2={WIDTH} y1={HEIGHT - 1} y2={HEIGHT - 1} className="zero" />\n      <path d={line} className="tide" />\n'))})
    r.push("dark-mode")
    r.switch("main")
    r.branch("alerts-need-two")
    c(JONAS, "2026-12-08 13:48", "Remember the last alert of each gauge", {"tidewatch/alerts/memory.py": '"""What each gauge said last."""\n\n\nclass Memory:\n    def __init__(self):\n        self.over: dict[str, int] = {}\n\n    def count(self, gauge: str, is_over: bool) -> int:\n        """How many readings in a row were over the limit, this one included."""\n        self.over[gauge] = self.over.get(gauge, 0) + 1 if is_over else 0\n        return self.over[gauge]\n'})
    r.push("alerts-need-two")
    c(MAYA, "2026-12-10 15:07", "Ask for two readings in a row before an alert", {"tidewatch/alerts/rules.py": swap(("from tidewatch.store import Reading\n", "from tidewatch.alerts.memory import Memory\nfrom tidewatch.store import Reading\n"), ("BATTERY_V = 11.8\n", "BATTERY_V = 11.8\nIN_A_ROW = 2\n"), ("def check(reading: Reading, tide_m: float) -> Alert | None:\n    surge = reading.level_m - tide_m\n    if surge > SURGE_M:\n", "def check(reading: Reading, tide_m: float, memory: Memory) -> Alert | None:\n    surge = reading.level_m - tide_m\n    if memory.count(reading.gauge, surge > SURGE_M) >= IN_A_ROW:\n"))})
    c(MAYA, "2026-12-17 17:44", "Tests with a memory", {"tests/test_alerts.py": swap(("from tidewatch.alerts.rules import check\n", "from tidewatch.alerts.memory import Memory\nfrom tidewatch.alerts.rules import check\n"), ("    assert check(reading(2.9), tide_m=2.8) is None\n", "    assert check(reading(2.9), 2.8, Memory()) is None\n"), ("def test_a_surge_wakes_somebody():\n    assert check(reading(3.6), tide_m=2.8).value == 0.8\n", "def test_one_high_reading_can_be_a_seagull():\n    assert check(reading(3.6), 2.8, Memory()) is None\n\n\ndef test_two_are_a_surge():\n    memory = Memory()\n    check(reading(3.5), 2.8, memory)\n    assert check(reading(3.6), 2.8, memory).value == 0.8\n"), ("check(reading(2.8, battery=11.5), tide_m=2.8)", "check(reading(2.8, battery=11.5), 2.8, Memory())"))})
    # Somebody else has pushed to main since.
    other = core.ROOT / P / ".elsewhere"
    r.when = "2026-12-17 10:00"
    shutil.rmtree(other, ignore_errors=True)
    r.git("clone", "-q", "--template=", r.bare, other, at=core.ROOT)
    c(JONAS, "2026-12-17 16:12", "Newer container for the API", {"Dockerfile": swap(("3.12-slim", "3.14-slim"))}, at=other)
    c(JONAS, "2026-12-18 07:55", "Second gauge at Port Averil, on the breakwater", {"docs/gauges.md": plus("| PAB | Port Averil, breakwater | planned for {{2027-01-15|%B}} |\n")}, at=other)
    r.git("push", "-q", "origin", "main", at=other)
    shutil.rmtree(other)
    r.git(*r.server, "fetch", "-q")
    # A stash, a second worktree, and changes that are not committed.
    r.when = "2026-12-15 18:20"
    r.write({"tidewatch/api/summary.py": swap(('        "surge_m": round(reading.level_m - tide, 2),\n', '        "surge_m": round(reading.level_m - tide, 2),\n        "wind_ms": wind(reading.gauge, reading.time),\n'))})
    r.git("stash", "push", "-q", "-m", "try: wind in the summary")
    r.when = "2026-12-16 09:40"
    second = place(P + "tidewatch-dark-mode")
    shutil.rmtree(second, ignore_errors=True)
    r.git("worktree", "add", "-q", second, "dark-mode")
    r.when = "2026-12-18 08:20"
    r.write({"web/src/main.css": plus("\n.zero {\n  stroke: var(--ink);\n  stroke-opacity: 0.4;\n}\n")}, at=second)
    r.write({"docs/alerts.md": "# Alerts\n\nAn alert goes out when the surge is over **0.5 m** in **two readings in a row**, so after ten minutes at the earliest.\n\n- One reading can be a wave, a seal or a wrong clock.\n- Two are weather.\n", "tidewatch/alerts/send.py": swap(("It is measured every ten minutes. We write again when it is over.", "Two readings in a row say so. We write again when it is over."))})
    r.git("add", "docs/alerts.md", "tidewatch/alerts/send.py")
    r.when = "2026-12-18 08:34"
    r.write({"tidewatch/alerts/rules.py": swap(("SURGE_M = 0.5\n", "SURGE_M = 0.5\nCALM_M = 0.4  # an alert is over below this\n")), "README.md": swap(("tells\npeople when the two are too far apart.\n", "tells\npeople when the two have been too far apart for ten minutes.\n")), "notes.txt": "Ask Hana: is ten minutes later all right for the captains?\n", ".env": "DATABASE_URL=postgres://tidewatch:change-me@localhost/tidewatch\nMAIL_KEY=put-your-key-here\nALERT_SURGE_M=0.5\n"})
    r.tidy("2026-12-18 08:34")


WINTER = """# The winter map
land:
  low: "#e8e6dc"
  hills: "#c5c1b6"
  rock: "#a9a59c"
water:
  shallow: "#b9ced8"
  deep: "#7f9fb3"
  contours: [10, 30, 60]
roads:
  main: "#be5c3e"
  path: "#8a7f70"
labels:
  font: Ternhollow Sans
  weight: 500
"""


def atlas():
    from .isles import geojson

    r = Repo("skerrow-atlas", "ternhollow/ternhollow/skerrow-atlas.git")
    c = r.commit
    import json

    isles = json.dumps(geojson(), separators=(",", ":"), ensure_ascii=False) + "\n"
    c(MAYA, "2026-01-09 15:50", "An atlas, maybe", {"README.md": "# Skerrow Isles Atlas\n\nNine islands, one book.\n", ".gitignore": "build/\n"})
    c(MAYA, "2026-01-16 16:20", "Coasts, towns and ferries", {"data/isles.geojson": isles, "data/README.md": "# Data\n\n`isles.geojson` has the coasts at 1 : 200 000, the towns and the ferry lines.\n"})
    c(PRIYA, "2026-02-13 11:32", "Styles for summer", {"styles/summer.yaml": WINTER.replace("winter", "summer").replace("#e8e6dc", "#d5dcb0").replace("#c5c1b6", "#cdb384").replace("#b9ced8", "#c9e1e4").replace("#7f9fb3", "#9cc3d3")})
    c(JONAS, "2026-02-20 14:03", "Make the sheets with one command", {"Makefile": "SHEETS := averil brannoch sorrel kelda ternholm\n\nsheets: $(SHEETS:%=build/%.pdf)\n\nbuild/%.pdf: data/isles.geojson styles/*.yaml scripts/sheet.py\n\tpython3 scripts/sheet.py $* $@\n", "scripts/sheet.py": '"""One sheet of the atlas."""\n\nimport json\nimport sys\nfrom pathlib import Path\n\nSCALE = 200_000\n\n\ndef island(name):\n    data = json.loads(Path("data/isles.geojson").read_text())\n    for f in data["features"]:\n        if (f["properties"].get("name") or "").lower() == name:\n            return f\n    raise SystemExit(f"There is no island {name}")\n\n\ndef main():\n    name, out = sys.argv[1:]\n    shape = island(name)\n    print(f"{name}: {shape[\'properties\'][\'area_km2\']} km², 1 : {SCALE}, to {out}")\n\n\nif __name__ == "__main__":\n    main()\n'})
    c(MAYA, "2026-03-06 17:10", "The list of pages", {"pages.toml": '[book]\ntitle = "The Skerrow Isles"\npages = 96\nsize_mm = [240, 300]\n\n[[spread]]\npage = 12\nisland = "Averil"\n\n[[spread]]\npage = 28\nisland = "Brannoch"\n\n[[spread]]\npage = 44\nisland = "Sorrel"\n\n[[spread]]\npage = 58\nisland = "Kelda"\n'})
    c(PRIYA, "2026-04-10 13:45", "Our own letters on the map", {"styles/summer.yaml": swap(("weight: 500", "weight: 450"))})
    r.tag("proof-1", "Printed on the studio's own machine")
    c(PRIYA, "2026-09-25 10:12", "A first winter", {"styles/winter.yaml": WINTER})
    c(MAYA, "2026-10-14 17:25", "Texts for the island of Averil", {"texts/averil.md": "# Averil\n\nThe largest of the isles, and the only one with a roundabout.\n\nFrom the ferry you see Ben Averil first, 704 metres of it, and then the cranes of Port Averil, which are lower but more useful. Two\nthirds of all islanders live within sight of the harbour clock. It is four minutes slow, and everybody knows it.\n"})
    r.push("main", "--tags")
    r.branch("winter-colours")
    c(PRIYA, "2026-12-09 14:18", "Colder land, so that the roads stand out", {"styles/winter.yaml": swap(('low: "#e8e6dc"', 'low: "#e4e7e2"'), ('main: "#be5c3e"', 'main: "#a9553c"'))})
    c(PRIYA, "2026-12-11 09:50", "Names of summits", {"styles/winter.yaml": plus("summits:\n  size: 8\n  symbol: triangle\n")})
    c(TOMAS, "2026-12-14 20:31", "Seven birds", {"birds/README.md": "# Birds\n\n| No. | Bird | Page |\n|---:|---|---:|\n| 1 | Arctic tern | 9 |\n| 2 | Fulmar | 27 |\n| 3 | Oystercatcher | 34 |\n| 4 | Black guillemot | 43 |\n| 5 | Eider | 52 |\n| 6 | Great skua | 57 |\n| 7 | Gannet, disappointed | 66 |\n"})
    r.push("winter-colours")
    r.switch("main")
    c(MAYA, "2026-12-10 11:41", "Warmer paper for the winter map", {"styles/winter.yaml": swap(('low: "#e8e6dc"', 'low: "#efeadb"'), ('main: "#be5c3e"', 'main: "#c4552f"'))})
    c(MAYA, "2026-12-16 15:02", "Page 71 waits for the library", {"pages.toml": plus('\n[[spread]]\npage = 70\ntitle = "The parish map of 1894"\nwaiting_for = "Brannoch Library Trust, sheet 15"\n')})
    r.when = "2026-12-18 08:05"
    r.git("merge", "--no-ff", "winter-colours", ok=(0, 1))
    stamp(r.dir / "styles/winter.yaml", r.when)
    r.tidy(r.when)


SITE = """<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width">
  <title>Ternhollow, maps and what belongs to them</title>
  <link rel="stylesheet" href="assets/site.css">
  <link rel="icon" href="favicon.ico">
</head>
<body>
  <header>
    <img src="assets/logo.svg" alt="" width="56">
    <nav><a href="#work">Work</a> <a href="#about">About</a> <a href="#contact">Contact</a></nav>
  </header>
  <section class="hero">
    <h1>We draw maps of places that we have walked.</h1>
    <p>Three people in Port Averil, with boots by the door and a plotter that is older than one of us.</p>
  </section>
  <section id="work" class="cards">
    <article><img src="assets/isles.svg" alt="The Skerrow Isles"><h2>Skerrow Isles Atlas</h2><p>Nine islands in 96 pages. Next summer.</p></article>
    <article><img src="assets/coffee.jpg" alt="A cup on a map"><h2>Harbour chart</h2><p>2,140 soundings, on paper that floats.</p></article>
    <article><img src="assets/lighthouse.jpg" alt="The light at Kelda Point"><h2>Kelda Point</h2><p>A map of the night sky, to be read in the dark.</p></article>
  </section>
  <section id="about">
    <h2>About</h2>
    <p>Maya Halvorsen started Ternhollow in a kitchen. Jonas Adeyemi brought the computers, and Priya Raman the colours.</p>
  </section>
  <footer id="contact">14 Ropewalk Lane, Port Averil · <a href="mailto:hello@ternhollow.example">hello@ternhollow.example</a> · 555-0114</footer>
  <script src="assets/site.js"></script>
</body>
</html>
"""

SITE_CSS = """:root { --ink: #3a322a; --paper: #faf7ee; --tern: #26547c; --rust: #be5c3e }
* { box-sizing: border-box }
body { margin: 0 auto; max-width: 1080px; padding: 0 32px; background: var(--paper); color: var(--ink); font: 18px/1.6 "Avenir Next", system-ui, sans-serif }
header { display: flex; justify-content: space-between; align-items: center; padding: 28px 0 }
nav a { margin-left: 26px; color: var(--tern); text-decoration: none }
nav a:hover { text-decoration: underline }
.hero h1 { font: 400 60px/1.08 Baskerville, Georgia, serif; max-width: 13em; margin: 56px 0 18px }
.hero p { font-size: 21px; max-width: 32em }
.cards { display: grid; grid-template-columns: repeat(auto-fit, minmax(260px, 1fr)); gap: 28px; margin: 56px 0 }
.cards article { background: #fff; border-radius: 10px; overflow: hidden; box-shadow: 0 1px 3px #3a322a22 }
.cards img { width: 100%; height: 190px; object-fit: cover; display: block }
.cards h2 { font: 400 25px Baskerville, Georgia, serif; margin: 18px 20px 4px }
.cards p { margin: 0 20px 22px; font-size: 16px }
#about h2 { font: 400 34px Baskerville, Georgia, serif; margin-bottom: 0 }
footer { margin: 72px 0 40px; padding-top: 20px; border-top: 1px solid #ddd6c4; color: #8a8276; font-size: 15px }
"""


def site():
    import io

    from PIL import Image

    from .isles import svg
    from .photos import DUSK
    from .pictures import BIRD, badge, still
    from .places import Light

    def jpg(im):
        out = io.BytesIO()
        im.save(out, "JPEG", quality=86)
        return out.getvalue()

    r = Repo("ternhollow-site", "ternhollow/ternhollow/website.git")
    c = r.commit
    icon = io.BytesIO()
    badge(256).save(icon, "ICO", sizes=[(16, 16), (32, 32), (48, 48), (256, 256)])
    logo = f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><path fill="#26547c" d="{BIRD}"/></svg>\n'
    first = SITE.replace("Nine islands in 96 pages. Next summer.", "Nine islands. One day.").replace('    <article><img src="assets/lighthouse.jpg" alt="The light at Kelda Point"><h2>Kelda Point</h2><p>A map of the night sky, to be read in the dark.</p></article>\n', "").replace(", and Priya Raman the colours", "").replace("Three people", "Two people").replace("Jonas Adeyemi brought", "Jonas Adeyemi brought").replace('  <script src="assets/site.js"></script>\n', "")
    c(MAYA, "2024-03-02 16:40", "One page is enough", {"index.html": first.replace('  <link rel="stylesheet" href="assets/site.css">\n', ""), "README.md": "# ternhollow.example\n\nOne page. Open `index.html`.\n"})
    c(MAYA, "2024-03-02 18:12", "Our colours", {"index.html": first, "assets/site.css": SITE_CSS.replace("box-shadow: 0 1px 3px #3a322a22", "border: 1px solid #ddd6c4"), "assets/logo.svg": logo, "favicon.ico": icon.getvalue()})
    c(MAYA, "2024-06-21 12:25", "A map and a cup", {"assets/isles.svg": svg(900), "assets/coffee.jpg": jpg(still(900, 600, 1))})
    c(PRIYA, "2025-02-05 15:31", "Hello, I'm new", {"index.html": lambda t: t.replace("Two people", "Three people").replace("brought the computers.", "brought the computers, and Priya Raman the colours.")})
    c(PRIYA, "2025-02-06 10:44", "Softer cards", {"assets/site.css": SITE_CSS})
    c(MAYA, "2025-10-20 17:08", "Kelda Point", {"index.html": SITE.replace("Nine islands in 96 pages. Next summer.", "Nine islands. One day.").replace('  <script src="assets/site.js"></script>\n', ""), "assets/lighthouse.jpg": jpg(Image.fromarray(Light(seed=9, beam=1.0, cloud=0.45, **{**DUSK, "sun": (-0.5, 0.04)}).picture(900, 600)))})
    r.branch("journal")
    c(TOMAS, "2025-11-14 21:15", "First words for a journal", {"journal/reading-contours.md": "# Reading contours\n\nLines close together: bring a sandwich. Lines far apart: bring a friend.\n"})
    r.switch("main")
    c(JONAS, "2026-02-03 11:36", "Print the page without the menu", {"assets/print.css": "nav, footer { display: none }\nbody { max-width: none; font-size: 12pt }\n", "index.html": swap(('  <link rel="icon"', '  <link rel="stylesheet" href="assets/print.css" media="print">\n  <link rel="icon"'))})
    c(JONAS, "2026-08-13 14:50", "The water rises in the title", {"assets/site.js": '// The title of the page says how high the water is.\nconst title = document.title;\n\nasync function water() {\n  const answer = await fetch("https://api.tidewatch.example/v1/gauges/PAV/latest");\n  if (!answer.ok) return;\n  const { level_m } = await answer.json();\n  document.title = `${level_m.toFixed(1)} m · ${title}`;\n}\n\nwater().catch(() => {});\n', "index.html": swap(("</body>", '  <script src="assets/site.js"></script>\n</body>'))})
    c(MAYA, "2026-12-07 16:18", "The atlas has a date", {"index.html": swap(("Nine islands. One day.", "Nine islands in 96 pages. Next summer."))})
    r.push("main", "journal")
    r.tidy("2026-12-07 16:20")


def sans():
    r = Repo("ternhollow-sans", "ternhollow/ternhollow/ternhollow-sans.git")
    import json

    from .typeface import GLYPHS, build, saved

    c = r.commit
    drawn = lambda names: json.dumps({n: {"width": w, "lines": [[[round(x), round(y)] for x, y in (s[0] if isinstance(s, tuple) else s)] for s in lines]} for n, (w, lines) in GLYPHS.items() if n in names}, indent=1) + "\n"
    big = [k for k in GLYPHS if k.isupper()]
    small = [k for k in GLYPHS if k.isalpha()]
    c(PRIYA, "2026-01-23 16:44", "Capitals, for the names of islands", {"README.md": "# Ternhollow Sans\n\nLetters for names on maps. Each one is a line of a pen, so it can have any weight.\n", "sources/letters.json": drawn(big)})
    c(PRIYA, "2026-01-30 15:19", "Small letters, for everything else", {"sources/letters.json": drawn(small)})
    c(MAYA, "2026-02-06 13:07", "Turkish and Norwegian, or half of our friends can't write their names", {"README.md": plus("\nIt has the letters for Danish, English, French, German, Norwegian, Portuguese, Spanish and Turkish.\n")})
    c(PRIYA, "2026-02-27 10:58", "Figures, all of one width", {"sources/letters.json": drawn(list(GLYPHS))})
    r.branch("weights")
    c(PRIYA, "2026-03-20 17:26", "An axis for the weight, from 300 to 800", {"sources/axes.toml": '[[axis]]\ntag = "wght"\nname = "Weight"\nmin = 300\ndefault = 400\nmax = 800\n'})
    c(PRIYA, "2026-03-27 14:33", "Heavy letters stay inside their frame", {"sources/axes.toml": plus("\n[drawing]\nkeep_height = true\nround_ends = true\n")})
    r.switch("main")
    r.merge(PRIYA, "2026-04-03 11:11", "weights")
    regular = saved(build())
    c(PRIYA, "2026-04-09 12:12", "Version 1.2", {"fonts/TernhollowSans[wght].ttf": saved(build(variable=True)), "fonts/TernhollowSans-Regular.ttf": regular, "fonts/TernhollowSans-Regular.woff": saved(build(), "woff")})
    r.tag("v1.2", "On the winter map")
    r.push("main", "--tags")
    r.tidy("2026-04-09 12:15")


def harbour():
    """A repository of somebody else, so that the list has more than one owner."""
    r = Repo("harbour-data", "harbour-office/harbour-office/harbour-data.git")
    c = r.commit
    c(INGRID, "2025-06-02 09:20", "Berths and lights", {"README.md": "# Harbour data\n\nOpen data of the Port Averil Harbour Office. Take what you need and tell us what is wrong.\n", "berths.csv": "berth,length_m,depth_m,power\nA1,14,3.2,yes\nA2,14,3.2,yes\nA3,10,2.8,yes\nB1,22,4.6,yes\nB2,22,4.4,no\nV1,12,2.4,no\nV2,12,2.1,no\n", "lights.json": '[\n  {"name": "Breakwater", "rhythm": "Fl(1) 5s", "colour": "white", "height_m": 9},\n  {"name": "Customs Quay", "rhythm": "F", "colour": "red", "height_m": 4},\n  {"name": "Kelda Point", "rhythm": "Fl(3) 20s", "colour": "white", "height_m": 41}\n]\n'})
    c(INGRID, "2026-04-14 10:02", "The pontoon is shallower than we thought", {"berths.csv": swap(("V2,12,2.1,no", "V2,12,1.8,no"))})
    c(INGRID, "2026-09-30 15:40", "New rhythm of the breakwater light", {"lights.json": swap(("Fl(1) 5s", "Fl(2) 10s"))})
    r.push("main")
    r.tidy("2026-10-01 09:00")


def config():
    """Pushing and pulling work without a network: the addresses lead to folders in here."""
    p = place(".gitconfig")
    lines = [f"[user]\n\tname = {MAYA}\n\temail = {MAIL[MAYA]}\n[init]\n\tdefaultBranch = main\n[pull]\n\trebase = false\n"]
    for host in ("ternhollow", "harbour-office"):
        lines.append(f'[url "{core.ROOT / SERVER / host}/"]\n\tinsteadOf = https://git.{host}.example/\n')
    p.write_text("".join(lines))
    stamp(p, "2024-01-15 09:00")


def all_repos():
    tidewatch()
    atlas()
    site()
    sans()
    harbour()
    config()
