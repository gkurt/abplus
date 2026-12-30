"""Appends lines to the log, as the service would. The clock goes on from the last line."""

import argparse
import os
import time
from datetime import datetime, timedelta

import numpy as np

from .tides import TRACE, log_line, request

NAME = "Projects/tidewatch-logs/tidewatch-api.log"


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--rate", type=float, default=6)
    a.add_argument("--trouble", action="store_true")
    a.add_argument("folder", nargs="?", default=os.environ.get("ABP_DEMO_DEFAULT"))
    a = a.parse_args()
    path = os.path.join(a.folder, NAME)
    with open(path, "rb") as f:
        f.seek(-min(os.path.getsize(path), 4096), 2)
        last = f.read().splitlines()[-1].decode()
    t = datetime.fromisoformat(last[:23])
    r = np.random.default_rng()
    print(f"{path} grows by {a.rate:g} lines a second. Ctrl-C stops it.")
    began, n = time.monotonic(), 0
    with open(path, "a") as f:
        while True:
            wait = float(r.exponential(1 / a.rate))
            time.sleep(wait)
            t += timedelta(seconds=wait)
            n += 1
            bad = a.trouble and 4 < (time.monotonic() - began) % 24 < 14
            if bad and r.random() < 0.6:
                f.write(log_line(t, "ERROR", "http", request(r, t, 500, "/v1/gauges/KEL/latest")) + (TRACE if r.random() < 0.2 else ""))
            elif r.random() < 0.04:
                f.write(log_line(t, "WARN", "ingest", f"gauge=KEL is late by {int(r.integers(61, 200))} s, trying again"))
            else:
                f.write(log_line(t, "INFO", "http", request(r, t)))
            f.flush()


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        print()
