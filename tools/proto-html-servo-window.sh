#!/usr/bin/env bash
# The Servo prototype's window, end to end, on CI: Rature (built with html-view) opens an HTML
# file in a nested headless Weston (with Xwayland, as tools/capture.sh does), `r` shows its page
# rendered, a click on the page's button; a screenshot after each step. Last, `q` with the page
# shown: Rature must stop Servo and exit 0, where it used to end on a segmentation fault.
# Exits 1 when it does not.
# usage: tools/proto-html-servo-window.sh <rature> <page.html> <out-folder>
# needs: weston (with Xwayland), weston-screenshooter, dbus-daemon, python3, libXtst.
set -u
here=$(cd "$(dirname "$0")" && pwd)
BIN=$(realpath "$1"); FILE=$(realpath "$2"); OUT=$(realpath -m "$3")
W=${W:-1280}; H=${H:-900}
mkdir -p "$OUT"
D=$(mktemp -d /tmp/rature-window.XXXX)
mkdir -p "$D"/{home,runtime,wrun,state,config,cache}; chmod 700 "$D"/*
cleanup() {
  kill "${APID:-}" "${WPID:-}" 2>/dev/null
  [ -f "$D/dbus.pid" ] && kill "$(cat "$D/dbus.pid")" 2>/dev/null
  sleep 1
}
trap cleanup EXIT
export HOME=$D/home XDG_RUNTIME_DIR=$D/runtime XDG_STATE_HOME=$D/state XDG_CONFIG_HOME=$D/config \
  XDG_CACHE_HOME=$D/cache
unset WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS

# --debug lets weston-screenshooter take its screenshots. Weston 13 (Ubuntu 24.04) has no
# --fake-seat, which tools/capture.sh gives a newer one.
XDG_RUNTIME_DIR=$D/wrun weston --backend=headless --renderer=pixman --xwayland --shell=kiosk \
  --debug --socket=wl-rature --width=$W --height=$H >"$D/weston.log" 2>&1 &
WPID=$!
for _ in $(seq 50); do grep -q 'xserver listening on display' "$D/weston.log" && break; sleep 0.2; done
DISP=$(grep -o 'listening on display :[0-9]*' "$D/weston.log" | head -1 | grep -o ':[0-9]*')
if [ -z "$DISP" ]; then echo "no Xwayland display"; tail -n 30 "$D/weston.log"; exit 1; fi
cat >"$D/dbus.conf" <<CONF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path=$D/bus</listen><policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
CONF
dbus-daemon --config-file="$D/dbus.conf" --fork --print-pid >"$D/dbus.pid"
export DBUS_SESSION_BUS_ADDRESS=unix:path=$D/bus

shot() {
  rm -f "$D"/wayland-screenshot*.png
  (cd "$D" && XDG_RUNTIME_DIR=$D/wrun WAYLAND_DISPLAY=wl-rature weston-screenshooter >/dev/null 2>&1)
  cp "$D"/wayland-screenshot*.png "$OUT/$1.png" 2>/dev/null && echo "shot $1" || echo "no shot $1"
}
keys() { DISPLAY=$DISP python3 "$here/xkeys.py" "$@"; }

DISPLAY=$DISP RATURE_FOREGROUND=1 GPUI_SERVO_TIMING=1 GPUI_SERVO_DEBUG=1 "$BIN" "$FILE" >"$OUT/app.log" 2>&1 &
APID=$!
sleep "${WAIT:-6}"
shot 1-source
# A click on Rature's bar, which does nothing there, gives the window X's keyboard focus first:
# without it the first key can be lost.
keys "click:$((W / 2)),20"
sleep 1
keys r
sleep 8
shot 2-rendered
# The page's button, at the right of its header, under Rature's bar (44 px).
keys "click:$((W - 90)),$((44 + 34))"
sleep 3
shot 3-clicked
keys "click:$((W / 2)),$((44 + 100))" a b c
sleep 2
shot 4-typed
# X's keysym is `Escape`: `escape` names no key.
keys Escape r
sleep 2
shot 5-source-again
# The page shown again, the keyboard given back, then Rature quit as its user quits it.
keys r
sleep 3
shot 6-rendered-again
keys Escape q
for _ in $(seq 60); do kill -0 "$APID" 2>/dev/null || break; sleep 0.5; done
if kill -0 "$APID" 2>/dev/null; then
  echo "EXIT rature still running 30 s after q"
  status=1
else
  wait "$APID"; code=$?; APID=
  echo "EXIT rature ended with status $code"
  status=$((code != 0))
fi
echo "--- weston"; tail -n 15 "$D/weston.log"
exit "$status"
