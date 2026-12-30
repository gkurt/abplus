#!/usr/bin/env python3
"""Tries the whole way of an update on this Mac: release/try.py FOLDER [name of a trial…]

It takes an app built for this, makes copies of it with another name, bundle ID and settings, signs a list of releases with a key of its
own, serves it from this Mac, and lets the copies update themselves. In the end it removes the copies and what macOS noted about them.

    ABP_SIGN="Apple Development" ABP_CARGO="--features update-test --config profile.release.package.rune-update.debug-assertions=true" ./bundle.sh
    OPENSSL=/opt/homebrew/bin/openssl release/try.py /some/empty/folder
"""

import base64
import http.server
import os
import plistlib
import shutil
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BUILT = ROOT / "dist/AB+.app"
ID = "local.lab.abplus.try"
NAME = "ABTry.app"
SIGN = os.environ.get("ABP_SIGN", "Apple Development")
OPENSSL = os.environ.get("OPENSSL", "openssl")
CACHES = Path.home() / "Library/Caches" / ID
LSREGISTER = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"


def run(*command, check=True, **more):
    done = subprocess.run([str(c) for c in command], capture_output=True, text=True, **more)
    if check and done.returncode:
        raise SystemExit(f"{command}: {done.stdout}{done.stderr}")
    return done.stdout + done.stderr


class Server:
    """Hands out one folder. `cut` ends each answer after so many bytes, `slow` sends them slowly."""

    def __init__(self, folder):
        outer = self
        self.cut = self.slow = None

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                name = self.path.rsplit("/", 1)[-1]
                file = folder / name
                if not file.is_file():
                    return self.send_error(404)
                data = file.read_bytes()
                self.send_response(200)
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                small = name == "latest.json"
                end = len(data) if small or not outer.cut else outer.cut
                try:
                    for at in range(0, end, 1 << 20):
                        self.wfile.write(data[at : min(at + (1 << 20), end)])
                        if outer.slow and not small:
                            time.sleep(outer.slow)
                except OSError:
                    pass
                self.close_connection = True

            def log_message(self, *_):
                pass

        self.http = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.address = f"http://127.0.0.1:{self.http.server_port}"
        threading.Thread(target=self.http.serve_forever, daemon=True).start()


def new_key():
    seed = os.urandom(32)
    der = bytes.fromhex("302e020100300506032b657004220420") + seed
    public = subprocess.run([OPENSSL, "pkey", "-inform", "DER", "-pubout", "-outform", "DER"], input=der, capture_output=True, check=True)
    return base64.b64encode(seed).decode(), base64.b64encode(public.stdout[-32:]).decode()


class Trial:
    def __init__(self, folder):
        self.work = folder
        self.served = folder / "served"
        self.served.mkdir(parents=True, exist_ok=True)
        self.server = Server(self.served)
        self.secret, self.public = new_key()

    def app(self, at, version, sign=SIGN, bundle=ID, crash=False):
        """A copy of the built app under another name, which opens no files and no addresses."""
        shutil.rmtree(at, ignore_errors=True)
        run("ditto", BUILT, at)
        settings = self.work / "settings/settings.txt"
        for part, name in [(at, ""), (at / "Contents/PlugIns/ABPreview.appex", ".preview"), (at / "Contents/PlugIns/ABFinder.appex", ".finder")]:
            file = part / "Contents/Info.plist"
            info = plistlib.loads(file.read_bytes())
            info["CFBundleIdentifier"] = bundle + name
            info["CFBundleShortVersionString"] = version
            a, b, c = map(int, version.split("."))
            info["CFBundleVersion"] = str(a * 1000000 + b * 1000 + c)
            if not name:
                info["CFBundleName"] = "ABTry"
                for gone in ["CFBundleURLTypes", "CFBundleDocumentTypes", "UTImportedTypeDeclarations"]:
                    info.pop(gone, None)
                info["LSEnvironment"] = {
                    "ABP_SETTINGS": str(settings),
                    "ABP_UPDATE_TEST": f"{self.server.address} {self.public} go",
                    "RUNE_OPEN_INACTIVE": "1",
                }
                if crash:
                    info["ABPCrash"] = True
            if name == ".preview":
                info["NSExtension"]["NSExtensionAttributes"]["QLSupportedContentTypes"] = [bundle]
            file.write_bytes(plistlib.dumps(info))
        run(ROOT / "sign.sh", at, env={**os.environ, "ABP_SIGN": sign})
        return at

    def release(self, version, system="darwin-aarch64", secret=None, **how):
        new = self.app(self.work / "new" / NAME, version, **how)
        file = self.served / "ABplus.zip"
        file.unlink(missing_ok=True)
        run("ditto", "-c", "-k", "--keepParent", new, file)
        shutil.rmtree(new.parent)
        notes = self.work / "notes.md"
        notes.write_text("- A trial\n")
        number = int(version.split(".")[1]) * 1000 + int(version.split(".")[2])
        public = self.public
        if secret:
            secret, public = secret
        env = {**os.environ, "UPDATE_SIGNING_KEY": secret or self.secret, "ABP_PUBLIC_KEY": public}
        text = run(ROOT / "release/manifest.sh", version, number, notes, self.server.address, f"{system}={file}", env=env)
        (self.served / "latest.json").write_text(text)

    def start(self, folder=None):
        """A fresh copy of 0.2.0 with one open tab, and tabs that don't come back by themselves."""
        self.stop()
        shutil.rmtree(CACHES, ignore_errors=True)
        settings = self.work / "settings"
        shutil.rmtree(settings, ignore_errors=True)
        settings.mkdir()
        (settings / "settings.txt").write_text("menu_bar=false\nreopen=false\n")
        folder = folder or self.work / "Applications"
        folder.mkdir(exist_ok=True)
        made = self.app(self.work / "old" / NAME, "0.2.0")
        self.here = folder / NAME
        shutil.rmtree(self.here, ignore_errors=True)
        run("ditto", made, self.here)
        shutil.rmtree(made.parent)
        self.open()

    def open(self):
        file = self.work / "settings/settings.txt"
        # It looks for a new version right away.
        file.write_text("".join(line + "\n" for line in file.read_text().splitlines() if not line.startswith("update_checked")))
        self.began = time.time()
        run("open", "-g", self.here)

    def pids(self, what=""):
        out = run("pgrep", "-f", f"{NAME}/Contents/MacOS/abp{what}", check=False)
        return [int(p) for p in out.split()]

    def stop(self):
        for pid in self.pids():
            try:
                os.kill(pid, signal.SIGKILL)
            except OSError:
                pass
        while self.pids():
            time.sleep(0.1)

    def version(self):
        return plistlib.loads((self.here / "Contents/Info.plist").read_bytes())["CFBundleShortVersionString"]

    def stage(self):
        file = self.work / "settings/trial.txt"
        return file.read_text() if file.exists() and file.stat().st_mtime >= self.began - 1 else ""

    def wait(self, what, seconds=60):
        end = time.time() + seconds
        while time.time() < end:
            if what():
                return
            time.sleep(0.05)
        raise AssertionError(f"it did not happen: version {self.version()}, stage {self.stage()}, running {self.pids()}")

    def whole(self, version):
        assert self.version() == version, self.version()
        run("codesign", "--verify", "--deep", "--strict", self.here)
        assert sorted(p.name for p in (self.here / "Contents/PlugIns").iterdir()) == ["ABFinder.appex", "ABPreview.appex"]

    def refused(self, word):
        self.wait(lambda: self.stage().startswith("Failed"))
        assert word in self.stage(), self.stage()
        self.whole("0.2.0")
        assert len(self.pids()) == 1, "the old version goes on"
        assert not self.left(), self.left()
        return self.stage().strip()

    def left(self):
        """What a download left behind."""
        updates = CACHES / "Updates"
        return [p.name for p in updates.iterdir() if p.is_dir()] if updates.exists() else []

    # The trials.

    def normal(self):
        self.release("0.3.0")
        self.server.slow = 0.05
        self.start()
        self.wait(self.pids)
        old = self.pids()[0]
        file = self.work / "a.txt"
        file.write_text("one\n")
        # Before the update arrives, so that there is a tab to bring back.
        run("open", "-g", "-a", self.here, file)
        self.wait(lambda: self.version() == "0.3.0")
        self.server.slow = None
        self.wait(lambda: self.pids() and old not in self.pids() and not self.pids(".*--apply-update"))
        self.whole("0.3.0")
        self.wait(lambda: str(file) in (self.work / "settings/session.txt").read_text())
        time.sleep(2)
        assert str(file) in (self.work / "settings/session.txt").read_text(), "the tab is back"
        assert not (self.work / "settings/restarting.txt").exists()
        assert not self.left(), self.left()
        known = run("pluginkit", "-m", "-v", "-i", ID + ".preview") + run("pluginkit", "-m", "-v", "-i", ID + ".finder")
        assert known.count("(0.3.0)") == 2 and known.count(str(self.here)) == 2, known
        return f"0.2.0 became 0.3.0, process {old} became {self.pids()[0]}, its tab is back, macOS knows both extensions"

    def signature(self):
        self.release("0.3.0", secret=new_key())
        self.start()
        return self.refused("signature")

    def team(self):
        self.release("0.3.0", sign="-")
        self.start()
        return self.refused("not signed by the maker")

    def bundle(self):
        self.release("0.3.0", bundle="local.lab.abplus.other")
        self.start()
        return self.refused("not signed by the maker")

    def damaged(self):
        self.release("0.3.0")
        file = self.served / "ABplus.zip"
        data = bytearray(file.read_bytes())
        data[len(data) // 2] ^= 1
        file.write_bytes(data)
        self.start()
        return self.refused("damaged")

    def cut(self):
        self.release("0.3.0")
        self.server.cut = 3 << 20
        self.start()
        try:
            return self.refused("damaged")
        finally:
            self.server.cut = None

    def older(self):
        self.release("0.1.0")
        self.start()
        self.wait(lambda: "Newest" in self.stage())
        self.whole("0.2.0")
        return self.stage().strip()

    def system(self):
        self.release("0.3.0", system="linux-x86_64")
        self.start()
        return self.refused("this kind of computer")

    def offline(self):
        address, self.server.address = self.server.address, "http://127.0.0.1:9"
        try:
            self.start()
            return self.refused("Can't check")
        finally:
            self.server.address = address

    def space(self):
        self.release("0.3.0")
        image, at = self.work / "small.dmg", self.work / "small"
        size = sum(f.stat().st_size for f in BUILT.rglob("*") if f.is_file()) // (1 << 20)
        image.unlink(missing_ok=True)
        run("hdiutil", "create", "-size", f"{size + 30}m", "-fs", "APFS", "-volname", "ABTry", image)
        at.mkdir(exist_ok=True)
        run("hdiutil", "attach", "-nobrowse", "-mountpoint", at, image)
        try:
            self.start(at)
            return self.refused("disk is full")
        finally:
            self.stop()
            run("hdiutil", "detach", "-force", at)
            image.unlink()

    def permission(self):
        self.release("0.3.0")
        folder = self.work / "Locked"
        folder.mkdir(exist_ok=True)
        folder.chmod(0o755)
        self.start(folder)
        folder.chmod(0o555)
        try:
            self.wait(lambda: "ByHand" in self.stage())
            self.whole("0.2.0")
            return self.stage().strip()
        finally:
            folder.chmod(0o755)

    def killed(self):
        """AB+ stops while it downloads."""
        self.release("0.3.0")
        self.server.slow = 0.5
        self.start()
        self.wait(self.left)
        time.sleep(1)
        self.stop()
        assert self.left(), "there is something to clean up"
        self.whole("0.2.0")
        self.server.slow = None
        self.open()
        self.wait(lambda: self.version() == "0.3.0")
        self.wait(lambda: not self.pids(".*--apply-update") and self.pids())
        self.whole("0.3.0")
        assert not self.left(), self.left()
        return "0.2.0 stayed whole, and updated itself at the next start"

    def helper(self):
        """What swaps the two stops as soon as it starts."""
        self.release("0.3.0")
        self.start()
        self.wait(lambda: self.pids(".*--apply-update"))
        for pid in self.pids(".*--apply-update"):
            os.kill(pid, signal.SIGKILL)
        time.sleep(3)
        version = self.version()
        self.whole(version)
        self.open()
        self.wait(lambda: self.version() == "0.3.0" and self.pids() and not self.pids(".*--apply-update"))
        self.whole("0.3.0")
        return f"{version} was whole, and 0.3.0 runs after the next start"

    def broken(self):
        """The new version ends as soon as it starts."""
        self.release("0.3.0", crash=True)
        self.start()
        self.wait(lambda: "still in use" in self.stage())
        self.whole("0.2.0")
        # It is not tried again by itself.
        time.sleep(3)
        assert "still in use" in self.stage() and len(self.pids()) == 1
        return self.stage().strip()

    def clean(self):
        self.stop()
        for line in run(LSREGISTER, "-dump").splitlines():
            if line.startswith("path:") and NAME in line:
                path = line.removeprefix("path:").rsplit(" (0x", 1)[0].strip()
                if path.endswith(".appex"):
                    run("pluginkit", "-r", path, check=False)
                run(LSREGISTER, "-u", path, check=False)
        shutil.rmtree(CACHES, ignore_errors=True)
        shutil.rmtree(Path.home() / "Library/Saved Application State" / f"{ID}.savedState", ignore_errors=True)
        run("defaults", "delete", ID, check=False)
        shutil.rmtree(self.work, ignore_errors=True)


ALL = ["normal", "signature", "team", "bundle", "damaged", "cut", "older", "system", "offline", "space", "permission", "killed", "helper", "broken"]


def main():
    if len(sys.argv) < 2:
        raise SystemExit(__doc__)
    folder = Path(sys.argv[1]).resolve()
    if folder.exists() and any(folder.iterdir()):
        raise SystemExit(f"{folder} is not empty")
    trial, failed = Trial(folder), 0
    try:
        for name in sys.argv[2:] or ALL:
            try:
                print(f"{name}: {getattr(trial, name)()}", flush=True)
            except AssertionError as e:
                failed += 1
                print(f"{name}: FAILED {e}", flush=True)
    finally:
        trial.clean()
    sys.exit(failed > 0)


if __name__ == "__main__":
    main()
