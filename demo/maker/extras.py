"""The settings of AB+ for Maya, and small files of kinds that nothing else has."""

import os
import shutil
import struct
import tempfile
from datetime import timezone
from pathlib import Path

import numpy as np

from . import core
from .core import DT, MAC, T, place, put, rng, run, stamp

SETTINGS = "Library/Application Support/AB+/settings.txt" if MAC else ".config/abplus/settings.txt"

FAVORITES = ["Projects/tidewatch", "Projects/skerrow-atlas", "Documents/Studio/Invoices", "Pictures", "Projects/tidewatch-logs/tidewatch-api.log"]
RECENT = [
    "Desktop/This week.md", "Documents/Studio/Contracts/Skerrow Ferries, agreement {{2027-01-01|%Y}}.pdf", "Projects/skerrow-atlas/styles/winter.yaml", "Projects/tidewatch-logs/tidewatch-api.log",
    "Documents/Studio/Reports/Storm of {{2026-12-05|%-d %B %Y}}.pdf", "Documents/Studio/Finance/Budget {{2027-01-01|%Y}}.xlsx", "Projects/tide-analysis/data/readings.csv", "Documents/Studio/Talks/The Skerrow Isles Atlas.pptx",
    "Projects/tide-analysis/Storm of {{2026-12-05|%-d %B}}.ipynb", "Desktop/receipt.jpg", "Movies/The Long Way to Kelda/The Long Way to Kelda.mkv", "Documents/Studio/Projects/Atlas/Skerrow Isles, night.png",
    "Projects/models/Kelda Point lighthouse.glb", "Documents/Studio/Brand/Ternhollow Sans/TernhollowSans[wght].ttf",
]


def settings():
    """Read by `open.sh` through ABP_SETTINGS. Updates and the menu bar are off, so that nothing of the real Mac shows."""
    full = lambda p: str(core.ROOT / T(p))
    lines = ["theme=light", "hidden=false", "panel=true", "panel_width=270", "reopen=true", "menu_bar=false", "updates=false", f"root={core.ROOT}"]
    put(SETTINGS, "\n".join(lines + [f"favorite={full(f)}" for f in FAVORITES]) + "\n", "2026-12-18 08:45")
    put(str(Path(SETTINGS).with_name("session.txt")), "".join(f"recent {full(f)}\n" for f in RECENT), "2026-12-18 08:45")


COLOURED = """\x1b[1;36m==>\x1b[0m tidewatch v2.3.1
{{2026-11-12|%Y-%m-%d}}T02:53:58Z \x1b[34mINFO\x1b[0m  checking out 2d0b147
{{2026-11-12|%Y-%m-%d}}T02:54:03Z \x1b[34mINFO\x1b[0m  installing 14 packages
{{2026-11-12|%Y-%m-%d}}T02:54:21Z \x1b[34mINFO\x1b[0m  running 23 tests
{{2026-11-12|%Y-%m-%d}}T02:54:22Z \x1b[32mPASS\x1b[0m  test_harmonic.py \x1b[2m(2)\x1b[0m
{{2026-11-12|%Y-%m-%d}}T02:54:22Z \x1b[32mPASS\x1b[0m  test_alerts.py \x1b[2m(3)\x1b[0m
{{2026-11-12|%Y-%m-%d}}T02:54:23Z \x1b[32mPASS\x1b[0m  test_ferries.py \x1b[2m(1)\x1b[0m
{{2026-11-12|%Y-%m-%d}}T02:54:25Z \x1b[32mPASS\x1b[0m  test_ingest.py::\x1b[1mtest_tomorrow_is_refused\x1b[0m
{{2026-11-12|%Y-%m-%d}}T02:54:26Z \x1b[33mWARN\x1b[0m  test_api.py took 1.2 s, which is slow
{{2026-11-12|%Y-%m-%d}}T02:54:27Z \x1b[32m23 passed\x1b[0m in 5.61 s
{{2026-11-12|%Y-%m-%d}}T02:55:10Z \x1b[34mINFO\x1b[0m  built tidewatch-2.3.1-py3-none-any.whl
{{2026-11-12|%Y-%m-%d}}T02:55:31Z \x1b[33mWARN\x1b[0m  tide-1 is busy, waiting for 214 requests
{{2026-11-12|%Y-%m-%d}}T02:56:44Z \x1b[31mERROR\x1b[0m tide-1 did not stop in time, stopping it now
{{2026-11-12|%Y-%m-%d}}T02:56:52Z \x1b[34mINFO\x1b[0m  tide-1 runs v2.3.1
{{2026-11-12|%Y-%m-%d}}T02:57:02Z \x1b[34mINFO\x1b[0m  tide-2 runs v2.3.1
{{2026-11-12|%Y-%m-%d}}T02:57:03Z \x1b[1;32mDONE\x1b[0m  good night
"""

TOOL = """/* tidecalc: how high is the tide in Port Averil, some hours from now? */
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

int main(int count, char **words) {
    double hours = (double)(time(NULL) - 1704067200) / 3600 + (count > 1 ? atof(words[1]) : 0);
    double moon = 1.42 * cos(2 * 3.14159265 * hours / 12.4206012 - 0.3);
    double sun = 0.48 * cos(2 * 3.14159265 * hours / 12.0 - 1.1);
    printf("%.2f m\\n", 2.6 + moon + sun);
    return 0;
}
"""


def small():
    put("Projects/tidewatch-logs/release/release-2.3.1.log", COLOURED, "2026-11-12 02:57")
    put("Projects/tide-analysis/.vscode/settings.json", '{\n  // The data is large, so don\'t look into it\n  "files.watcherExclude": { "**/data/**": true },\n  "python.analysis.typeCheckingMode": "basic", // one day "strict"\n  "editor.rulers": [120],\n}\n', "2026-10-30 09:12")
    put("Projects/tide-analysis/README.md", "# Tide analysis\n\n| File | |\n|---|---|\n| `data/readings.csv` | Four gauges, every ten minutes, for a year. About 210,000 rows |\n| `data/readings.parquet` | The same, smaller and faster |\n| `data/tidewatch.sqlite` | Gauges, days, alerts, high waters |\n| `Storm of {{2026-12-05|%-d %B}}.ipynb` | What the report is made from |\n\nRows with the quality `clock` are from the night of {{2026-11-12|%-d %B}}. Leave them out.\n", "2026-12-14 17:40")
    # What the gauge itself keeps: a head, and then a reading in ten bytes.
    r = rng("gauge memory")
    start = int(DT("2025-09-20 09:40").replace(tzinfo=timezone.utc).timestamp())
    body = b"".join(struct.pack("<IhhH", start + 600 * i, int(2200 + 1180 * np.sin(i / 11.86)), int(112 + r.integers(-3, 4)), 12880 - i // 4) for i in range(4096))
    put("Projects/tide-analysis/data/raw/KEL-0001.bin", b"TIDE\x01\x04\x02\x00" + b"KEL\x00" + b"fw 1.4.2".ljust(20, b"\x00") + body, "2025-10-18 12:30")
    source = put("Projects/tide-analysis/tools/tidecalc.c", TOOL, "2025-03-02 15:10")
    cc = shutil.which("cc")
    if cc:
        with tempfile.TemporaryDirectory() as t:
            shutil.copy(source, Path(t) / "tidecalc.c")
            run(cc, "-O2", "-o", "tidecalc", "tidecalc.c", "-lm", cwd=t)
            p = place("Projects/tide-analysis/tools/tidecalc")
            shutil.copy(Path(t) / "tidecalc", p)
            p.chmod(0o755)
        stamp(p, "2025-03-02 15:12")
    link = place("Desktop/Atlas")
    link.unlink(missing_ok=True)
    link.symlink_to("../Documents/Studio/Projects/Atlas")


def folders():
    """Folders are as old as the newest thing in them."""
    for p in sorted(core.ROOT.rglob("*"), key=lambda p: -len(p.parts)):
        if p.is_dir() and not p.is_symlink() and ".git" not in p.parts and core.ROOT / ".local" not in p.parents:
            newest = max((c.lstat().st_mtime for c in p.iterdir() if not c.name.startswith(".")), default=DT("2024-02-01 10:00").timestamp())
            os.utime(p, (newest, newest))
