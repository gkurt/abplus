"""Writes src/icons.rs from the icons of @pierre/trees.

    npm pack @pierre/trees && tar xf pierre-trees-*.tgz
    python3 -I icon/pierre.py package src/icons.rs

It reads the package as text and runs none of it. What it changes is listed in PIERRE-LICENSE.md.
"""

import json
import re
import sys
from pathlib import Path

package, out = Path(sys.argv[1]), Path(sys.argv[2])
source = (package / "dist/builtInIcons.js").read_text()
sprite = (package / "dist/sprite.js").read_text()
style = (package / "dist/style.js").read_text()
version = json.loads((package / "package.json").read_text())["version"]

# Icons of our own, for formats that AB+ opens and the set has nothing for. They reuse its shapes.
SHEET = '<path fill="currentColor" d="M8 1v3a3 3 0 0 0 3 3h3v5.5a2.5 2.5 0 0 1-2.5 2.5h-7A2.5 2.5 0 0 1 2 12.5v-9A2.5 2.5 0 0 1 4.5 1z" opacity=".4"/>'
FOLD = "M9.5 1a.5.5 0 0 1 .354.146l4 4A.5.5 0 0 1 14 5.5V6h-3a2 2 0 0 1-2-2V1z"
OURS = {
    "pdf": (
        "red",
        SHEET + f'<path fill="currentColor" d="{FOLD}"/><path fill="currentColor" fill-rule="evenodd" d="'
        "M2 7.75h12a1 1 0 0 1 1 1v3.5a1 1 0 0 1-1 1H2a1 1 0 0 1-1-1v-3.5a1 1 0 0 1 1-1z"
        "M2.9 9h1.6a1.1 1.1 0 0 1 0 2.2h-.75V12H2.9zM3.75 9.7v.8h.65a.4.4 0 0 0 0-.8z"
        "M6.5 9h1.2a1.5 1.5 0 0 1 0 3H6.5zM7.35 9.7v1.6h.35a.8.8 0 0 0 0-1.6z"
        'M10.3 9h2.5v.75h-1.65v.5h1.45v.7h-1.45V12h-.85z"/>',
    ),
    "video": (
        "indigo",
        '<path fill="currentColor" d="M3.5 2h9A2.5 2.5 0 0 1 15 4.5v7a2.5 2.5 0 0 1-2.5 2.5h-9A2.5 2.5 0 0 1 1 11.5v-7A2.5 2.5 0 0 1 3.5 2z" opacity=".3"/>'
        '<path fill="currentColor" d="M6.25 5.6a.6.6 0 0 1 .9-.52l4.1 2.4a.6.6 0 0 1 0 1.04l-4.1 2.4a.6.6 0 0 1-.9-.52z"/>',
    ),
    "audio": (
        "purple",
        '<path fill="currentColor" d="M8 1C2.24 1 1 2.24 1 8s1.24 7 7 7 7-1.24 7-7-1.24-7-7-7" opacity=".2"/>'
        '<path fill="currentColor" d="M3.5 7a.5.5 0 0 1 1 0v2a.5.5 0 0 1-1 0zM5.5 5.5a.5.5 0 0 1 1 0v5a.5.5 0 0 1-1 0zM7.5 4a.5.5 0 0 1 1 0v8a.5.5 0 0 1-1 0zM9.5 6a.5.5 0 0 1 1 0v4a.5.5 0 0 1-1 0zM11.5 7a.5.5 0 0 1 1 0v2a.5.5 0 0 1-1 0z"/>',
    ),
    "code": (
        "blue",
        SHEET + f'<path fill="currentColor" d="{FOLD}M6.85 8.65a.5.5 0 0 1 0 .7L5.7 10.5l1.15 1.15a.5.5 0 0 1-.7.7l-1.5-1.5a.5.5 0 0 1 0-.7l1.5-1.5a.5.5 0 0 1 .7 0z'
        'M9.15 8.65a.5.5 0 0 1 .7 0l1.5 1.5a.5.5 0 0 1 0 .7l-1.5 1.5a.5.5 0 0 1-.7-.7l1.15-1.15-1.15-1.15a.5.5 0 0 1 0-.7z"/>',
    ),
}
EXTRA = {
    "pdf": "pdf",
    "doc": "doc docx docm odt pages",
    "video": "mp4 m4v mov mkv webm avi mpg mpeg ogv 3gp",
    "audio": "mp3 m4a aac wav aif aiff flac ogg oga opus caf mid midi",
    "image": "heic heif psd jxl jfif",
    "table": "psv parquet xlsm xlsb numbers",
    "json": "ndjson geojson",
    "zip": "zst tbz txz apk ipa dmg pkg",
    "text": "toml lock properties text nfo",
    "code": "blood java php lua pl pm r dart scala hs ml mli clj cljs erl nim jl asm s ps1 bat cmd gradle groovy cmake xml plist xsl xsd proto wgsl glsl metal",
    "font": "ttc otc",
}
NAMES = {"makefile": "code", "cmakelists.txt": "code", "dockerfile": "docker"}


def body(symbol):
    b = re.sub(r"\s*\n\s*", "", symbol).strip()
    # Rune draws an icon in one colour, so a gradient becomes the average of its ends.
    b = re.sub(r"<defs>.*?</defs>", "", b).replace('fill="url(#a)"', 'fill="currentColor" opacity=".5"')
    b = re.sub(r' (class|clip-rule)="[^"]*"', "", b)
    return b.replace("currentcolor", "currentColor").replace(" />", "/>")


def table(name):
    block = re.search(rf"const {name} = \{{(.*?)\n\}};", source, re.S)[1]
    return dict(re.findall(r'^\s*"?([^":\s]+)"?: "([^"]+)"', block, re.M))


symbols = {m[1]: body(m[2]) for m in re.finditer(r'<symbol id="file-tree-builtin-([\w-]+)" viewBox="0 0 16 16">(.*?)</symbol>', source, re.S)}
chevron = body(re.search(r'<symbol id="file-tree-icon-chevron" viewBox="0 0 16 16">(.*?)</symbol>', sprite, re.S)[1])
colours = {m[1]: (m[2], m[3]) for m in re.finditer(r"--trees-icon-(\w+): light-dark\(#(\w{6}), #(\w{6})\)", style)}
tints = {}
for m in re.finditer(r"--trees-file-icon-color-([\w-]+): var\(--trees-file-icon-[\w-]+, (?:var\(--trees-icon-(\w+)\)|#(\w{6})|currentColor)\)", style):
    tints[m[1]] = colours[m[2]] if m[2] else (m[3], m[3]) if m[3] else ("6c6c71", "adadb1")

names, extensions = table("BUILT_IN_FILE_NAME_TOKENS"), table("BUILT_IN_FILE_EXTENSION_TOKENS")
extensions |= table("COMPLETE_EXTENSION_OVERRIDES")
symbols["doc"], tints["doc"] = symbols["text"], colours["blue"]
for token, (colour, art) in OURS.items():
    symbols[token], tints[token] = art, colours[colour]
for token, words in EXTRA.items():
    for w in words.split():
        extensions.setdefault(w, token)
for w, token in NAMES.items():
    names.setdefault(w, token)

used = {"default", "folder"} | set(names.values()) | set(extensions.values())
const = lambda token: token.upper().replace("-", "_")
lines = [
    f"//! File icons from @pierre/trees {version} (https://trees.software), Copyright 2025 Pierre Computer Company, under the",
    "//! Apache License 2.0, and Pierre VS Code Icons, under the MIT License. The licences and what was changed are in",
    "//! `icon/PIERRE-LICENSE.md`.",
    "//!",
    "//! Written by `icon/pierre.py`. Change that, not this.",
    "",
    "use rune::Icon;",
    "",
    "/// An icon and its colours, as 0xRRGGBB.",
    "pub struct Art {",
    "    pub icon: Icon,",
    "    pub light: u32,",
    "    pub dark: u32,",
    "}",
    "",
    "/// The icon for a file, from its whole name or else from its longest ending that has one.",
    "pub fn of(name: &str) -> &'static Art {",
    "    let name = name.to_lowercase();",
    "    let find = |list: &[(&str, &'static Art)], what: &str| list.binary_search_by_key(&what, |e| e.0).ok().map(|i| list[i].1);",
    "    let mut endings = name.match_indices('.').map(|(i, _)| &name[i + 1..]);",
    "    find(NAMES, &name).or_else(|| endings.find_map(|e| find(EXTENSIONS, e))).unwrap_or(&DEFAULT)",
    "}",
    "",
    f'pub static CHEVRON: Icon = Icon {{ name: "pierre-chevron", view: 16.0, body: r##"{chevron}"## }};',
    "",
]
for token in sorted(used):
    light, dark = tints.get(token, ("84848a", "84848a"))  # The muted text colour, as there.
    vis = "pub " if token == "folder" else ""
    lines.append(f'{vis}static {const(token)}: Art = Art {{ light: 0x{light}, dark: 0x{dark}, icon: Icon {{ name: "pierre-{token}", view: 16.0, body: r##"{symbols[token]}"## }} }};')
for title, entries in (("NAMES", names), ("EXTENSIONS", extensions)):
    lines += ["", f"static {title}: &[(&str, &Art)] = &["]
    lines += [f'    ("{k}", &{const(entries[k])}),' for k in sorted(entries)]
    lines.append("];")
lines += [
    "",
    "#[cfg(test)]",
    "mod tests {",
    "    use super::*;",
    "",
    "    #[test]",
    "    fn names_and_the_longest_endings_win() {",
    "        let icon = |n| of(n).icon.name;",
    '        assert_eq!(icon("Package.JSON"), "pierre-npm");',
    '        assert_eq!(icon("a.b.json"), "pierre-json");',
    '        assert_eq!(icon("app.test.ts"), "pierre-typescript-test");',
    '        assert_eq!(icon("page.pdf"), "pierre-pdf");',
    '        assert_eq!(icon(".gitignore"), "pierre-git");',
    '        assert_eq!(icon("noext"), "pierre-default");',
    '        assert_eq!(icon("trailing."), "pierre-default");',
    "        for list in [NAMES, EXTENSIONS] {",
    "            assert!(list.is_sorted_by_key(|e| e.0));",
    "        }",
    "    }",
    "}",
]
out.write_text("\n".join(lines) + "\n")
print(f"{len(used)} icons, {len(names)} names, {len(extensions)} endings")
