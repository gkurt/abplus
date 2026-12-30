#!/usr/bin/env python3
"""Draws app.svg for Linux and Windows into built/: a PNG for each size, app.ico, and app.res, which build.rs links into abp.exe.
Needs rsvg-convert (`brew install librsvg`)."""
import struct
import subprocess
from pathlib import Path

HERE = Path(__file__).parent
BUILT = HERE / "built"
SIZES = [16, 24, 32, 48, 64, 128, 256, 512]
IN_WINDOWS = [16, 24, 32, 48, 64, 256]
ICON, GROUP = 3, 14


def png(side):
    out = BUILT / f"{side}.png"
    subprocess.run(["rsvg-convert", "-w", str(side), "-h", str(side), HERE / "app.svg", "-o", out], check=True)
    return out.read_bytes()


def resource(kind, name, data):
    head = struct.pack("<HHHHIHHII", 0xFFFF, kind, 0xFFFF, name, 0, 0x1030, 0x409, 0, 0)
    return struct.pack("<II", len(data), len(head) + 8) + head + data + b"\0" * (-len(data) % 4)


drawn = {side: png(side) for side in SIZES}
heads = [struct.pack("<BBBBHHI", s % 256, s % 256, 0, 0, 1, 32, len(drawn[s])) for s in IN_WINDOWS]
count = struct.pack("<HHH", 0, 1, len(heads))

ico, at = count, len(count) + 16 * len(heads)
for head, side in zip(heads, IN_WINDOWS):
    ico += head + struct.pack("<I", at)
    at += len(drawn[side])
(BUILT / "app.ico").write_bytes(ico + b"".join(drawn[s] for s in IN_WINDOWS))

res = struct.pack("<IIHHHHIHHII", 0, 32, 0xFFFF, 0, 0xFFFF, 0, 0, 0, 0, 0, 0)
for i, side in enumerate(IN_WINDOWS):
    res += resource(ICON, i + 1, drawn[side])
res += resource(GROUP, 1, count + b"".join(h + struct.pack("<H", i + 1) for i, h in enumerate(heads)))
(BUILT / "app.res").write_bytes(res)
