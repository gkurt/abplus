"""ZIP files and the like with the dates of the story, and the old container of Microsoft Office."""

import io
import struct
import zipfile

from .core import DT, hour


def when_of(when):
    return DT(when if " " in when else when + " " + hour(when)).timetuple()[:6]


def pack(files, when, stored=()):
    """A ZIP file of names and bytes (or text), in their order."""
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as z:
        for name, data in files:
            info = zipfile.ZipInfo(name, when_of(when))
            info.compress_type = zipfile.ZIP_STORED if name in stored or name.endswith((".jpg", ".png")) else zipfile.ZIP_DEFLATED
            info.external_attr = (0o755 << 16 | 0x10) if name.endswith("/") else 0o644 << 16
            info.create_system = 3
            z.writestr(info, data)
    return out.getvalue()


def repack(data, when, change=lambda name, data: data):
    """The same ZIP file with other dates, and with parts changed or (None) left out."""
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        parts = [(n, change(n, z.read(n))) for n in z.namelist()]
    return pack([(n, d) for n, d in parts if d is not None], when)


def ole(streams):
    """A compound file. Streams are made at least 4096 bytes long, so that none needs the small sectors."""
    size, chunks, starts, at = 512, [], [], 0
    for _, data in streams:
        data = data.ljust(4096, b"\0")
        data += b"\0" * (-len(data) % size)
        starts.append((at, len(data)))
        chunks.append(data)
        at += len(data) // size
    entries = [("Root Entry", 5, 0xFFFFFFFF, 1, 0xFFFFFFFE, 0)]
    order = sorted(range(len(streams)), key=lambda i: (len(streams[i][0]), streams[i][0].upper()))
    # The names as a list that leans to the right is a tree, too.
    right = {order[k]: (order[k + 1] + 1 if k + 1 < len(order) else 0xFFFFFFFF) for k in range(len(order))}
    entries[0] = ("Root Entry", 5, 0xFFFFFFFF, order[0] + 1, 0xFFFFFFFE, 0)
    entries += [(n, 2, right[i], 0xFFFFFFFF, starts[i][0], starts[i][1]) for i, (n, _) in enumerate(streams)]
    while len(entries) % 4:
        entries.append(("", 0, 0xFFFFFFFF, 0xFFFFFFFF, 0, 0))
    folder = b""
    for name, kind, nxt, child, start, length in entries:
        raw = name.encode("utf-16-le") + b"\0\0" if name else b""
        folder += raw.ljust(64, b"\0") + struct.pack("<HBBIII", len(raw), kind, 1, 0xFFFFFFFF, nxt, child) + b"\0" * 36 + struct.pack("<IQ", start, length)
    folder_at, folder_n = at, len(folder) // size
    at += folder_n
    fats = 1
    while fats * 128 < at + fats:
        fats += 1
    fat = []
    for start, length in starts:
        n = length // size
        fat += [start + i + 1 for i in range(n - 1)] + [0xFFFFFFFE]
    fat += [folder_at + i + 1 for i in range(folder_n - 1)] + [0xFFFFFFFE] + [0xFFFFFFFD] * fats
    fat += [0xFFFFFFFF] * (fats * 128 - len(fat))
    head = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1" + b"\0" * 16 + struct.pack("<HHHHH", 0x3E, 3, 0xFFFE, 9, 6) + b"\0" * 6
    head += struct.pack("<IIIIIIIII", 0, fats, folder_at, 0, 4096, 0xFFFFFFFE, 0, 0xFFFFFFFE, 0)
    head += struct.pack("<109I", *([at + i for i in range(fats)] + [0xFFFFFFFF] * (109 - fats)))
    return head + b"".join(chunks) + folder + struct.pack(f"<{len(fat)}I", *fat)


def ppt(slides):
    """Slides for PowerPoint 97, with boxes of text: (x, y, wide, high, size, colour, bold, text) in points, or a filled box without text."""

    def rec(kind, data=b"", inst=0, box=False):
        return struct.pack("<HHI", inst << 4 | (15 if box else 0), kind, len(data)) + data

    def frame(number, x, y, w, h, size, colour, bold, text, fill):
        place = rec(0xF010, struct.pack("<4h", *(int(v * 8) for v in (y, x, x + w, y + h))))
        props = [(447, 0x00100010 if fill else 0x00100000), (511, 0x00080000)] + ([(385, fill)] if fill else [])
        look = struct.pack("<HHI", len(props) << 4 | 3, 0xF00B, len(props) * 6) + b"".join(struct.pack("<HI", *p) for p in sorted(props))
        words = b""
        if text:
            raw = text.replace("\n", "\r").encode("utf-16-le")
            n = len(raw) // 2 + 1
            style = struct.pack("<IHI", n, 0, 0) + struct.pack("<IIHHI", n, 0x60001, int(bold), size, 0xFE000000 | colour)
            words = rec(0xF00D, rec(0xF9F, struct.pack("<I", 4)) + rec(0xFA0, raw) + rec(0xFA1, style), box=True)
        return rec(0xF004, struct.pack("<HHIII", (202 if text else 1) << 4 | 2, 0xF00A, 8, number, 0xA00) + look + place + words, box=True)

    parts = []
    for i, boxes in enumerate(slides):
        base = 1024 * (i + 1)
        group = rec(0xF004, struct.pack("<HHI", 1, 0xF009, 16) + b"\0" * 16 + struct.pack("<HHIII", 2, 0xF00A, 8, base, 5), box=True)
        shapes = group + b"".join(frame(base + 1 + k, *b) for k, b in enumerate(boxes))
        art = rec(0xF002, struct.pack("<HHIII", (i + 1) << 4, 0xF008, 8, len(boxes) + 1, base + len(boxes)) + rec(0xF003, shapes, box=True), box=True)
        parts.append(rec(0x3EE, rec(0x3EF, struct.pack("<I8sIIHH", 0, b"\0" * 8, 0, 0, 0, 0), 2) + rec(0x40C, art, box=True), box=True))
    listed = b"".join(rec(0x3F3, struct.pack("<IIiII", i + 2, 0, 0, 256 + i, 0)) for i in range(len(slides)))
    doc = rec(0x3E8, rec(0x3E9, struct.pack("<iiiiiIIHHBBBB", 5760, 4320, 4320, 5760, 5, 10, 0, 1, 0, 0, 0, 0, 1), 1) + rec(0xFF0, listed, 0, True) + rec(0x3EA), box=True)
    stream, places = b"", []
    for part in [doc, *parts]:
        places.append(len(stream))
        stream += part
    list_at = len(stream)
    stream += rec(0x1772, struct.pack("<I", len(places) << 20 | 1) + struct.pack(f"<{len(places)}I", *places))
    edit_at = len(stream)
    stream += rec(0xFF5, struct.pack("<IHBBIIIIHH", 256, 0, 0, 3, 0, list_at, 1, len(places) + 1, 1, 0))
    user = rec(0xFF6, struct.pack("<IIIHHBBH", 20, 0xE391C05F, edit_at, 4, 0x3F4, 3, 0, 0) + b"Maya" + struct.pack("<I", 8))
    return ole([("Current User", user), ("PowerPoint Document", stream)])
