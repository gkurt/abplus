"""Where files go, and the calendar of the story.

The story is written with fixed dates that end on STORY_END. `--today` moves all of them by whole weeks, so that weekdays still fit.
Text says a date as {{2026-11-12}} or {{2026-11-12|%-d %B %Y}}, also in the names of files.
"""

import json
import os
import re
import subprocess
import sys
from datetime import date, datetime, timedelta, timezone
from pathlib import Path

import numpy as np

STORY_END = date(2026, 12, 18)
ROOT = Path(os.environ.get("ABP_DEMO_ROOT", "/nonexistent"))
SHIFT = timedelta(days=int(os.environ.get("ABP_DEMO_SHIFT", "0")))
FFMPEG = os.environ.get("ABP_DEMO_FFMPEG", "")
MAC = sys.platform == "darwin"

TOKEN = re.compile(r"\{\{(\d{4}-\d\d-\d\d(?: \d\d:\d\d(?::\d\d)?)?)(?:\|([^}]*))?\}\}")


def D(text):
    return date.fromisoformat(text) + SHIFT


def DT(text):
    return datetime.fromisoformat(text) + SHIFT


def T(text):
    def one(m):
        when = DT(m[1])
        return when.strftime(m[2]) if m[2] else (when.strftime("%Y-%m-%d %H:%M") if ":" in m[1] else when.strftime("%Y-%m-%d"))

    return TOKEN.sub(one, text)


def place(path):
    p = ROOT / T(str(path))
    p.parent.mkdir(parents=True, exist_ok=True)
    return p


def stamp(path, when):
    """The time of the last change. macOS takes an earlier one as the time of making, too."""
    if isinstance(when, str):
        when = DT(when if " " in when else when + " " + hour(str(path)))
    t = when.timestamp()
    os.utime(path, (t, t), follow_symlinks=False)


def hour(name):
    n = sum(name.encode()) * 7919
    return f"{8 + n % 11:02}:{n // 11 % 60:02}:{n // 660 % 60:02}"


def put(path, data, when):
    """Writes a file: text (with its dates filled in), bytes, or something for JSON."""
    p = place(path)
    if isinstance(data, (dict, list)):
        data = json.dumps(data, indent=2, ensure_ascii=False) + "\n"
    p.write_bytes(T(data).encode() if isinstance(data, str) else data)
    stamp(p, when)
    return p


def rng(name):
    return np.random.default_rng(list(name.encode()))


def money(x):
    return f"€{x:,.2f}"


def run(*args, **more):
    done = subprocess.run([str(a) for a in args], capture_output=True, **more)
    if done.returncode:
        raise RuntimeError(f"{args[0]}: {done.stderr.decode(errors='replace')[-1500:]}")
    return done.stdout


def ffmpeg(*args, **more):
    return run(FFMPEG, "-y", "-hide_banner", "-loglevel", "error", *args, **more)


def utc(when):
    return when.replace(tzinfo=timezone.utc)
