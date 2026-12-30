"""Writes the whole home folder, with several processes."""

import os
import sys
import tempfile
import time
import traceback
import warnings
from concurrent.futures import ProcessPoolExecutor, as_completed

warnings.filterwarnings("ignore")


def job(module, name, *args):
    import importlib

    warnings.filterwarnings("ignore")
    getattr(importlib.import_module("maker." + module), name)(*args)
    return f"{module}.{name}"


def tides_and_reports():
    from . import library, pdfs, tides

    all_, start = tides.tables()
    pdfs.report(all_, start)
    library.notebooks(all_, start)


def work(folder, films):
    """What can be done at once: larger pieces first, so that no long one is left for the end."""
    from . import music, photos

    jobs = [("build", "tides_and_reports"), ("tides", "logs"), ("pictures", "maps"), ("pictures", "coffee"), ("photos", "panorama"), ("office", "all_office"), ("repos", "all_repos"), ("models", "all_models")]
    jobs += [("photos", "make_photo", i) for i in range(len(photos.PHOTOS))]
    jobs += [("music", "make_song", i) for i in range(len(music.SONGS))]
    jobs += [("pictures", n) for n in ("tide_gif", "covers", "receipt", "screenshot", "brand")] + [("music", "recordings"), ("notes", "notes"), ("library", "book"), ("library", "web"), ("typeface", "all_fonts"), ("extras", "small")]
    jobs += [("pdfs", n) for n in ("all_invoices", "contract", "form", "scan", "ticket")]
    if films:
        from .films import frames_needed

        frames = frames_needed(folder)
        jobs += [("films", "some_frames", frames[i : i + 24]) for i in range(0, len(frames), 24)]
    return jobs


def main():
    from . import core

    began = time.time()
    root = core.ROOT
    films = bool(core.FFMPEG) and os.environ.get("ABP_DEMO_FILMS", "1") == "1"
    if not core.FFMPEG:
        print("There is no ffmpeg, so the films are left out and the music is only in WAV files.")
    failed = []
    with tempfile.TemporaryDirectory(prefix="abp-demo-") as t, ProcessPoolExecutor(int(os.environ.get("ABP_DEMO_JOBS", "4"))) as pool:

        def together(jobs):
            waiting = {pool.submit(job, *j): j for j in jobs}
            for n, f in enumerate(as_completed(waiting), 1):
                if f.exception():
                    failed.append(waiting[f])
                    print()
                    traceback.print_exception(f.exception())
                print(f"\r{n} of {len(waiting)}, {time.time() - began:.0f} s ", end="", flush=True)
            print()

        together(work(t, films))
        # These take files that the others have made.
        together([("library", "mails"), ("library", "archives")] + ([("films", "encode", t)] if films else []))
    if failed:
        sys.exit("These failed: " + ", ".join(str(j[:2]) for j in failed))
    from . import extras, library

    library.downloaded()
    extras.settings()
    extras.folders()
    size = sum(p.lstat().st_size for p in root.rglob("*") if p.is_file())
    count = sum(1 for p in root.rglob("*") if p.is_file())
    print(f"{root}: {count} files, {size / 1e6:.0f} MB, in {time.time() - began:.0f} seconds")

