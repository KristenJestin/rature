#!/usr/bin/env bash
# Checks a packaged archive (tools/package.sh) before it is published: it holds the third-party
# notice, which names the Servo of Cargo.lock and gives the licence's text; the licences of the
# dependencies, which name every crate of Cargo.lock built in, each with its texts; and each library
# its binary needs to start is named in the README's requirements, but for the C library's own.
#   tools/check-package.sh <archive>
set -euo pipefail

archive=${1:?check-package.sh: the archive}
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail() {
  echo "check-package.sh: $*" >&2
  exit 1
}

tar -xzf "$archive" -C "$work" --strip-components=1

notice="$work/LICENSE-third-party.txt"
[ -s "$notice" ] || fail "$archive holds no LICENSE-third-party.txt"
servo=$(awk '$0 == "name = \"servo\"" { getline; gsub(/"/, "", $3); print $3 }' "$root/Cargo.lock")
grep -qF "source: https://static.crates.io/crates/servo/servo-$servo.crate" "$notice" ||
  fail "the notice does not say where the source of Servo $servo is"
grep -qxF "$(tail -n 1 "$root/packaging/MPL-2.0.txt")" "$notice" ||
  fail "the notice does not give the text of the MPL-2.0"
echo "The notice names $(grep -c '^  source: ' "$notice") components, Servo $servo among them."

licences="$work/LICENSE-dependencies.txt"
[ -s "$licences" ] || fail "$archive holds no LICENSE-dependencies.txt"
listed=$(sed '/^TEXTS$/,$d' "$licences")
# `name v1.2.3 ...|licence|...` is `name 1.2.3 (licence)` there. Rature's own crate is not one.
built=$("$root/tools/notice.sh" --crates | awk -F '|' -v root="$root" '
  index($1, "(" root ")") { next }
  { split($1, crate, " "); printf "%s %s (%s)\n", crate[1], substr(crate[2], 2), $2 }')
[ -n "$built" ] || fail "no crate read from Cargo.lock"
missing=$(grep -vxFf <(printf '%s\n' "$listed") <<<"$built" || true)
[ -z "$missing" ] || fail "LICENSE-dependencies.txt does not name these crates built in: $missing"
grep -q "^Rust's standard library " <<<"$listed" ||
  fail "LICENSE-dependencies.txt does not name Rust's standard library"
# Each component says where its text is, and each number it gives is a text of the second part.
wrong=$(awk '
  function done() { if (name != "" && !told) print name " has no text" }
  FNR == NR { if (/^\[[0-9]+\]$/) given[substr($0, 2, length($0) - 2)] = 1; next }
  /^TEXTS$/ { exit }
  /^COMPONENTS$/ { inside = 1; next }
  !inside || /^$/ { next }
  /^[^ ]/ { done(); name = $0; told = 0; next }
  /^  MPL-2.0: / { told = 1 }
  /^  texts: / {
    told = 1
    count = split(substr($0, 10), numbers, ", ")
    for (i = 1; i <= count; i++) if (!(numbers[i] in given)) print name " names the text " numbers[i] ", which is not there"
  }
  END { done() }' "$licences" "$licences")
[ -z "$wrong" ] || fail "LICENSE-dependencies.txt: $wrong"
echo "The licences of the $(wc -l <<<"$built") crates built in are there, in $(grep -c '^\[[0-9]*\]$' "$licences") texts."

requirements=$(sed -n '/^Requirements:$/,/^It downloads/p' "$root/README.md")
needed=$(readelf -d "$work/rature" | sed -n 's/.*(NEEDED).*\[\(.*\)\]$/\1/p')
[ -n "$needed" ] || fail "no library read from the binary"
for library in $needed; do
  case "$library" in libc.so.* | libm.so.* | ld-linux-*) continue ;; esac
  grep -qF "\`${library%%.so*}\`" <<<"$requirements" ||
    fail "the binary needs $library to start, which the README's requirements do not name"
done
echo "The README names the libraries the binary needs to start:" $needed
