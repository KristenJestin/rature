#!/usr/bin/env bash
# The changelog of a release (docs/releases.md): the Angular commits since the last release
# (tools/version.sh) up to `--at` (HEAD by default), or of the range given, grouped by type,
# oldest first, in the commits' own words and language. A stable release's is the dev commits
# between the previous stable tag and the commit of dev it releases; on a stable line
# (`--branch stable/X.Y`), the line's commits since its previous tag.
#   tools/changelog.sh [--at <rev>] [--branch <name>] | <range>
set -euo pipefail

range= at=HEAD branch=
case "${1:-}" in
  "" | --at | --branch)
    while [ $# -gt 0 ]; do
      case "$1" in
        --at) at=${2:?changelog.sh: --at needs a commit} ;;
        --branch) branch=${2:?changelog.sh: --branch needs a name} ;;
        *)
          echo "changelog.sh: unknown argument $1" >&2
          exit 2
          ;;
      esac
      shift 2
    done
    args=(base --at "$at")
    if [ -n "$branch" ]; then args+=(--branch "$branch"); fi
    read -r _ since <<<"$("$(dirname "$0")/version.sh" "${args[@]}")" || true
    range=$at
    if [ -n "${since:-}" ]; then range="$since..$at"; fi
    ;;
  *) range=$1 ;;
esac

ANGULAR='^([a-z]+)(\(([a-z0-9-]+)\))?(!)?: (.*)$'
FOOTER=$'(^|\n)BREAKING[ -]CHANGE: '
# First parents only: the build's own line, a merge being one commit of it (docs/releases.md).
breaking= features= fixes= performance= other=
while IFS= read -r -d '' message; do
  subject=${message%%$'\n'*}
  [[ $subject =~ $ANGULAR ]] || continue
  type=${BASH_REMATCH[1]} scope=${BASH_REMATCH[3]} bang=${BASH_REMATCH[4]} text=${BASH_REMATCH[5]}
  line="- $text"
  if [ -n "$scope" ]; then line="- **$scope**: $text"; fi
  if [ -n "$bang" ] || [[ $message =~ $FOOTER ]]; then breaking+="$line"$'\n'; fi
  case "$type" in
    feat) features+="$line"$'\n' ;;
    fix) fixes+="$line"$'\n' ;;
    perf) performance+="$line"$'\n' ;;
    *) other+="$line"$'\n' ;;
  esac
done < <(git log -z --first-parent --no-merges --reverse --format=%B "$range")

first=1
section() { # <title> <lines>
  [ -n "$2" ] || return 0
  if [ "$first" -eq 0 ]; then echo; fi
  first=0
  printf '### %s\n\n%s' "$1" "$2"
}
section "Breaking changes" "$breaking"
section "Features" "$features"
section "Fixes" "$fixes"
section "Performance" "$performance"
section "Other changes" "$other"
