#!/usr/bin/env bash
# Checks the Angular commit convention the version is computed from (AGENTS.md, "Commits";
# docs/releases.md, "The version"):
#   tools/commit-message.sh <file>              one message: its first line not a comment (a
#                                               commit-msg hook, a pull request's title)
#   tools/commit-message.sh --range <a..b|sha> [<rev-list argument>...]
#                                               every commit git rev-list gives for them
# `<type>(<scope>): <subject>`: a type of AGENTS.md's list, a scope of its closed list always, `!`
# for a breaking change, and a subject that starts lowercase, ends without a period, and holds 72
# characters at most.
set -euo pipefail

TYPES='feat|fix|refactor|perf|style|test|docs|chore|build|ci'
# The scopes are the ones AGENTS.md lists (its "- Scopes:" line, which may run on over the next
# indented lines): one list, read where people read it, so that it cannot drift from this check.
AGENTS="$(dirname "${BASH_SOURCE[0]}")/../AGENTS.md"
SCOPES=$(awk '/^- Scopes:/ {on=1; print; next} on && /^  / {print; next} {on=0}' "$AGENTS" | grep -o '`[a-z0-9-]*`' | tr -d '`' | paste -sd'|')
[ -n "$SCOPES" ] || {
  echo "commit-message.sh: no scopes found in $AGENTS (its \"- Scopes:\" line)" >&2
  exit 1
}
PATTERN="^($TYPES)\(($SCOPES)\)!?: ([^A-Z. ]|[^A-Z ].*[^. ])$"

check() { # <subject> <where>
  local subject=$1 where=$2
  # What git writes itself, and a squash's or a pick's own marks, are not a commit's subject.
  case "$subject" in Merge\ * | Revert\ * | fixup!* | squash!* | amend!*) return 0 ;; esac
  if ! [[ $subject =~ $PATTERN ]]; then
    echo "$where: \"$subject\" is not <type>(<scope>): <subject> (types: ${TYPES//|/, }; scopes: ${SCOPES//|/, }, AGENTS.md's list; the scope required; the subject starting lowercase, no final period)" >&2
    return 1
  fi
  if [ "${#subject}" -gt 72 ]; then
    echo "$where: the subject is ${#subject} characters, 72 at most" >&2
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
