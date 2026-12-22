#!/usr/bin/env bash
# The notices of a build, on the standard output (docs/releases.md, "The archive"). The first: the
# crates under the MPL-2.0 built into the binary, Servo and its own most of them, the version and
# the source of each, where Rature's own changes are, and the licence's text. The crates are those
# Cargo.lock builds for Linux x86_64, each with the licence its own manifest names: nothing here
# is a list to keep. With --dependencies, the second: every crate built in and Rust's own library,
# with their licences' texts (tools/licences.py). With --crates, the crates alone, as `cargo tree`
# gives them.
#   tools/notice.sh [--dependencies] <version>
#   tools/notice.sh --crates
set -euo pipefail

what=mpl
case "${1:-}" in --dependencies | --crates) what=${1#--} && shift ;; esac
[ "$what" = crates ] || version=${1:?notice.sh: the version}
root=$(cd "$(dirname "$0")/.." && pwd)
repository=https://github.com/KristenJestin/rature

# `<crate> v<version> [(proc-macro)] [(<folder>)]|<licence>|<repository>`, a crate once. The macros
# are kept, as what they write is compiled in; what only runs at build time is not.
crates=$("${CARGO:-cargo}" tree --manifest-path "$root/Cargo.toml" --package rature --locked \
  --edges normal --target x86_64-unknown-linux-gnu --prefix none --format '{p}|{l}|{r}' |
  sed 's/ (\*)$//' | LC_ALL=C sort -u)

unnamed=$(awk -F '|' '$2 == "" { print $1 }' <<<"$crates")
if [ -n "$unnamed" ]; then
  echo "notice.sh: these crates name no licence in their manifest: $unnamed" >&2
  exit 1
fi

case "$what" in
  crates)
    printf '%s\n' "$crates"
    exit
    ;;
  dependencies)
    # Its own failure is this script's: `exec` leaves nothing to run after it.
    exec python3 -I "$root/tools/licences.py" "$version" <<<"$crates"
    ;;
esac

# Under the MPL: not a crate that only offers it as one of several (`MIT OR Apache-2.0 OR
# MPL-2.0`), which is taken under another.
covered=$(awk -F '|' '$2 ~ /MPL/ && ($2 ~ / AND / || $2 !~ / OR |\//)' <<<"$crates")
if ! grep -q '^servo v' <<<"$covered"; then
  echo "notice.sh: Servo is not among the crates under the MPL: the list is not to be trusted" >&2
  exit 1
fi

cat <<EOF
THIRD-PARTY NOTICE: RATURE $version

Rature is under the GNU Affero General Public License, version 3 only (LICENSE). Its binary also
holds the components below, which are under the Mozilla Public License, version 2.0 (MPL-2.0),
whose text ends this file. Servo, the engine that draws HTML pages, is most of them. The components
under other licences are in LICENSE-dependencies.txt.

The MPL-2.0 gives you the right to the source code of these components. It is available, free of
charge, at the address given for each: the very version built into this binary, as published on
crates.io, Rust's package registry. A .crate file is a .tar.gz archive.

SpiderMonkey, Servo's JavaScript engine, is in mozjs_sys, in its folder mozjs/. That crate links
the library Servo's project built from it (https://github.com/servo/mozjs/releases), or builds it.

RATURE'S MODIFICATIONS

The components from crates.io are built as published: Rature changes none of their files. What
Rature adds or changes under the MPL-2.0 is listed under "In Rature's repository", with its
source. All of Rature's source, its patches to components under other licences (patches/) included,
is at the tag v$version of
$repository
or at the commit that "rature --version" prints.

IN RATURE'S REPOSITORY

EOF

awk -F '|' -v root="$root/" -v base="$repository/tree/v$version/" '
  {
    split($1, crate, " ")
    at = index($1, "(" root)
    if (!at) next
    folder = substr($1, at + 1 + length(root))
    sub(/\).*/, "", folder)
    printf "%s %s (%s)\n  source: %s%s\n", crate[1], substr(crate[2], 2), $2, base, folder
  }' <<<"$covered"

printf '\nFROM CRATES.IO\n\n'
awk -F '|' -v root="$root/" '
  index($1, "(" root) { next }
  {
    split($1, crate, " ")
    # A crate of a git repository or of another folder is not on crates.io: its address would lie.
    if ($1 ~ /\((\/|[a-z+]+:\/\/)/) { print "notice.sh: no source known for " $1 >"/dev/stderr"; exit 1 }
    number = substr(crate[2], 2)
    printf "%s %s (%s)\n  source: https://static.crates.io/crates/%s/%s-%s.crate\n", crate[1], number, $2, crate[1], crate[1], number
    if ($3 != "") printf "  project: %s\n", $3
  }' <<<"$covered"

printf '\nMOZILLA PUBLIC LICENSE, VERSION 2.0\n\n'
cat "$root/packaging/MPL-2.0.txt"
