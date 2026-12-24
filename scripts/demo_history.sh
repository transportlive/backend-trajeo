#!/usr/bin/env bash
# Development only: makes 30 days of synthetic history that end where the
# recordings start, in data/demo. See examples/demo_history.rs.
# usage: demo_history.sh <timetable.bin> <end, unix time>
# The timetable is DATA_DIR/timetables/network.bin of a server. Only the carriers
# that publish delays get statistics, and measured positions a history.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$root/data"
cp "$1" "$root/data/demo-timetable.bin"
trap 'rm -f "$root/data/demo-timetable.bin"' EXIT
"$root/scripts/dev.sh" cargo run --release --example demo_history \
  data/demo-timetable.bin data "$2"
