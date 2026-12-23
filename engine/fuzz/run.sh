#!/bin/sh
# Fuzzes one reader: run.sh READER [SECONDS], where READER is html, css, png, jpeg, gif,
# data, address, encoding, gzip, answer, picture, network or page, for 5 minutes by default,
# on JOBS processors (all of them by default). New inputs go to corpus/ and a crash or hang to
# artifacts/, which makes it fail. See README.md.
set -eu

reader=${1:?usage: run.sh html|css|png|jpeg|gif|data|address|encoding|gzip|answer|picture|network|page [SECONDS]}
seconds=${2:-300}
jobs=${JOBS:-$(nproc)}
cd "$(dirname "$0")"

crashes="../tests/crashes/$reader"
# Long inputs mostly repeat themselves and make each try slower. Our own code
# may not use `unsafe`, so the HTML and CSS readers can only panic or hang, and
# run several times faster without the address sanitizer. The PNG decoder is
# other people's code with `unsafe` in it, so it keeps that.
case $reader in
  html) longest=2048 sanitizer=none seeds='../pages ../tests/wpt-tree' ;;
  css) longest=1024 sanitizer=none seeds='../pages ../tests/css-parsing' ;;
  png) longest=4096 sanitizer=address seeds='../pages' ;;
  # Both decoders refuse `unsafe`. The sanitizer still costs little here, as most of the
  # time goes into the picture, and would show a mistake in how they are built.
  jpeg) longest=4096 sanitizer=address seeds='../pages ../tests/edge-pictures' ;;
  gif) longest=2048 sanitizer=address seeds='../pages ../tests/edge-pictures' ;;
  # What comes after "data:" in an address: our own code.
  data) longest=1024 sanitizer=none seeds= ;;
  # Other people's code too. Its seeds are the crash tests.
  address) longest=512 sanitizer=address seeds= ;;
  # Text in any encoding goes through "encoding_rs", other people's code as well. What a
  # page declares counts for longer within its first 1,024 bytes, so inputs are longer.
  encoding) longest=3072 sanitizer=address seeds= ;;
  # What unpacks gzip has no `unsafe` but for its sums. A longer file could grow so large
  # that each try would take seconds.
  gzip) longest=512 sanitizer=address seeds= ;;
  # And here: "ureq" and what it reads HTTP with.
  answer)
    longest=4096 sanitizer=address seeds=
    crashes=../../fetching/tests/crashes/answer
    ;;
  # How the browser knows a picture: our own code, which looks at the first few bytes.
  picture)
    longest=64 sanitizer=none seeds=
    crashes=../../request-rules/tests/crashes/picture
    ;;
  # What the browser hears from its network process: our own code too.
  network)
    longest=2048 sanitizer=none seeds=
    crashes=../../page-bridge/tests/crashes/network
    ;;
  # And what it hears from its page processes.
  page)
    longest=2048 sanitizer=none seeds=
    crashes=../../page-bridge/tests/crashes/page
    ;;
  *) echo "run.sh: no reader called $reader" >&2; exit 2 ;;
esac

mkdir -p "corpus/$reader"
# 10 seconds count as a hang, as in the layout tests. With several processes
# libFuzzer would go on after a hang or running out of memory.
# shellcheck disable=SC2086 # the seeds are several folders
cargo fuzz run --fuzz-dir . --sanitizer "$sanitizer" --jobs "$jobs" "$reader" \
  "corpus/$reader" "$crashes" $seeds -- \
  -max_total_time="$seconds" -timeout=10 -ignore_timeouts=0 -ignore_ooms=0 -max_len="$longest" \
  -dict="dictionaries/$reader.txt"
# What breaks the engine already among the seeds or the corpus is left in
# artifacts/ too, but does not make libFuzzer fail.
if [ -n "$(ls -A "artifacts/$reader" 2>/dev/null)" ]; then
  echo "run.sh: there are crashes or hangs in engine/fuzz/artifacts/$reader/" >&2
  exit 1
fi
# Keep only the inputs that reach something no other one does, so that the next
# run spends its time on new ones.
cargo fuzz cmin --fuzz-dir . --sanitizer "$sanitizer" "$reader" "corpus/$reader"
