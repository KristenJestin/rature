#!/usr/bin/env python3
"""Prints the accessibility tree of rature's window on a file, as AT-SPI gives it: one element per
line, with its role, name, value, description, id, actions and states. The window is in a nested
headless Weston (tools/nested.sh) and on a private bus, never the user's session
(docs/accessibility.md), and everything started is closed before the command ends.
usage: tools/a11y-tree.py [file-or-folder]; with none, rature starts on its start page.
RATURE_BIN: the binary, target/release/rature by default.
KEYS: keys typed into the window before it is read, as tools/xkeys.py takes them ("ctrl+comma").
W, H: the window's size, 1280 by 1700: only what is in sight of a note or a canvas is told.
needs: weston (with Xwayland), bwrap (bubblewrap), dbus-daemon, at-spi2-core, python-gobject."""
import ctypes
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import traceback
import warnings
from pathlib import Path

HERE = Path(__file__).resolve().parent
NESTED = HERE / "nested.sh"
KEYS = os.environ.get("KEYS", "").split()
LAUNCHERS = ["/usr/lib/at-spi-bus-launcher", "/usr/libexec/at-spi-bus-launcher"]
# How long the window may take to show up and to stop changing, and the reading as a whole.
PATIENCE, LIMIT = 30, 90
# How long the tree must stay the same before it is printed: the file is read after the window opens.
SETTLED = 1.5
PR_SET_PDEATHSIG, PR_SET_CHILD_SUBREAPER = 1, 36
libc = ctypes.CDLL(None, use_errno=True)

BUS = """<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path={dir}/bus</listen><servicedir>{dir}/services</servicedir><policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
"""


class Failed(Exception):
    pass


def private_env(dir):
    """The environment of all that is started. Only what is named here is kept of the user's: a
    DISPLAY or a bus address left in it would lead to their session."""
    kept = ("PATH", "LANG", "LC_ALL", "LD_LIBRARY_PATH", "XDG_DATA_DIRS", "VK_ICD_FILENAMES", "VK_DRIVER_FILES")
    env = {name: os.environ[name] for name in kept if name in os.environ}
    for name, folder in {
        "HOME": "home",
        "XDG_RUNTIME_DIR": "runtime",
        "XDG_STATE_HOME": "state",
        "XDG_CONFIG_HOME": "config",
        "XDG_DATA_HOME": "data",
        "XDG_CACHE_HOME": "cache",
    }.items():
        (dir / folder).mkdir(mode=0o700)
        env[name] = str(dir / folder)
    return env | {
        "DBUS_SESSION_BUS_ADDRESS": f"unix:path={dir}/bus",
        "DBUS_SYSTEM_BUS_ADDRESS": f"unix:path={dir}/no-system-bus",
        # With dbus-broker, the registry is started through the user's systemd.
        "ATSPI_DBUS_IMPLEMENTATION": "dbus-daemon",
        # The launcher writes the desktop's toolkit-accessibility setting.
        "GSETTINGS_BACKEND": "memory",
    }


def start(args, log, env):
    """Starts a program that ends with this one, even killed."""
    with open(log, "wb") as out:
        return subprocess.Popen(
            args,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=out,
            stderr=out,
            preexec_fn=lambda: libc.prctl(PR_SET_PDEATHSIG, signal.SIGTERM),
        )


def wait_for(what, found, seconds=10):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if value := found():
            return value
        time.sleep(0.1)
    raise Failed(f"{what} did not come up")


def start_session(dir, env):
    """The nested display, then the private bus."""
    launcher = next((path for path in LAUNCHERS if os.path.exists(path)), None)
    if not launcher:
        raise Failed("at-spi-bus-launcher is not installed (at-spi2-core)")
    (dir / "wrun").mkdir(mode=0o700)
    size = [f"--width={os.environ.get('W', 1280)}", f"--height={os.environ.get('H', 1700)}"]
    log = dir / "weston.log"
    weston = start([NESTED, dir, "weston"] + size, log, env)

    def up():
        if weston.poll() is not None:
            raise Failed("the nested display did not come up")
        return "xserver listening on display :0" in log.read_text()

    wait_for("the nested display", up)
    # The accessibility bus is the only service this bus can start. Accessibility is on from its start:
    # an older one (2.52, Ubuntu 24.04) does not turn it on for a program that listens.
    (dir / "services").mkdir()
    (dir / "services/org.a11y.Bus.service").write_text(f"[D-BUS Service]\nName=org.a11y.Bus\nExec={launcher} --a11y=1\n")
    (dir / "dbus.conf").write_text(BUS.format(dir=dir))
    start(["dbus-daemon", "--nofork", f"--config-file={dir}/dbus.conf"], dir / "dbus.log", env)
    wait_for("the private bus", (dir / "bus").exists)


def quoted(text):
    """A text on one line, with nothing in it a terminal would obey."""
    return "".join(c if c.isprintable() else json.dumps(c)[1:-1] for c in json.dumps(text, ensure_ascii=False))


def lines(Atspi, node, depth=0):
    name = node.get_name() or ""
    line = f"{'  ' * depth}{node.get_role_name()} {quoted(name)}"
    # A field's value is its text; the text of the other elements is their name again.
    text = node.get_text_iface() and Atspi.Text.get_text(node, 0, -1)
    if text and text != name:
        line += f" value={quoted(text)}"
    elif number := node.get_value_iface():
        line += f" value={number.get_current_value():g}"
    if description := node.get_description():
        line += f" description={quoted(description)}"
    if id := node.get_accessible_id():
        line += f" id={quoted(id)}"
    if actions := node.get_action_iface():
        names = [actions.get_action_name(i) for i in range(actions.get_n_actions())]
        if names:
            line += f" actions={','.join(names)}"
    if states := node.get_state_set().get_states():
        line += f" states={','.join(sorted(state.value_nick for state in states))}"
    yield line
    for i in range(node.get_child_count()):
        # None: it left while the tree was read, which is read again.
        if child := node.get_child_at_index(i):
            yield from lines(Atspi, child, depth + 1)


def read(dir, env, binary, file):
    """Starts rature and prints its tree. Runs in a process of its own: libatspi may end the one it
    is in when its bus goes."""
    os.environ.clear()
    os.environ.update(env)
    import gi

    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib

    # Its bindings give the current way to name an action the mark of the old one.
    warnings.filterwarnings("ignore", "Atspi.Action.get_action_name", DeprecationWarning)

    # libatspi does not know the form of the elements' coming and going that rature's adapter sends,
    # and says so for each: the tree is read afresh each time, without them.
    def warned(domain, level, message, data):
        if "nknown signature" not in message:
            print(f"{domain}: {message}", file=sys.stderr)

    GLib.log_set_handler("atspi", GLib.LogLevelFlags.LEVEL_WARNING, warned, None)
    Atspi.init()
    # Accessibility is on while a program listens: this one does until it ends.
    listener = Atspi.EventListener.new(lambda event: None)
    listener.register("window:activate")
    app = start([NESTED, dir, "run", binary] + ([file] if file else []), dir / "rature.log", env)

    def tree():
        while GLib.MainContext.default().iteration(False):
            pass
        if app.poll() is not None:
            raise Failed(f"rature ended by itself, with code {app.returncode}")
        try:
            desktop = Atspi.get_desktop(0)
            desktop.clear_cache()
            apps = [desktop.get_child_at_index(i) for i in range(desktop.get_child_count())]
            found = [app for app in apps if app and app.get_child_count()]
            for each in found:
                each.clear_cache()
            return "\n".join(line for each in found for line in lines(Atspi, each))
        except GLib.Error:
            # An element left while it was read.
            return ""

    def settled():
        last, since, end = "", 0, time.monotonic() + PATIENCE
        while time.monotonic() < end:
            now = tree()
            if now != last:
                last, since = now, time.monotonic()
            elif now and time.monotonic() - since >= SETTLED:
                return now
            time.sleep(0.2)
        raise Failed("the window's tree never stopped changing" if last else "no window came on the accessibility bus")

    result = settled()
    if KEYS:
        subprocess.run([NESTED, dir, "run", sys.executable, HERE / "xkeys.py", *KEYS], env=env, check=True)
        result = settled()
    print(result)


def in_child(work):
    """Runs `work` in a process of its own, and gives its exit code."""
    sys.stdout.flush()
    pid = os.fork()
    if pid == 0:
        code = 1
        try:
            for each in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT, signal.SIGPIPE):
                signal.signal(each, signal.SIG_DFL)
            libc.prctl(PR_SET_PDEATHSIG, signal.SIGTERM)
            work()
            sys.stdout.flush()
            code = 0
        except Failed as error:
            print(f"a11y-tree: {error}", file=sys.stderr)
        except BaseException:
            traceback.print_exc()
        finally:
            sys.stderr.flush()
            os._exit(code)
    end = time.monotonic() + LIMIT
    while time.monotonic() < end:
        done, status = os.waitpid(pid, os.WNOHANG)
        if done:
            return os.waitstatus_to_exitcode(status)
        time.sleep(0.05)
    raise Failed(f"the tree was not read in {LIMIT} seconds")


def descendants():
    """The processes started from here, whoever started them: those whose parent left are this
    process's children (PR_SET_CHILD_SUBREAPER)."""
    children = {}
    for stat in Path("/proc").glob("[0-9]*/stat"):
        try:
            # After the name, in parentheses, which may hold anything: the state, then the parent.
            parent = stat.read_text(errors="replace").rpartition(")")[2].split()[1]
        except OSError:
            continue
        children.setdefault(int(parent), []).append(int(stat.parent.name))
    found, left = [], [os.getpid()]
    while left:
        new = children.get(left.pop(), [])
        found += new
        left += new
    return found


def close_all():
    """Ends every process started from here: asked to, then killed. Gives those still there."""
    for each, seconds in ((signal.SIGTERM, 4), (signal.SIGKILL, 4)):
        asked, end = set(), time.monotonic() + seconds
        while time.monotonic() < end:
            try:
                while os.waitpid(-1, os.WNOHANG)[0]:
                    pass
            except ChildProcessError:
                pass
            left = descendants()
            if not left:
                return []
            for pid in left:
                if pid not in asked:
                    asked.add(pid)
                    try:
                        os.kill(pid, each)
                    except ProcessLookupError:
                        pass
            time.sleep(0.05)
    return descendants()


def main():
    if len(sys.argv) > 2 or sys.argv[1:2] in (["-h"], ["--help"]):
        print(__doc__)
        return 0 if len(sys.argv) == 2 else 2
    file = os.path.realpath(sys.argv[1]) if sys.argv[1:] else None
    if file and not os.path.exists(file):
        raise Failed(f"{sys.argv[1]}: no such file or folder")
    binary = os.path.realpath(os.environ.get("RATURE_BIN") or HERE.parent / "target/release/rature")
    if not os.access(binary, os.X_OK):
        raise Failed(f"{binary}: no such program (RATURE_BIN names another)")
    if libc.prctl(PR_SET_CHILD_SUBREAPER, 1):
        raise Failed("the processes started could not be followed")
    for each in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(each, lambda number, frame: sys.exit(128 + number))
    # In /tmp whatever TMPDIR says: a socket's path is 107 bytes at most.
    dir = Path(tempfile.mkdtemp(prefix="rature-a11y.", dir="/tmp"))
    code = 1
    try:
        env = private_env(dir)
        start_session(dir, env)
        code = in_child(lambda: read(dir, env, binary, file))
    except Failed as error:
        print(f"a11y-tree: {error}", file=sys.stderr)
    finally:
        for each in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
            signal.signal(each, signal.SIG_IGN)
        left = close_all()
        if code:
            for log in sorted(dir.glob("*.log")):
                for line in log.read_text(errors="replace").splitlines()[-10:]:
                    print(f"{log.name}: {line}", file=sys.stderr)
        shutil.rmtree(dir, ignore_errors=True)
        if left:
            print(f"a11y-tree: still running: {left}", file=sys.stderr)
            code = 1
    return code


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Failed as error:
        sys.exit(f"a11y-tree: {error}")
