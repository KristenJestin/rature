#!/usr/bin/env bash
# Captures rature's window on a file, in a nested headless Weston (with Xwayland: GPUI needs a
# seat) and a private bus, never the user's session (tools/nested.sh). Prints the start-up timing.
# usage: tools/capture.sh <file-or-folder> <out.png>; an empty first argument ("") starts it with
# nothing open, on its start page.
# STATE: a folder copied in as $XDG_STATE_HOME/rature (what was read before, say).
# KEYS: keys typed into the window once it is up, as tools/xkeys.py takes them ("j j shift+g").
# THEN: a shell command run afterwards (a change to the file, say).
# RENDERER: Weston's renderer, pixman by default (with gl, weston-screenshooter writes the image
# upside down).
# needs: weston (with Xwayland), bwrap (bubblewrap), weston-screenshooter, dbus-daemon, ImageMagick.
set -u
here=$(cd "$(dirname "$0")" && pwd)
BIN=${RATURE_BIN:-$here/../target/release/rature}
FILE=; [ -n "$1" ] && FILE=$(realpath "$1"); OUT=$(realpath -m "$2")
W=${W:-1280}; H=${H:-1700}
D=$(mktemp -d /tmp/rature-capture.XXXX)
mkdir -p "$D"/{home,runtime,wrun,state,config}; chmod 700 "$D"/*
# OMARCHY=1: a copy of the current Omarchy theme, read-only, so the capture shows it.
if [ -n "${OMARCHY:-}" ]; then
  mkdir -p "$D/state/omarchy/current/theme"
  cp "${XDG_STATE_HOME:-$HOME/.local/state}/omarchy/current/theme/colors.toml" "$D/state/omarchy/current/theme/"
fi
cleanup() {
  kill "${APID:-}" "${WPID:-}" 2>/dev/null
  [ -f "$D/dbus.pid" ] && kill "$(cat "$D/dbus.pid")" 2>/dev/null
  sleep 1
  [ -n "${KEEP:-}" ] || rm -rf "$D"
}
trap cleanup EXIT
export HOME=$D/home XDG_RUNTIME_DIR=$D/runtime XDG_STATE_HOME=$D/state XDG_CONFIG_HOME=$D/config
unset DISPLAY WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS

[ -n "${STATE:-}" ] && cp -r "$STATE" "$D/state/rature"
"$here/nested.sh" "$D" weston --width="$W" --height="$H" >"$D/weston.log" 2>&1 &
WPID=$!
up() { grep -q 'xserver listening on display :0' "$D/weston.log"; }
for _ in $(seq 50); do up || ! kill -0 "$WPID" 2>/dev/null && break; sleep 0.2; done
if ! up; then
  tail -n 10 "$D/weston.log" >&2
  echo "capture: the nested display did not come up" >&2
  exit 1
fi
cat >"$D/dbus.conf" <<CONF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path=$D/bus</listen><policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
CONF
dbus-daemon --config-file="$D/dbus.conf" --fork --print-pid >"$D/dbus.pid"
export DBUS_SESSION_BUS_ADDRESS=unix:path=$D/bus

RATURE_TIMING=1 "$here/nested.sh" "$D" run "$BIN" ${FILE:+"$FILE"} >"$D/app.log" 2>&1 &
APID=$!
sleep ${WAIT:-3}
[ -n "${KEYS:-}" ] && "$here/nested.sh" "$D" run python3 "$here/xkeys.py" $KEYS && sleep 1
[ -n "${THEN:-}" ] && sh -c "$THEN" && sleep 2
(cd "$D" && XDG_RUNTIME_DIR=$D/wrun WAYLAND_DISPLAY=wl-rature weston-screenshooter >/dev/null 2>&1)
cat "$D/app.log"; echo "dir: $D"

magick "$D"/wayland-screenshot*.png -strip "$OUT" && echo "wrote $OUT"
