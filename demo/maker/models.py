"""3D models: the island as a relief, the lighthouse, and parts that are printed."""

import json
import math
import struct
import tempfile
from pathlib import Path

import numpy as np

from .core import MAC, T, place, put, run, stamp
from .packs import pack

M = "Projects/models/"
F = np.float32


def island(n=260):
    """Kelda, cut out of the heights, twice as steep as it is. Millimetres, 160 wide."""
    from .isles import HIGH, WIDE, heights, relief

    h = heights(2600)
    rows, cols = h.shape
    box = (slice(int(18.8 / HIGH * rows), int(31.4 / HIGH * rows)), slice(int(51.4 / WIDE * cols), int(64.2 / WIDE * cols)))
    part = h[box]
    colour = relief(2600)[0][box]
    i = np.linspace(0, part.shape[0] - 1, n).astype(int)
    j = np.linspace(0, part.shape[1] - 1, n).astype(int)
    z = np.where(part > 0, part * 0.075, part * 0.035)[np.ix_(i, j)]
    c = colour[np.ix_(i, j)].astype(F) / 255
    x, y = np.meshgrid(np.linspace(-80, 80, n), np.linspace(80, -80, n))
    top = np.stack([x, y, z + 6], -1).reshape(-1, 3)
    a = (np.arange(n - 1)[:, None] * n + np.arange(n - 1)[None, :]).ravel()
    faces = np.concatenate([np.stack([a, a + n, a + 1], 1), np.stack([a + 1, a + n, a + n + 1], 1)])
    # Walls and a floor, so that it can stand on a table and be printed.
    edge = np.concatenate([np.arange(n), np.arange(1, n) * n + n - 1, (n - 1) * n + np.arange(n - 2, -1, -1), np.arange(n - 2, 0, -1) * n])
    m = len(edge)
    low = top[edge].copy()
    low[:, 2] = 0
    at = len(top)
    k = np.arange(m)
    nxt = (k + 1) % m
    walls = np.concatenate([np.stack([edge[k], edge[nxt], at + k], 1), np.stack([edge[nxt], at + nxt, at + k], 1)])
    centre = at + m
    floor = np.stack([at + k, at + nxt, np.full(m, centre)], 1)
    points = np.concatenate([top, low, [[0, 0, 0]]]).astype(F)
    paint = np.concatenate([c.reshape(-1, 3), np.full((m + 1, 3), 0.86)]).astype(F)
    return points, np.concatenate([faces, walls, floor]).astype(np.uint32), paint


def lathe(profile, sides=48):
    """A shape that is round, from its radius at each height."""
    pts, faces = [], []
    for r, z in profile:
        pts += [(r * math.cos(2 * math.pi * i / sides), r * math.sin(2 * math.pi * i / sides), z) for i in range(sides)]
    for k in range(len(profile) - 1):
        for i in range(sides):
            a, b = k * sides + i, k * sides + (i + 1) % sides
            faces += [(a, b, a + sides), (b, b + sides, a + sides)]
    return np.array(pts, F), np.array(faces, np.uint32)


def block(x0, y0, z0, x1, y1, z1):
    p = np.array([(x, y, z) for z in (z0, z1) for y in (y0, y1) for x in (x0, x1)], F)
    f = [(0, 2, 1), (1, 2, 3), (4, 5, 6), (5, 7, 6), (0, 1, 4), (1, 5, 4), (2, 6, 3), (3, 6, 7), (0, 4, 2), (2, 4, 6), (1, 3, 5), (3, 7, 5)]
    return p, np.array(f, np.uint32)


def lighthouse():
    """Parts with a name and a colour, in metres, z up."""
    parts = []
    tower = lambda z: 3.3 - 1.25 * (z / 19) ** 0.8
    for i in range(5):
        a, b = 1 + i * 3.6, 1 + (i + 1) * 3.6
        parts.append((f"tower {i + 1}", ("b5342a", "f3eee2")[i % 2], *lathe([(tower(a + (b - a) * t / 4), a + (b - a) * t / 4) for t in range(5)])))
    parts.append(("base", "8d877c", *lathe([(0, 0), (4.6, 0), (4.6, 0.6), (3.9, 1.0), (0, 1.0)])))
    parts.append(("gallery", "3a3a3e", *lathe([(0, 19), (2.9, 19), (2.9, 19.35), (0, 19.35)])))
    parts.append(("lamp", "ffd98a", *lathe([(0, 19.4), (0.7, 19.4), (0.95, 20.4), (0.7, 21.5), (0, 21.5)], 24)))
    parts.append(("roof", "b5342a", *lathe([(0, 21.9), (1.9, 21.9), (1.2, 22.9), (0.25, 23.5), (0.12, 24.6), (0, 24.6)])))
    for i in range(12):
        a = i * math.pi / 6
        x, y = 2.75 * math.cos(a), 2.75 * math.sin(a)
        parts.append((f"rail {i + 1}", "3a3a3e", *block(x - 0.04, y - 0.04, 19.35, x + 0.04, y + 0.04, 20.4)))
        x, y = 1.45 * math.cos(a), 1.45 * math.sin(a)
        parts.append((f"bar {i + 1}", "3a3a3e", *block(x - 0.05, y - 0.05, 19.35, x + 0.05, y + 0.05, 21.9)))
    parts.append(("hand rail", "3a3a3e", *lathe([(2.70, 20.36), (2.82, 20.36), (2.82, 20.46), (2.70, 20.46), (2.70, 20.36)])))
    parts.append(("door", "26547c", *block(-0.55, -3.62, 1.0, 0.55, -3.0, 3.1)))
    for i, z in enumerate((6.5, 10.5, 14.5)):
        parts.append((f"window {i + 1}", "26364a", *block(-0.3, -tower(z) - 0.08, z, 0.3, -tower(z) + 0.4, z + 0.9)))
    parts.append(("house", "f3eee2", *block(4.2, -2.6, 0, 11.2, 2.6, 3.2)))
    p = np.array([(4, -3, 3.2), (11.4, -3, 3.2), (11.4, 3, 3.2), (4, 3, 3.2), (4, 0, 5.4), (11.4, 0, 5.4)], F)
    parts.append(("house roof", "6b4a40", p, np.array([(0, 1, 5), (0, 5, 4), (2, 3, 4), (2, 4, 5), (3, 0, 4), (1, 2, 5), (0, 3, 2), (0, 2, 1)], np.uint32)))
    parts.append(("rock", "5b5650", *rock()))
    return parts


def rock():
    from .scene import Noise

    n, sides = Noise(9), 72
    pts, faces, rings = [], [], 16
    for k in range(rings):
        t = k / (rings - 1)
        for i in range(sides):
            a = 2 * math.pi * i / sides
            r = 6 + 14 * t
            x, y = r * math.cos(a) + 3, r * math.sin(a) * 0.78
            rough = float(n.fbm(np.array([x / 6.0]), np.array([y / 6.0]), 5, 0.6)[0])
            pts.append((x * (1 + 0.16 * rough), y * (1 + 0.16 * rough), -0.05 - 5.5 * t**1.6 + rough * 2.2 * min(t * 3, 1)))
    for k in range(rings - 1):
        for i in range(sides):
            a, b = k * sides + i, k * sides + (i + 1) % sides
            faces += [(a, a + sides, b), (b, a + sides, b + sides)]
    pts.append((3, 0, -0.05))
    faces += [(len(pts) - 1, i, (i + 1) % sides) for i in range(sides)]
    return np.array(pts, F), np.array(faces, np.uint32)


def sharp(p, f):
    """Each face with corners and a normal of its own, for things with edges."""
    q = p[f]
    n = np.cross(q[:, 1] - q[:, 0], q[:, 2] - q[:, 0])
    n /= np.maximum(np.linalg.norm(n, axis=1, keepdims=True), 1e-9)
    return q.reshape(-1, 3), np.repeat(n, 3, 0)


def soft(p, f):
    n = np.zeros_like(p)
    q = p[f]
    c = np.cross(q[:, 1] - q[:, 0], q[:, 2] - q[:, 0])
    for i in range(3):
        np.add.at(n, f[:, i], c)
    return n / np.maximum(np.linalg.norm(n, axis=1, keepdims=True), 1e-9)


linear = lambda c: [round((int(c[i : i + 2], 16) / 255) ** 2.2, 4) for i in (0, 2, 4)]


def glb(path, meshes, when, turning=None):
    """glTF in one file. A mesh has a name, a colour or colours of its points, points, normals and faces."""
    blob, views, accessors, out, nodes, materials = b"", [], [], [], [], []

    def add(a, kind, target):
        nonlocal blob
        blob += b"\0" * (-len(blob) % 4)
        views.append({"buffer": 0, "byteOffset": len(blob), "byteLength": a.nbytes, "target": target})
        acc = {"bufferView": len(views) - 1, "componentType": 5126 if a.dtype == F else 5125, "count": len(a), "type": kind}
        if kind == "VEC3":
            acc |= {"min": a.min(axis=0).tolist(), "max": a.max(axis=0).tolist()}
        accessors.append(acc)
        blob += a.tobytes()
        return len(accessors) - 1

    up = lambda a: np.stack([a[:, 0], a[:, 2], -a[:, 1]], 1).astype(F)
    for name, colour, p, n, f in meshes:
        at = {"POSITION": add(up(p), "VEC3", 34962), "NORMAL": add(up(n), "VEC3", 34962)}
        own = not isinstance(colour, str)
        if own:
            at["COLOR_0"] = add((colour**2.2).astype(F), "VEC3", 34962)
        materials.append({"name": name, "pbrMetallicRoughness": {"baseColorFactor": [1, 1, 1, 1] if own else [*linear(colour), 1], "metallicFactor": 0, "roughnessFactor": 0.85}, "doubleSided": True})
        if name == "lamp":
            materials[-1]["emissiveFactor"] = [1.0, 0.72, 0.32]
        out.append({"name": name, "primitives": [{"attributes": at, "material": len(materials) - 1} | ({"indices": add(f.reshape(-1).astype(np.uint32), "SCALAR", 34963)} if f is not None else {})]})
        nodes.append({"name": name, "mesh": len(out) - 1})
    doc = {"asset": {"version": "2.0", "generator": "Ternhollow models", "copyright": "Ternhollow"}, "scene": 0, "scenes": [{"name": Path(T(path)).stem, "nodes": list(range(len(nodes)))}], "nodes": nodes, "meshes": out, "materials": materials}
    if turning is not None:
        q = add(np.linspace(0, 6, 5, dtype=F), "SCALAR", 34962)
        accessors[q] |= {"min": [0.0], "max": [6.0]}
        turn = np.array([(0, math.sin(a / 2), 0, math.cos(a / 2)) for a in np.linspace(0, 2 * math.pi, 5)], F)
        r = add(turn, "VEC4", 34962)
        for v in (accessors[q]["bufferView"], accessors[r]["bufferView"]):
            views[v].pop("target")
        doc["animations"] = [{"name": "The light turns", "channels": [{"sampler": 0, "target": {"node": turning, "path": "rotation"}}], "samplers": [{"input": q, "output": r, "interpolation": "LINEAR"}]}]
    blob += b"\0" * (-len(blob) % 4)
    doc |= {"bufferViews": views, "accessors": accessors, "buffers": [{"byteLength": len(blob)}]}
    text = json.dumps(doc, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 4)
    put(path, struct.pack("<III", 0x46546C67, 2, 28 + len(text) + len(blob)) + struct.pack("<II", len(text), 0x4E4F534A) + text + struct.pack("<II", len(blob), 0x004E4942) + blob, when)


def beam():
    """Two cones of light, which turn with the lamp."""
    parts = []
    for side in (-1, 1):
        ring = [(side * 9, 0.9 * math.cos(a), 20.45 + 0.9 * math.sin(a)) for a in np.linspace(0, 2 * math.pi, 24, endpoint=False)]
        p = np.array([(side * 0.9, 0, 20.45), *ring], F)
        f = np.array([(0, 1 + i, 1 + (i + 1) % 24) for i in range(24)], np.uint32)
        parts.append((p, f if side > 0 else f[:, ::-1]))
    p = np.concatenate([q[0] for q in parts])
    return p, np.concatenate([parts[0][1], parts[1][1] + len(parts[0][0])])


def bracket():
    """What holds a sign on a post: two rings with screws, and a plate. In millimetres."""
    solids = []
    sides = 64
    for z0 in (0, 46):
        inner, outer, z1 = 30, 36, z0 + 14
        p, f = [], []
        for r, z in ((inner, z0), (outer, z0), (outer, z1), (inner, z1)):
            p += [(r * math.cos(2 * math.pi * i / sides), r * math.sin(2 * math.pi * i / sides), z) for i in range(sides)]
        for k in range(4):
            for i in range(sides):
                a, b = k * sides + i, k * sides + (i + 1) % sides
                c, d = (k + 1) % 4 * sides + i, (k + 1) % 4 * sides + (i + 1) % sides
                f += [(a, b, c), (b, d, c)]
        solids.append((np.array(p, F), np.array(f, np.uint32)))
        for x in (-7, 4):
            solids.append(block(x - 0.0, -52, z0, x + 3, -34.5, z1))
    solids.append(block(-45, 35, -8, 45, 40, 68))
    for x in (-34, 28):
        solids.append(block(x, 40, 4, x + 6, 44, 10))
        solids.append(block(x, 40, 50, x + 6, 44, 56))
    return solids


def join(solids):
    p, f, at = [], [], 0
    for q, g in solids:
        p.append(q)
        f.append(g + at)
        at += len(q)
    return np.concatenate(p), np.concatenate(f)


def stl(p, f, name):
    q, n = p[f], sharp(p, f)[1][::3]
    rec = np.zeros(len(f), dtype=[("n", "<3f4"), ("v", "<9f4"), ("a", "<u2")])
    rec["n"], rec["v"] = n, q.reshape(-1, 9)
    return name.encode().ljust(80, b" ") + struct.pack("<I", len(f)) + rec.tobytes()


def all_models():
    p, f, c = island()
    glb(M + "Kelda relief.glb", [("Kelda", c, p, soft(p, f), f)], "2026-10-28 17:05")
    put(M + "print/Kelda relief, 16 cm.stl", stl(p, f, "Kelda relief, Ternhollow"), "2026-10-28 17:12")
    a, b, d = island(120)
    head = f"ply\nformat binary_little_endian 1.0\ncomment Kelda, small\nelement vertex {len(a)}\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nelement face {len(b)}\nproperty list uchar uint vertex_indices\nend_header\n"
    v = np.zeros(len(a), dtype=[("p", "<3f4"), ("c", "u1", 3)])
    v["p"], v["c"] = a, (d * 255).astype(np.uint8)
    g = np.zeros(len(b), dtype=[("n", "u1"), ("i", "<u4", 3)])
    g["n"], g["i"] = 3, b
    put(M + "scans/Kelda, from the drone.ply", head.encode() + v.tobytes() + g.tobytes(), "2025-10-02 13:40")

    parts = lighthouse()
    meshes = []
    for name, colour, q, h in parts:
        round_ = name in ("rock",) or name.startswith("tower")
        if round_:
            meshes.append((name, colour, q, soft(q, h), h))
        else:
            s, n = sharp(q, h)
            meshes.append((name, colour, s, n, None))
    q, h = beam()
    s, n = sharp(q, h)
    glb(M + "Kelda Point lighthouse.glb", [*meshes, ("light", "ffe9b0", s, n, None)], "2025-10-20 21:34", turning=len(meshes))
    # The same for programs that prefer text.
    obj, mtl, at = ["# Kelda Point lighthouse, metres, z up", "mtllib lighthouse.mtl"], [], 1
    for name, colour, q, h in parts:
        r, g_, b_ = (int(colour[i : i + 2], 16) / 255 for i in (0, 2, 4))
        key = name.replace(" ", "_")
        mtl += [f"newmtl {key}", f"Kd {r:.3f} {g_:.3f} {b_:.3f}", "Ks 0.05 0.05 0.05", "Ns 20", ""]
        obj += [f"o {key}", f"usemtl {key}", *(f"v {x:.4f} {z:.4f} {-y:.4f}" for x, y, z in q), *(f"f {i + at} {j + at} {k + at}" for i, j, k in h)]
        at += len(q)
    put(M + "lighthouse/lighthouse.obj", "\n".join(obj) + "\n", "2025-10-20 21:40")
    put(M + "lighthouse/lighthouse.mtl", "\n".join(mtl), "2025-10-20 21:40")
    put(M + "lighthouse/lighthouse.usda", usda(parts), "2025-10-21 09:10")
    put(M + "lighthouse/lighthouse.dae", collada(parts), "2025-10-21 09:14")

    solids = bracket()
    p, f = join(solids)
    put(M + "print/Sign bracket v3.stl", stl(p, f, "Sign bracket v3"), "2026-03-19 10:22")
    put(M + "print/Sign bracket v3.3mf", threemf(solids), "2026-03-19 10:25")
    p2, f2 = join([(q * np.array([1, 1, 0.8], F), g) for q, g in solids[:-4]])
    put(M + "print/Sign bracket v2.stl", stl(p2, f2, "Sign bracket v2"), "2026-02-27 16:18")
    put(M + "README.md", """# Models

| File | What it is |
|---|---|
| `Kelda relief.glb` | The island from the height data, twice as steep as it is |
| `Kelda Point lighthouse.glb` | For the website. Press Space and the light turns |
| `print/` | What goes to the printer: the relief and the brackets for the yellow posts |
| `scans/` | From the drone, before cleaning |

The bracket needs 4 walls and no supports. Version 2 broke in the first frost, so version 3 is thicker.
""", "2026-03-19 10:40")
    apple()


def usda(parts):
    out = ['#usda 1.0', '(', '    defaultPrim = "Lighthouse"', '    metersPerUnit = 1', '    upAxis = "Z"', ')', '', 'def Xform "Lighthouse"', '{']
    for name, colour, p, f in parts:
        c = linear(colour)
        out += [f'    def Mesh "{name.replace(" ", "_")}"', "    {", '        uniform token subdivisionScheme = "none"', "        uniform bool doubleSided = 1", f"        int[] faceVertexCounts = [{', '.join(['3'] * len(f))}]", f"        int[] faceVertexIndices = [{', '.join(str(i) for i in f.ravel())}]", f"        point3f[] points = [{', '.join(f'({x:.4f}, {y:.4f}, {z:.4f})' for x, y, z in p)}]", f"        color3f[] primvars:displayColor = [({c[0]}, {c[1]}, {c[2]})]", "    }"]
    return "\n".join([*out, "}", ""])


def collada(parts):
    ids = [(n.replace(" ", "_"), c, p, f) for n, c, p, f in parts]
    out = ['<?xml version="1.0" encoding="UTF-8"?>', '<COLLADA xmlns="http://www.collada.org/2005/11/COLLADASchema" version="1.4.1">', T("<asset><contributor><author>Maya Halvorsen</author></contributor><created>{{2025-10-21}}T09:14:00Z</created><modified>{{2025-10-21}}T09:14:00Z</modified><unit name=\"meter\" meter=\"1\"/><up_axis>Z_UP</up_axis></asset>"), "<library_effects>"]
    for n, c, _, _ in ids:
        r, g, b = (round(int(c[i : i + 2], 16) / 255, 3) for i in (0, 2, 4))
        out.append(f'<effect id="{n}-e"><profile_COMMON><technique sid="t"><lambert><diffuse><color>{r} {g} {b} 1</color></diffuse></lambert></technique></profile_COMMON></effect>')
    out.append("</library_effects><library_materials>")
    out += [f'<material id="{n}-m" name="{n}"><instance_effect url="#{n}-e"/></material>' for n, *_ in ids]
    out.append("</library_materials><library_geometries>")
    for n, _, p, f in ids:
        out.append(f'<geometry id="{n}-g" name="{n}"><mesh><source id="{n}-p"><float_array id="{n}-a" count="{p.size}">{" ".join(f"{v:.4f}" for v in p.ravel())}</float_array><technique_common><accessor source="#{n}-a" count="{len(p)}" stride="3"><param name="X" type="float"/><param name="Y" type="float"/><param name="Z" type="float"/></accessor></technique_common></source><vertices id="{n}-v"><input semantic="POSITION" source="#{n}-p"/></vertices><triangles material="m" count="{len(f)}"><input semantic="VERTEX" source="#{n}-v" offset="0"/><p>{" ".join(str(i) for i in f.ravel())}</p></triangles></mesh></geometry>')
    out.append('</library_geometries><library_visual_scenes><visual_scene id="s">')
    out += [f'<node name="{n}"><instance_geometry url="#{n}-g"><bind_material><technique_common><instance_material symbol="m" target="#{n}-m"/></technique_common></bind_material></instance_geometry></node>' for n, *_ in ids]
    return "\n".join([*out, '</visual_scene></library_visual_scenes><scene><instance_visual_scene url="#s"/></scene></COLLADA>', ""])


def threemf(solids):
    objects, items = [], []
    for i, (p, f) in enumerate(solids, 1):
        objects.append(f'<object id="{i}" type="model" pid="100" pindex="{0 if i < 7 else 1}"><mesh><vertices>' + "".join(f'<vertex x="{x:.3f}" y="{y:.3f}" z="{z + 8:.3f}"/>' for x, y, z in p) + "</vertices><triangles>" + "".join(f'<triangle v1="{a}" v2="{b}" v3="{c}"/>' for a, b, c in f) + "</triangles></mesh></object>")
        items.append(f'<item objectid="{i}"/>')
    model = f'<?xml version="1.0" encoding="UTF-8"?><model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><metadata name="Title">Sign bracket v3</metadata><metadata name="Designer">Maya Halvorsen</metadata><resources><basematerials id="100"><base name="Yellow" displaycolor="#E2B13C"/><base name="Blue" displaycolor="#26547C"/></basematerials>{"".join(objects)}</resources><build>{"".join(items)}</build></model>'
    return pack([
        ("[Content_Types].xml", '<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>'),
        ("_rels/.rels", '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>'),
        ("3D/3dmodel.model", model),
    ], "2026-03-19 10:25")


def apple():
    """The kinds of files that only the Mac's own tools write."""
    source = place(M + "lighthouse/lighthouse.usda")
    if not MAC or not Path("/usr/bin/usdcat").exists():
        return
    for tool, out in (("/usr/bin/usdcat", "lighthouse.usdc"), ("/usr/bin/usdzip", "lighthouse.usdz")):
        p = place(M + "lighthouse/" + out)
        p.unlink(missing_ok=True)
        with tempfile.TemporaryDirectory() as t:
            # The name of the source ends up in the file, so it is a plain one.
            (Path(t) / "lighthouse.usda").write_bytes(source.read_bytes())
            run(tool, *(["lighthouse.usda", "-o", p] if "cat" in tool else [p, "lighthouse.usda"]), cwd=t)
        stamp(p, "2025-10-21 09:20")
