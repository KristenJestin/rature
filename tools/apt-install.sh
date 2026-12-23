#!/usr/bin/env bash
# Install apt packages on a GitHub runner, a slow or failing mirror costing minutes, never the job:
#   tools/apt-install.sh <package>...
#
# The runner's image lists its mirrors in /etc/apt/apt-mirrors.txt, the first one preferred. apt goes
# to the next one when a mirror fails, never when it is slow. So the download has a limit of its own:
# past it, or failing, the first mirror is taken off the list and the download goes on from the
# others, what was fetched already kept. Then the packages are installed, with no network. apt checks
# the archive's signature whatever the mirror. For CI only: it changes the machine's apt mirrors.
set -euo pipefail

[ $# -gt 0 ] || { echo "usage: tools/apt-install.sh <package>..." >&2; exit 2; }

mirrors=/etc/apt/apt-mirrors.txt
# In seconds; with the installation (about 20 s), below the `timeout-minutes` of the steps in ci.yml.
# A download takes about 15 s from a mirror that is well.
first=120
fallback=300

hosts() { sed -nE 's#^[a-z]+://([^/]+)/.*#\1#p' "$mirrors" 2> /dev/null || true; }

# The time left before `end`, for one command. Nothing is being installed when it is cut.
within() {
  local left=$((end - SECONDS))
  [ "$left" -gt 0 ] || return 124
  sudo timeout -k 10 "$left" "$@"
}

download() {
  end=$((SECONDS + $1))
  shift
  # An index not fetched is a mere warning of `update`: the download says whether it was needed.
  within apt-get update && within apt-get install -y --download-only "$@"
}

if ! download "$first" "$@"; then
  slow=$(hosts | head -n 1)
  if [ "$(hosts | wc -l)" -gt 1 ]; then sudo sed -i 1d "$mirrors"; fi
  others=$(hosts | paste -sd ' ')
  echo "::warning::The apt mirror ${slow:-of this runner} failed, or took more than $first s: trying ${others:-it again}."
  if ! download "$fallback" "$@"; then
    echo "::error::The packages could not be downloaded: the apt mirror ${slow:-of this runner} failed or took more than $first s, then ${others:-the same one} failed or took more than $fallback s. Nothing of Rature was checked by this job: run it again (docs/releases.md, \"When apt's mirror is slow\")."
    exit 1
  fi
fi
sudo apt-get install -y --no-download "$@"
