#!/usr/bin/env bash
# The builds and measures of the Servo prototype (`.github/workflows/proto-html-servo.yml`).
# Each build is timed and its binary weighed; a failure's compiler errors become annotations,
# which GitHub's API serves without a sign-in, where a job's log needs one.
# usage: tools/proto-html-servo.sh build off|on
#        tools/proto-html-servo.sh annotate <log>
# PROTO_OUT: where the binaries, the logs and `measures.txt` go ($RUNNER_TEMP/proto by default).
set -euo pipefail

out=${PROTO_OUT:-${RUNNER_TEMP:-/tmp}/proto}
mkdir -p "$out"

# Each `error` block of a cargo log, up to the next error or warning, as one annotation, cargo's
# progress lines left out: at most 20 of them, each cut at 6000 characters (GitHub keeps no
# more). A build script's failure keeps its end, where its error is.
annotate() {
  awk '
    function flush() {
      if (!inb) return
      if (length(b) > 6000) b = substr(b, 1, 1500) "\n[...]\n" substr(b, length(b) - 4400)
      gsub(/%/, "%25", b); gsub(/\r/, "%0D", b); gsub(/\n/, "%0A", b)
      print "::error::" b
      inb = 0
    }
    /^(error|warning)(\[|:)/ { flush(); if ($0 ~ /^error/ && n < 20) { b = $0; inb = 1; n++ }; next }
    /^ +(Compiling|Downloaded|Downloading|Fresh|Checking|Building|Finished|Running) / { next }
    inb { b = b "\n" $0 }
    END { flush() }
  ' "$1"
}

build() {
  local which=$1 features=()
  [ "$which" = on ] && features=(--features html-view)
  local start=$SECONDS status=0
  cargo build --release --locked "${features[@]}" 2>&1 | tee "$out/build-$which.log" || status=$?
  local took=$((SECONDS - start))
  if [ "$status" -ne 0 ]; then
    annotate "$out/build-$which.log"
    echo "::error title=build $which::failed after ${took}s"
    exit "$status"
  fi
  cp target/release/rature "$out/rature-$which"
  local size
  size=$(stat -c %s "$out/rature-$which")
  echo "::notice title=build $which::${took} s; binary $((size / 1024 / 1024)) MiB ($size bytes)"
  echo "$which $took $size" >> "$out/measures.txt"
}

# A file as one annotation of `level` (notice, warning, error), its end kept when it is long.
note() {
  local level=$1 title=$2 body
  body=$(tail -c 60000 "$3" | sed 's/%/%25/g; s/\r/%0D/g' | awk 'BEGIN { ORS = "%0A" } { print }')
  echo "::$level title=$title::$body"
}

case "${1:-}" in
  build) build "$2" ;;
  annotate) annotate "$2" ;;
  note) note "$2" "$3" "$4" ;;
  *) echo "usage: $0 build off|on | annotate <log> | note <level> <title> <file>" >&2; exit 2 ;;
esac
