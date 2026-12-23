#!/usr/bin/env bash
# Checks a packaged archive (tools/package.sh) before it is published: it holds the third-party
# notice, which names the Servo of Cargo.lock and gives the licence's text; and each library its
# binary needs to start is named in the README's requirements, but for the C library's own.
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

requirements=$(sed -n '/^Requirements:$/,/^It downloads/p' "$root/README.md")
needed=$(readelf -d "$work/rature" | sed -n 's/.*(NEEDED).*\[\(.*\)\]$/\1/p')
[ -n "$needed" ] || fail "no library read from the binary"
for library in $needed; do
  case "$library" in libc.so.* | libm.so.* | ld-linux-*) continue ;; esac
  grep -qF "\`${library%%.so*}\`" <<<"$requirements" ||
    fail "the binary needs $library to start, which the README's requirements do not name"
done
echo "The README names the libraries the binary needs to start:" $needed
