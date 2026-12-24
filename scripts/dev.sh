#!/usr/bin/env bash
# Runs cargo inside Docker, so that no Rust toolchain is needed on the host.
# Usage: scripts/dev.sh cargo test
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
tty=()
if [ -t 0 ] && [ -t 1 ]; then tty=(-it); fi
exec docker run --rm ${tty[@]+"${tty[@]}"} \
  -v "$root":/app \
  -v bus-cargo-registry:/usr/local/cargo/registry \
  -v bus-target:/target \
  -e CARGO_TARGET_DIR=/target \
  -w /app \
  "${BUS_DEV_IMAGE:-bus-dev}" "$@"
