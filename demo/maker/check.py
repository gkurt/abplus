"""Fails on names of the real person, addresses that could be somebody's, and keys that look live. See `check.sh`."""

import argparse
import base64
import bz2
import getpass
import gzip
import io
import ipaddress
import lzma
import os
import pwd
import re
import shutil
import socket
import subprocess
import sys
import tarfile
import tempfile
import zipfile
import zlib
from collections import Counter
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

RESERVED = re.compile(r"(^|\.)(example|test|invalid|localhost|example\.(com|net|org))$")
# Names of standards and formats, which programs write into files and nobody visits. Encoders of films name their website, too.
STANDARDS = {
    "www.w3.org", "schemas.openxmlformats.org", "schemas.microsoft.com", "purl.org", "www.topografix.com", "www.collada.org", "www.idpf.org", "ns.adobe.com", "www.apple.com", "schemas.apple.com",
    "docs.oasis-open.org", "www.videolan.org", "x265.org", "openoffice.org", "relaxng.org", "scripts.sil.org", "json-schema.org", "purl.oclc.org",
}
EMAIL = re.compile(rb"[A-Za-z0-9][A-Za-z0-9._%+-]*@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}")
LIKELY = re.compile(rb"[a-z0-9._%+-]{3,}@[a-z0-9.-]{3,}\.[a-z]{2,8}")
URL = re.compile(rb"\b(?:https?|ftp|ssh|git)://((?:[\w.%+-]+@)?[A-Za-z0-9.-]+)", re.I)
IP = re.compile(rb"(?<![\d.])(\d{1,3}(?:\.\d{1,3}){3})(?![\d.])")
KEYS = re.compile(
    rb"AKIA[0-9A-Z]{16}|gh[pousr]_[A-Za-z0-9]{30,}|github_pat_\w{30,}|glpat-[\w-]{18,}|xox[abprs]-[\w-]{10,}|AIza[\w-]{35}|sk-[A-Za-z0-9_-]{24,}|[sr]k_live_\w{16,}"
    rb"|-----BEGIN [A-Z ]*PRIVATE KEY-----|eyJ[\w-]{15,}\.eyJ[\w-]{15,}\.|npm_[A-Za-z0-9]{36}|hooks\.slack\.com/services/T\w+"
)
PATHS = re.compile(rb"/Users/(?!Shared(?:/|\b))[^/\s\"']{2,}|/home/(?!maya\b)[a-z][\w.-]+|/(?:private/)?var/folders/\w\w/[\w+-]{20,}|/private/tmp/[\w.-]+")
NETS = [ipaddress.ip_network(n) for n in ("192.0.2.0/24", "198.51.100.0/24", "203.0.113.0/24", "127.0.0.0/8", "0.0.0.0/32")]
TEXTUAL = re.compile(rb"[\x09\x0a\x0d\x1b\x20-\x7e\x80-\xff]")
SECRET = re.compile(rb"(?im)^\s*(?:export\s+)?\w*(?:password|passwd|secret|token|api_?key|mail_key)\w*\s*[=:]\s*[\"']?([^\s\"',;]+)")
PLACEHOLDER = re.compile(rb"(?i)change|your|here|example|xxx|none|null|true|false|\{|\$|<|\(")
MOST = 400_000_000


def words_of(extra):
    """Who uses this computer: account, full name, Git identity, name of the computer."""
    me = pwd.getpwuid(os.getuid())
    found = {me.pw_name, getpass.getuser(), me.pw_gecos.split(",")[0], socket.gethostname().split(".")[0]}
    for key in ("user.name", "user.email", "github.user"):
        got = subprocess.run(["git", "config", "--global", key], capture_output=True, text=True, env={**os.environ, "HOME": me.pw_dir}).stdout.strip()
        found.add(got)
    out = set()
    out |= {w.strip().lower() for w in extra}
    for w in found:
        w = w.strip().lower()
        out.add(w)
        out.add(w.replace(" ", ""))
        out |= {p for p in re.split(r"[^\w]+", w) if len(p) > 3 and p not in COMMON}
    return sorted(w for w in out if len(w) > 2 and w not in COMMON)


# Parts of names of computers and mail addresses that are in every other text.
COMMON = {"macbook", "macbook-pro", "local", "localhost", "home", "imac", "mini", "studio", "gmail", "mail", "outlook", "icloud", "users", "noreply", "github", "root", "admin", "user"}


class Finder:
    """Finds the words by themselves, and long ones also inside of others, in UTF-8 and UTF-16."""

    def __init__(self, words):
        self.words = []
        for w in words:
            plain = re.escape(w.encode())
            self.words.append((w.encode(), re.compile(plain if len(w) > 7 else rb"(?<![a-z])" + plain + rb"(?![a-z])")))
            for order in ("utf-16-le", "utf-16-be"):
                self.words.append((w.encode(order), re.compile(re.escape(w.encode(order)))))

    def search(self, data):
        low = data.lower()
        for word, exact in self.words:
            if word in low and (m := exact.search(low)):
                return m
        return None


class Look:
    def __init__(self, words, root):
        self.names, self.root = Finder(words), str(root).encode()
        self.bad, self.seen = [], Counter()

    def complain(self, where, what, found):
        self.bad.append((where, what, found[:80].decode(errors="replace") if isinstance(found, bytes) else found))

    def bytes(self, where, data, depth=0):
        """Looks at data, and at what is packed in it."""
        kind = "file" if depth == 0 else "inside"
        self.seen[kind] += 1
        self.seen["bytes"] += len(data)
        if m := self.names.search(data):
            self.complain(where, "a name of this person", m[0])
        if m := KEYS.search(data):
            self.complain(where, "looks like a key", m[0])
        if m := PATHS.search(data.replace(self.root, b"")):
            self.complain(where, "a path of this computer", m[0])
        sample = data[:65536]
        textual = len(TEXTUAL.findall(sample)) > 0.985 * len(sample) and b"\0" not in sample and data[:5] != b"%PDF-"
        hidden = [data]
        if data[:200].isascii() and b"\0" in data[1:4] or data[:2] in (b"\xff\xfe", b"\xfe\xff"):
            hidden.append(data.decode("utf-16", errors="ignore").encode())
        for d in hidden:
            self.addresses(where, d, textual)
        if depth < 6:
            self.unpack(where, data, depth + 1)

    def addresses(self, where, data, textual):
        for m in mails_in(data):
            host = m[0].rsplit(b"@", 1)[1].decode().lower()
            # Compressed pictures have such signs by chance, but not between words.
            around = data[max(m.start() - 12, 0) : m.end() + 12]
            if not RESERVED.search(host) and (textual or around.isascii() and m[0].islower() and LIKELY.fullmatch(m[0])) and not re.fullmatch(rb"\S+\.(png|jpg|svg)", m[0]):
                self.complain(where, "a mail address", m[0])
        for m in URL.finditer(data):
            host = m[1].rsplit(b"@", 1)[-1].decode(errors="replace").rstrip(".,-")
            # In some files the next text follows without a gap.
            host = re.sub(r"(\.example)[A-Z]\w*$", r"\1", host).lower()
            if not RESERVED.search(host) and host not in STANDARDS and not host.startswith(("127.0.0.1", "[::1]")) and (textual or host.isascii()):
                self.complain(where, "a real address", m[0])
        if textual:
            for m in IP.finditer(data):
                try:
                    ip = ipaddress.ip_address(m[1].decode())
                except ValueError:
                    continue
                if not any(ip in n for n in NETS):
                    self.complain(where, "a real IP address", m[1])
            for m in SECRET.finditer(data):
                if len(m[1]) > 5 and not PLACEHOLDER.search(m[1]):
                    self.complain(where, "a password or key", m[0].strip())

    def unpack(self, where, data, depth):
        head = data[:8]
        try:
            if head[:4] == b"PK\x03\x04":
                with zipfile.ZipFile(io.BytesIO(data)) as z:
                    for i in z.infolist():
                        self.name(f"{where}!{i.filename}", i.filename)
                        self.bytes(f"{where}!{i.filename}", z.read(i), depth)
            elif head[:2] == b"\x1f\x8b":
                self.bytes(where + "!gz", gzip.decompress(data), depth)
            elif head[:6] == b"\xfd7zXZ\0":
                self.bytes(where + "!xz", lzma.decompress(data), depth)
            elif head[:3] == b"BZh":
                self.bytes(where + "!bz2", bz2.decompress(data), depth)
            elif head[:4] == b"\x28\xb5\x2f\xfd":
                self.tool(where, data, depth, "zstd", "-dc")
            elif data[257:262] == b"ustar":
                with tarfile.open(fileobj=io.BytesIO(data)) as t:
                    for i in t:
                        self.name(f"{where}!{i.name}", f"{i.name} {i.uname} {i.gname}")
                        if i.isfile():
                            self.bytes(f"{where}!{i.name}", t.extractfile(i).read(), depth)
            elif head[:6] == b"7z\xbc\xaf\x27\x1c":
                # It has to be a file, because the list of its contents is at the end.
                with tempfile.NamedTemporaryFile(suffix=".7z") as f:
                    f.write(data)
                    f.flush()
                    self.tool(where, b"", depth, "bsdtar", "-xOf", f.name)
                    self.tool(where, b"", depth, "bsdtar", "-tf", f.name)
            elif head[:5] == b"%PDF-":
                self.pdf(where, data, depth)
            elif head[:4] == b"PAR1":
                import pyarrow.parquet as pq

                table = pq.read_table(io.BytesIO(data))
                text = [str(pq.read_metadata(io.BytesIO(data)).to_dict())] + ["\n".join(str(v) for v in table.column(c).unique().to_pylist()[:200000]) for c in table.column_names]
                self.bytes(where + "!values", "\n".join(text).encode(), depth)
            elif head[:4] in (b"wOFF", b"\0\1\0\0", b"ttcf", b"OTTO") and where.split("!")[-1].split(".")[-1].lower() in ("ttf", "otf", "ttc", "woff"):
                from fontTools.ttLib import TTCollection, TTFont

                fonts = TTCollection(io.BytesIO(data)).fonts if head[:4] == b"ttcf" else [TTFont(io.BytesIO(data))]
                self.bytes(where + "!names", "\n".join(str(n) for f in fonts for n in f["name"].names).encode(), depth)
            elif head == b"PXR-USDC" and shutil.which("usdcat"):
                with tempfile.NamedTemporaryFile(suffix=".usdc") as f:
                    f.write(data)
                    f.flush()
                    self.bytes(where + "!text", subprocess.run(["usdcat", f.name], capture_output=True).stdout, depth)
            elif head == b"\x89PNG\r\n\x1a\n":
                at = 8
                while at + 8 < len(data):
                    size, kind = int.from_bytes(data[at : at + 4]), data[at + 4 : at + 8]
                    if kind in (b"zTXt", b"iTXt"):
                        for part in data[at + 8 : at + 8 + size].split(b"\0"):
                            try:
                                self.bytes(where + "!text", zlib.decompress(part), depth)
                            except zlib.error:
                                pass
                    at += size + 12
            elif b"base64" in data[:4_000_000] and b"\0" not in data[:4096]:
                self.encoded(where, data, depth)
            elif head[:2] == b"{\n" and b"image/png" in data:
                for m in re.finditer(rb'"image/png": "([A-Za-z0-9+/=]+)"', data):
                    self.bytes(where + "!png", base64.b64decode(m[1]), depth)
        except Exception as e:
            self.complain(where, "can't be read, so it can't be checked", f"{type(e).__name__}: {e}")

    def encoded(self, where, data, depth):
        """Mails, saved pages and pages with pictures in them."""
        for m in re.finditer(rb"base64,([A-Za-z0-9+/=]{40,})", data):
            self.bytes(where + "!data", base64.b64decode(m[1]), depth)
        if b"Content-Transfer-Encoding: base64" in data:
            import email

            for part in email.message_from_bytes(data).walk():
                if not part.is_multipart():
                    self.bytes(f"{where}!{part.get_filename() or part.get_content_type()}", part.get_payload(decode=True) or b"", depth)

    def pdf(self, where, data, depth):
        text = []
        for m in re.finditer(rb"(?<!end)stream\r?\n", data):
            end = data.find(b"endstream", m.end())
            raw = data[m.end() : end].rstrip(b"\r\n")
            around = data[max(data.rfind(b" obj", 0, m.start()), 0) : m.start()]
            if b"ASCII85Decode" in around:
                raw = base64.a85decode(raw.strip().removesuffix(b"~>"))
            if b"FlateDecode" in around:
                raw = zlib.decompressobj().decompress(raw)
            if b"DCTDecode" in around:
                self.bytes(where + "!picture", raw, 9)
                continue
            text.append(raw)
            # The words of a page, without the brackets that hold them.
            text.append(b" ".join(re.findall(rb"\(((?:[^()\\]|\\.)*)\)", raw)) if len(raw) < 5_000_000 and b" Tj" in raw else b"")
        self.seen["PDF streams"] += len(text) // 2
        self.bytes(where + "!pages", b"\n".join(text), 9)

    def tool(self, where, data, depth, *command):
        if not shutil.which(command[0]):
            return self.complain(where, "can't be checked", f"{command[0]} is missing")
        self.bytes(where + "!" + command[0], subprocess.run(command, input=data, capture_output=True, check=True).stdout, depth)

    def name(self, where, name):
        if m := self.names.search(name.encode()):
            self.complain(where, "a name of this person in a file name", m[0])


def mails_in(data):
    """Starts from each @, because a pattern alone takes very long for data without spaces."""
    at = data.find(b"@")
    done = 0
    while at >= 0:
        start = max(at - 64, done)
        for m in EMAIL.finditer(data, start, min(at + 200, len(data))):
            if m.start() <= at < m.end():
                yield m
                done = m.end()
        at = data.find(b"@", max(at + 1, done))


def one(job):
    path, root, words = job
    look = Look(words, root)
    where = str(Path(path).relative_to(root))
    look.name(where, where)
    if os.path.islink(path):
        look.bytes(where + " (link)", os.readlink(path).encode(), 9)
        return look.bad, look.seen
    if os.path.getsize(path) > MOST:
        look.complain(where, "too large to check", str(os.path.getsize(path)))
        return look.bad, look.seen
    look.bytes(where, Path(path).read_bytes())
    if sys.platform == "darwin":
        for a in subprocess.run(["xattr", path], capture_output=True, text=True).stdout.split():
            value = subprocess.run(["xattr", "-px", a, path], capture_output=True, text=True).stdout
            look.bytes(f"{where} ({a})", bytes.fromhex("".join(value.split())), 9)
            look.seen["attributes"] += 1
    return look.bad, look.seen


def objects(job):
    """Everything that Git keeps, also what no branch leads to."""
    path, root, words = job
    look = Look(words, root)
    where = str(Path(path).relative_to(root))
    env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}
    out = subprocess.run(["git", "-c", "safe.directory=*", "--git-dir", path, "cat-file", "--batch", "--batch-all-objects", "--unordered"], capture_output=True, check=True, env=env).stdout
    at = 0
    while at < len(out):
        end = out.index(b"\n", at)
        ident, kind, size = out[at:end].split()
        body = out[end + 1 : end + 1 + int(size)]
        look.bytes(f"{where} {kind.decode()} {ident[:10].decode()}", body)
        look.seen["Git " + kind.decode() + "s"] += 1
        if kind in (b"commit", b"tag"):
            for m in re.finditer(rb"^(?:author|committer|tagger) .*<([^>]*)>", body, re.M):
                if not RESERVED.search(m[1].decode().rsplit("@", 1)[-1]):
                    look.complain(where, "an address in a commit", m[1])
        at = end + 1 + int(size) + 1
    return look.bad, look.seen


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--forbid", action="append", default=[], help="another word that must not be in there")
    a.add_argument("folder", nargs="?", default=os.environ.get("ABP_DEMO_DEFAULT"))
    a = a.parse_args()
    root = Path(a.folder)
    if not root.is_dir():
        sys.exit(f"{root} is not a folder")
    words = words_of(a.forbid)
    files, repos = [], []
    for here, folders, names in os.walk(root):
        files += [os.path.join(here, n) for n in names]
        files += [os.path.join(here, n) for n in folders if os.path.islink(os.path.join(here, n))]
        if "HEAD" in names and "objects" in folders:
            repos.append(here)
    bad, seen = [], Counter()
    with ProcessPoolExecutor(max(1, min((os.cpu_count() or 2) - 2, 8))) as pool:
        jobs = [pool.map(one, [(f, root, words) for f in files], chunksize=8), pool.map(objects, [(r, root, words) for r in repos])]
        for part in jobs:
            for b, s in part:
                bad += b
                seen += s
    for where, what, found in sorted(bad):
        print(f"{where}: {what}: {found}")
    counts = ", ".join(f"{n:,} {k}" for k, n in sorted(seen.items()) if k not in ("bytes", "file", "inside"))
    print(f"{seen['file']:,} files and objects, {seen['inside']:,} parts inside of them, {seen['bytes'] / 1e6:,.0f} MB unpacked. {counts}.")
    print(f"Looked for {len(words)} names of this account, its Git identity and this computer.")
    if bad:
        sys.exit(f"{len(bad)} things to look at")
    print("Nothing personal was found")


if __name__ == "__main__":
    main()
