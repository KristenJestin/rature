#!/usr/bin/env bash
# Checks the Angular commit convention the version is computed from (AGENTS.md, "Commits";
# docs/releases.md, "The version"):
#   tools/commit-message.sh <file>              one message: its first line not a comment (a
#                                               commit-msg hook, a pull request's title)
#   tools/commit-message.sh --range <a..b|sha> [<rev-list argument>...]
#                                               every commit git rev-list gives for them
# `<type>(<scope>): <subject>`: a type of AGENTS.md's list, a scope always (its list there is a
# guide, not a closed one: any lowercase word with digits and dashes), `!` for a breaking change,
# and a subject that starts lowercase and ends without a period.
set -euo pipefail

TYPES='feat|fix|refactor|perf|style|test|docs|chore|build|ci'
PATTERN="^($TYPES)\([a-z0-9]+(-[a-z0-9]+)*\)!?: ([^A-Z. ]|[^A-Z ].*[^. ])$"

check() { # <subject> <where>
  local subject=$1 where=$2
  # What git writes itself, and a squash's or a pick's own marks, are not a commit's subject.
  case "$subject" in Merge\ * | Revert\ * | fixup!* | squash!* | amend!*) return 0 ;; esac
  if ! [[ $subject =~ $PATTERN ]]; then
    echo "$where: \"$subject\" is not <type>(<scope>): <subject> (types: ${TYPES//|/, }; the scope required, lowercase; the subject starting lowercase, no final period)" >&2
    return 1
  fi
}

if [ "${1:-}" = --range ]; then
  : "${2:?commit-message.sh: --range needs a range or a commit}"
  shift
  # Read whole first: a range git refuses fails the check, rather than checking nothing.
  commits=$(git rev-list "$@")
  status=0
  while read -r sha; do
    [ -n "$sha" ] || continue
    check "$(git log -1 --format=%s "$sha")" "${sha:0:12}" || status=1
  done <<<"$commits"
  exit "$status"
fi

file=${1:?commit-message.sh: a file holding the message, or --range <range>}
subject=$(grep -v '^#' "$file" | head -n 1 || true)
check "$subject" "${file##*/}"
