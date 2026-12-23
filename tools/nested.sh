#!/usr/bin/env bash
# Starts a nested headless Weston (with Xwayland), and the programs shown in it, kept off the
# desktop's X display. The only way Weston is started here, a trial script's too: with no lock for
# the desktop's display :0, and no abstract socket, Weston takes :0, replaces its socket
# /tmp/.X11-unix/X0, and removes it when it stops.
# usage: tools/nested.sh DIR weston [option]...  Weston, its XDG_RUNTIME_DIR DIR/wrun (made before)
#                                                and its Wayland socket wl-rature
#        tools/nested.sh DIR run PROGRAM [argument]...  a program on that Weston's X display
# DIR: a folder of the caller's own, new for each Weston. The caller waits for "xserver listening on
# display :0" on the output of the first form, and stops if it ended without.
# RENDERER: Weston's renderer, pixman by default.
#
# Weston has a /tmp and a network of its own (abstract sockets go with the network), so its display
# is always :0, whatever the desktop's. Its X socket is in DIR/x11, which `run` puts in place of
# /tmp/.X11-unix, for that program alone: it cannot reach the desktop's display, nor the network.
# The rest of what it sees is the machine's. Where this cannot be set up, nothing is started.
# needs: bwrap (bubblewrap), allowed to make user namespaces.
set -eu
die() {
  echo "nested: $1: nothing was started" >&2
  exit 1
}
[ $# -ge 2 ] || die "usage: tools/nested.sh DIR weston|run ..."
dir=$(realpath "$1") what=$2 sockets=/tmp/.X11-unix
shift 2
command -v bwrap >/dev/null || die "bwrap (bubblewrap) is needed to keep Weston off the desktop's X display"
# bwrap would make it, in the desktop's /tmp.
[ -d "$sockets" ] || die "$sockets is not there to be put aside"
private=(bwrap --die-with-parent --unshare-net --dev-bind / /)
case $what in
  weston)
    mkdir -m 700 "$dir/x11" || die "$dir has served another Weston"
    private+=(--tmpfs /tmp --bind "$dir" "$dir" --bind "$dir/x11" "$sockets" --setenv XDG_RUNTIME_DIR "$dir/wrun")
    "${private[@]}" true || die "bwrap cannot keep Weston off the desktop's X display (are user namespaces allowed?)"
    # Weston 13 (Ubuntu 24.04) has no seat to fake.
    seat=$(weston --help | grep -o -m 1 -e --fake-seat || true)
    exec "${private[@]}" weston --backend=headless --renderer="${RENDERER:-pixman}" --xwayland --shell=kiosk --debug \
      --socket=wl-rature ${seat:+"$seat"} "$@"
    ;;
  run) exec "${private[@]}" --bind "$dir/x11" "$sockets" --setenv DISPLAY :0 --unsetenv XAUTHORITY "$@" ;;
  *) die "$what: weston or run" ;;
esac
