#!/usr/bin/env python3
"""Prints the licences of everything that is in the program for a system: release/licences.py aarch64-unknown-linux-gnu"""
import json
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
NAMES = ("license", "licence", "copying", "notice", "ofl.")


def texts(folder, top):
    """The licence files of a crate, or those around it in its repository."""
    named = lambda p: p.is_file() and p.suffix != ".rs" and any(n in p.name.lower() for n in NAMES)
    # Fonts and other people's code have theirs deeper in the crate.
    found = {p for p in folder.rglob("*") if named(p)}
    while folder not in (top, folder.parent) and not any(p.parent == folder for p in found):
        folder = folder.parent
        found |= {p for p in folder.iterdir() if named(p)}
    return sorted(found)


meta = json.loads(
    subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", sys.argv[1]], cwd=HERE, check=True, stdout=subprocess.PIPE
    ).stdout
)
crates = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
used, todo = set(), [meta["resolve"]["root"]]
while todo:
    crate = todo.pop()
    if crate in used:
        continue
    used.add(crate)
    # What only builds or tests is not in the program.
    todo += [d["pkg"] for d in nodes[crate]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
used.discard(meta["resolve"]["root"])

by_text = {}
for crate in sorted((crates[i] for i in used), key=lambda c: c["name"]):
    folder = Path(crate["manifest_path"]).parent
    # A crate from Git can be deep in its repository.
    top = folder if (crate["source"] or "").startswith("registry") else Path(folder.anchor)
    name = f"{crate['name']} {crate['version']} ({crate['license'] or 'see below'})"
    said = "\n\n".join(p.read_text(errors="replace").strip() for p in texts(folder, top))
    by_text.setdefault(said or "Its licence is named above.", []).append(name)

own = {
    "The icons of files and folders, from Pierre": HERE / "icon/PIERRE-LICENSE.md",
    "The page of the picture editor": HERE / "src/draw/page/LICENSES.txt",
    "The page of the editor for formatted text": HERE / "src/rich/page/LICENSES.txt",
}
for name, path in own.items():
    by_text.setdefault(path.read_text().strip(), []).append(name)

print("AB+ is under the MIT licence:\n")
print((HERE / "LICENSE").read_text().strip())
for said, names in by_text.items():
    print("\n\n" + "=" * 80 + "\n" + "\n".join(names) + "\n" + "=" * 80 + "\n\n" + said)
