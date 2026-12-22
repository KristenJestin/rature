#!/usr/bin/env python3
"""Drives rature's window on an HTML file, end to end, and checks each step: the page rendered by
Servo, a click, keys, the wheel, a file it read rewritten, the theme, its links, its source and back,
then `q` with the page shown, which must end rature with exit code 0. CI runs it on the binary it
packages. The window is in a nested headless Weston and on a private bus, never the user's session,
and everything started is closed before the command ends.
usage: tools/html-window.py [out-folder]; a screenshot of each step and rature's output go there.
RATURE_BIN: the binary, target/release/rature by default.
needs: weston (with Xwayland), weston-screenshooter, dbus-daemon, libXtst, a Vulkan driver, libEGL."""
import ctypes
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
PAGE = HERE.parent / "tests/fixtures/html/window"
WIDTH, HEIGHT = 1000, 700
# Under rature's bar, 44 px high: where style.css puts the page's elements, their middle.
BAR = (500, 20)
# The bar's button that shows the source or the page, at the same place in both.
SWITCH = (889, 21)
BUTTON, FIELD, LOCAL, WEB = (120, 94), (200, 164), (100, 244), (100, 304)
EMPTY = (700, 500)
# Servo's first start on a runner's software drivers; anything after.
START, STEP = 90, 20
PR_SET_PDEATHSIG = 1
libc = ctypes.CDLL(None)

BUS = """<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path={dir}/bus</listen><policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
"""


class Failed(Exception):
    pass


def wait_for(what, found, seconds=STEP):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if value := found():
            return value
        time.sleep(0.1)
    raise Failed(f"{what}: nothing in {seconds} s")


class Session:
    """The nested display, the private bus and rature in them."""

    def __init__(self, dir, out):
        self.dir, self.out, self.started, self.seen = dir, out, [], 0
        kept = ("PATH", "LANG", "LC_ALL", "LD_LIBRARY_PATH", "XDG_DATA_DIRS", "VK_ICD_FILENAMES", "VK_DRIVER_FILES", "LIBGL_ALWAYS_SOFTWARE")
        self.env = {name: os.environ[name] for name in kept if name in os.environ}
        for name in ("home", "runtime", "state", "config", "data", "cache", "wrun", "bin"):
            (dir / name).mkdir(mode=0o700)
        self.env |= {
            "HOME": f"{dir}/home",
            "XDG_RUNTIME_DIR": f"{dir}/runtime",
            "XDG_STATE_HOME": f"{dir}/state",
            "XDG_CONFIG_HOME": f"{dir}/config",
            "XDG_DATA_HOME": f"{dir}/data",
            "XDG_CACHE_HOME": f"{dir}/cache",
            "DBUS_SESSION_BUS_ADDRESS": f"unix:path={dir}/bus",
            "DBUS_SYSTEM_BUS_ADDRESS": f"unix:path={dir}/no-system-bus",
        }
        # The browser a link opens: it only writes down what it was asked.
        browser = dir / "bin/xdg-open"
        browser.write_text(f'#!/bin/sh\necho "$@" >> {dir}/browser\n')
        browser.chmod(0o755)
        self.env["PATH"] = f"{dir}/bin:{self.env.get('PATH', '/usr/bin:/bin')}"
        self.log = out / "rature.log"

    def start(self, args, log, **more):
        with open(log, "wb") as file:
            process = subprocess.Popen(
                args,
                env=self.env | more,
                stdin=subprocess.DEVNULL,
                stdout=file,
                stderr=file,
                preexec_fn=lambda: libc.prctl(PR_SET_PDEATHSIG, signal.SIGTERM),
            )
        self.started.append(process)
        return process

    def open(self, binary, file):
        self.wrun = {"XDG_RUNTIME_DIR": f"{self.dir}/wrun"}
        weston = ["weston", "--backend=headless", "--renderer=pixman", "--xwayland", "--shell=kiosk", "--debug"]
        # Weston 13 (Ubuntu 24.04) has no seat to fake.
        if "--fake-seat" in subprocess.run(["weston", "--help"], capture_output=True, text=True).stdout:
            weston.append("--fake-seat")
        log = self.out / "weston.log"
        self.start(weston + ["--socket=wl-rature", f"--width={WIDTH}", f"--height={HEIGHT}"], log, **self.wrun)
        (self.dir / "dbus.conf").write_text(BUS.format(dir=self.dir))
        self.start(["dbus-daemon", "--nofork", f"--config-file={self.dir}/dbus.conf"], self.dir / "dbus.log")
        wait_for("the private bus", (self.dir / "bus").exists)
        listening = re.compile(r"xserver listening on display (:\d+)")
        self.env["DISPLAY"] = wait_for("the nested display", lambda: listening.search(log.read_text())).group(1)
        self.rature = self.start([binary, file], self.log, RATURE_FOREGROUND="1", GPUI_SERVO_DEBUG="1")

    def keys(self, *keys):
        subprocess.run([sys.executable, HERE / "xkeys.py", *keys], env=self.env, check=True)

    def click(self, at, held=""):
        self.keys(f"{held}click:{at[0]},{at[1]}")

    def says(self, what, pattern, seconds=STEP):
        """The next line of rature's output that matches, after the one the step before found."""

        def found():
            if self.rature.poll() is not None:
                raise Failed(f"{what}: rature ended with code {self.rature.returncode}")
            text = self.log.read_text(errors="replace")
            match = re.compile(pattern).search(text, self.seen)
            if match:
                self.seen = match.end()
            return match

        match = wait_for(what, found, seconds)
        print(f"ok   {what}: {match.group(0)}", flush=True)
        return match

    def shot(self, name):
        for old in self.dir.glob("wayland-screenshot*"):
            old.unlink()
        env = self.env | self.wrun | {"WAYLAND_DISPLAY": "wl-rature"}
        subprocess.run(["weston-screenshooter"], cwd=self.dir, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for made in self.dir.glob("wayland-screenshot*.png"):
            shutil.copy(made, self.out / f"{name}.png")

    def close(self):
        for process in reversed(self.started):
            if process.poll() is None:
                process.terminate()
        for process in self.started:
            try:
                process.wait(5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


def check(what, ok, detail):
    if not ok:
        raise Failed(f"{what}: {detail}")
    print(f"ok   {what}: {detail}", flush=True)


def typed_in_source(session, what, index, letter):
    """The source is shown: only it, an editor, takes what is typed into the file."""
    before = index.read_text()
    session.keys("i", letter)
    now = wait_for(what, lambda: (text := index.read_text()) != before and text)
    one = now.count(letter) == before.count(letter) + 1 and now.replace(letter, "") == before.replace(letter, "")
    check(what, one, f"one {letter} more in the file" if one else "the file changed otherwise")


def drive(session, binary):
    site = session.dir / "site/page"
    shutil.copytree(PAGE, site)
    (session.dir / "site/secret.txt").write_text("out of the page's folder\n")
    files = sorted(path.name for path in site.iterdir())
    index, browser = site / "index.html", session.dir / "browser"
    config = session.dir / "config/rature/config.toml"
    config.parent.mkdir()
    config.write_text('theme = "light"\nmotion = false\n')
    ready = r"T ready .*"

    session.open(binary, index)
    fetched = session.says("the page reads its own folder and nothing else", r"T fetched \S+", START).group(0)
    check("what it fetched", fetched == "T fetched fulfilled,rejected,rejected,rejected,rejected", fetched)
    first = session.says("the file opens as its page", ready).group(0)
    check("its origin", "origin=https://page-1.rature.invalid secure=true" in first, "its own, and secure")
    check("its theme", "dark=false" in first, "light")
    check("its icon", "icon=none|rgb(0,128,96)" in first, "painted as its style says")
    session.shot("1-page")

    # A click on the bar gives the window X's keyboard focus: the first key can be lost without.
    session.click(BAR)
    session.click(BUTTON)
    session.says("a click", r"T clicked")
    session.click(FIELD)
    session.keys("a", "b", "r")
    session.says("keys typed, those of the reader too", r"T typed abr")
    session.keys(f"wheel:down:{EMPTY[0]},{EMPTY[1]}")
    session.says("the wheel", r"T scrolled [1-9]\d*")
    time.sleep(1)
    session.shot("2-used")

    style = site / "style.css"
    style.write_text(style.read_text() + "#button { border: 4px solid rgb(0, 128, 96); }\n")
    again = session.says("a file it read rewritten loads it again", ready).group(0)
    for kept in (r"field=abr ", r"local=high ", r"session=full ", r"scroll=[1-9]"):
        check("kept over it", re.search(kept, again), kept.strip())
    session.shot("3-reloaded")

    config.write_text('theme = "dark"\nmotion = false\n')
    session.says("the theme followed", r"T theme dark")
    session.shot("4-dark")

    session.keys(*[f"wheel:up:{EMPTY[0]},{EMPTY[1]}"] * 4)
    session.says("back at its top", r"T scrolled 0\b")
    session.click(WEB)
    session.says("a web link", r"navigation to https://example.com/tides")
    time.sleep(1)
    check("a plain click on it", not browser.exists(), "opens nothing")
    session.click(WEB, "ctrl+")
    opened = wait_for("Ctrl-click on it", lambda: browser.exists() and browser.read_text().strip())
    check("Ctrl-click on it", opened == "https://example.com/tides", f"the browser is asked for {opened}")

    session.click(LOCAL)
    session.says("a link to a file of its folder", r"navigation to \S+/notes\.md#harbour \(Some")
    time.sleep(2)
    session.shot("5-note")
    session.keys("alt+Left")
    session.says("back from the note it opened", r"T ready origin=https://page-2\.rature\.invalid.*")

    session.keys("r")
    time.sleep(2)
    session.shot("6-source")
    typed_in_source(session, "r shows the source, typed in", index, "x")
    session.keys("Escape", "r")
    session.says("r shows the page again", r"T ready origin=https://page-3\.rature\.invalid.*")

    session.click(SWITCH)
    time.sleep(2)
    session.shot("7-source-by-button")
    typed_in_source(session, "the bar's button shows the source, typed in", index, "z")
    session.click(SWITCH)
    session.says("the bar's button shows the page again", r"T ready origin=https://page-4\.rature\.invalid.*")
    session.click(FIELD)
    session.keys("q")
    session.says("q typed in the page stays in it", r"T typed q")
    session.shot("8-page-again")

    session.keys("Escape", "q")
    try:
        code = session.rature.wait(30)
    except subprocess.TimeoutExpired:
        raise Failed("q: rature still runs after 30 s") from None
    check("q ends rature with the page shown", code == 0, f"exit code {code}")
    left = sorted(path.name for path in site.iterdir())
    check("nothing written beside the page", left == files, ", ".join(left))


def main():
    if len(sys.argv) > 2 or sys.argv[1:2] in (["-h"], ["--help"]):
        print(__doc__)
        return 0 if len(sys.argv) == 2 else 2
    binary = os.path.realpath(os.environ.get("RATURE_BIN") or HERE.parent / "target/release/rature")
    if not os.access(binary, os.X_OK):
        sys.exit(f"html-window: {binary}: no such program (RATURE_BIN names another)")
    for each in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(each, lambda number, frame: sys.exit(128 + number))
    # In /tmp whatever TMPDIR says: a socket's path is 107 bytes at most.
    dir = Path(tempfile.mkdtemp(prefix="rature-html.", dir="/tmp"))
    out = Path(sys.argv[1] if sys.argv[1:] else dir).resolve()
    out.mkdir(parents=True, exist_ok=True)
    session = Session(dir, out)
    try:
        drive(session, binary)
        return 0
    except Failed as error:
        print(f"FAIL {error}", flush=True)
        session.shot("failed")
        for log in (session.log, out / "weston.log"):
            if log.exists():
                print(f"--- {log.name}\n" + "\n".join(log.read_text(errors="replace").splitlines()[-60:]))
        return 1
    finally:
        session.close()
        shutil.rmtree(dir, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
