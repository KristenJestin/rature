#!/usr/bin/env python3
"""Checks that the tools that open rature's window leave the desktop's X display alone. CI only: it
plays the desktop itself, with a socket X0 it listens on, and turns user namespaces off for a while.
Each of capture.sh, a11y-tree.py and html-window.py is run
- with that socket and no lock, then with its lock: it does its work, and the socket is still there,
  the same one, answering, with nothing added nor removed beside it;
- where the protection cannot be set up: it stops, says so, and has started nothing.
usage: tools/test-nested.py [out-folder]; what each tool wrote goes there.
RATURE_BIN: the binary, target/release/rature by default.
needs: what the three tools need, and sudo without a password."""
import os
import socket
import subprocess
import sys
import tempfile
import threading
from pathlib import Path

HERE = Path(__file__).resolve().parent
NOTE = HERE.parent / "examples/weather-station/sensors.md"
SOCKET, LOCK = Path("/tmp/.X11-unix/X0"), Path("/tmp/.X0-lock")
LIMIT = "user.max_user_namespaces"
failures = 0


def check(what, ok, detail=""):
    global failures
    failures += not ok
    print(f"{'ok  ' if ok else 'FAIL'} {what}{f': {detail}' if detail and not ok else ''}", flush=True)


class Desktop:
    """The desktop's X server, as far as its files go: a socket that answers, with or without a lock."""

    def __init__(self, locked):
        self.locked = locked

    def __enter__(self):
        self.server = socket.socket(socket.AF_UNIX)
        self.server.bind(str(SOCKET))
        self.server.listen()
        threading.Thread(target=self.serve, args=[self.server], daemon=True).start()
        if self.locked:
            LOCK.write_text(f"{os.getpid():10d}\n")
        self.before = self.files()
        return self

    def serve(self, server):
        while True:
            try:
                client, _ = server.accept()
                client.sendall(b"desktop")
                client.close()
            except OSError:
                return

    def files(self):
        """Every X socket and lock, with what tells one from another put in its place."""
        found = [*SOCKET.parent.glob("X*"), *Path("/tmp").glob(".X*-lock")]
        return {str(path): (path.lstat().st_dev, path.lstat().st_ino) for path in found}

    def answers(self):
        with socket.socket(socket.AF_UNIX) as client:
            client.settimeout(5)
            try:
                client.connect(str(SOCKET))
                return client.recv(16) == b"desktop"
            except OSError:
                return False

    def untouched(self, what):
        after = self.files()
        check(f"{what}: the X sockets and locks are the same", after == self.before, f"{self.before}, then {after}")
        check(f"{what}: the desktop's socket answers", self.answers())

    def __exit__(self, *_):
        self.server.close()
        SOCKET.unlink(missing_ok=True)
        LOCK.unlink(missing_ok=True)


class Tools:
    """The three tools, run with programs that write down that they were started."""

    def __init__(self, dir, out, binary):
        self.out, self.started = out, dir / "started"
        self.env = os.environ | {"PATH": f"{dir}/bin:{os.environ['PATH']}", "RATURE_BIN": f"{dir}/bin/rature"}
        self.env |= {"W": "1000", "H": "900", "WAIT": "10"}
        (dir / "bin").mkdir()
        # Ubuntu 24.04's Weston has no seat to fake, and refuses the option: it is left out here.
        seatless = 'for a; do shift; [ "$a" = --fake-seat ] || set -- "$@" "$a"; done\n'
        for name, program in (("weston", "/usr/bin/weston"), ("dbus-daemon", "/usr/bin/dbus-daemon"), ("rature", binary)):
            wrapper = dir / "bin" / name
            wrapper.write_text(f'#!/bin/sh\necho {name} >>"{self.started}"\n{seatless}exec "{program}" "$@"\n')
            wrapper.chmod(0o755)

    def run(self, case, tool, *args):
        """Gives the exit code, the output, and the programs started."""
        self.started.write_text("")
        done = subprocess.run([HERE / tool, *args], env=self.env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
        (self.out / f"{case}-{tool}.log").write_text(done.stdout)
        return done.returncode, done.stdout, self.started.read_text().split()

    def each(self, case):
        """Runs each tool. Gives its name, what `run` gives, and whether it did its work."""
        image = self.out / f"{case}.png"
        code, said, started = self.run(case, "capture.sh", NOTE, image)
        colours = 0
        if image.exists():
            # An empty window has a colour or two, a page's text many.
            colours = int(subprocess.run(["identify", "-format", "%k", image], capture_output=True, text=True).stdout or 0)
        yield "capture.sh", code, said, started, colours > 50
        code, said, started = self.run(case, "a11y-tree.py", NOTE)
        yield "a11y-tree.py", code, said, started, "heading" in said and "Sensors" in said
        code, said, started = self.run(case, "html-window.py", self.out / f"{case}-html")
        yield "html-window.py", code, said, started, "q ends rature with the page shown" in said


def main():
    if os.environ.get("GITHUB_ACTIONS") != "true":
        sys.exit("test-nested: CI only: it takes the place of a desktop's X display")
    if SOCKET.exists() or LOCK.exists():
        sys.exit("test-nested: there is an X display :0 here already")
    out = Path(sys.argv[1] if sys.argv[1:] else tempfile.mkdtemp()).resolve()
    out.mkdir(parents=True, exist_ok=True)
    binary = os.path.realpath(os.environ.get("RATURE_BIN") or HERE.parent / "target/release/rature")
    with tempfile.TemporaryDirectory(prefix="rature-test.", dir="/tmp") as dir:
        tools = Tools(Path(dir), out, binary)
        for case, locked in (("no-lock", False), ("lock", True)):
            with Desktop(locked) as desktop:
                for tool, code, said, _, worked in tools.each(case):
                    check(f"{case}, {tool}: does its work", code == 0 and worked, f"exit code {code}\n{said[-3000:]}")
                    desktop.untouched(f"{case}, {tool}")
                    # What a tool broke is not held against the next one.
                    if desktop.files() != desktop.before:
                        desktop.__exit__()
                        desktop.__enter__()
        allowed = subprocess.check_output(["sysctl", "-n", LIMIT], text=True).strip()
        subprocess.run(["sudo", "sysctl", "-w", f"{LIMIT}=0"], check=True)
        try:
            with Desktop(locked=False) as desktop:
                for tool, code, said, started, _ in tools.each("no-protection"):
                    check(f"no protection, {tool}: stops", code != 0, f"exit code {code}")
                    check(f"no protection, {tool}: says why", "nothing was started" in said, said[-3000:])
                    check(f"no protection, {tool}: starts nothing", not started, ", ".join(started))
                    desktop.untouched(f"no protection, {tool}")
                    if desktop.files() != desktop.before:
                        desktop.__exit__()
                        desktop.__enter__()
        finally:
            subprocess.run(["sudo", "sysctl", "-w", f"{LIMIT}={allowed}"], check=True)
    print(f"{failures} failed" if failures else "all passed")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
