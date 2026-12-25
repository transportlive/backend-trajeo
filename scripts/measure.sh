#!/usr/bin/env bash
# What the server costs: memory, processor, disk, latency. See docs/performance.md.
# Each part starts its own server, on the recordings of data/carriers, with the
# limits of production, and removes it at the end. Nothing leaves the computer.
#
# Usage: scripts/measure.sh build            image and clients, first
#        scripts/measure.sh <part> [image]   rest, latency, rush, stages, disk,
#                                            sockets [count] [percent on the country],
#                                            attack [count],
#                                            displays [count] [different stops],
#                                            televisions [count]
# Environment: PREFIX=<name of the image and of the volumes> DATA=<folder of data>
#              MEMORY=512m CPUS=2 MALLOC=<other settings of the allocator>
#              VOLUME=<volume to keep and use again> SECONDS_AT_REST=300
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
part="${1:?part}"
prefix="${PREFIX:-navi-optim}-measure"
clients="${PREFIX:-navi-optim}-clients"
tools="${BUS_DEV_IMAGE:-bus-dev}"
data="${DATA:-$root/data}"
memory="${MEMORY:-512m}" cpus="${CPUS:-2}"

if [ "$part" = build ]; then
  docker build -q -t "${PREFIX:-navi-optim}:now" "$root"
  docker run --rm -v "$root":/app -v bus-cargo-registry:/usr/local/cargo/registry \
    -v "$clients":/target -e CARGO_TARGET_DIR=/target -w /app "$tools" \
    cargo build --release --example load --example costs --example televisions
  exit
fi

name="$prefix-$$"
volume="${VOLUME:-$name}"
count=1000 wide=10
if [ "$part" = sockets ] || [ "$part" = attack ] || [ "$part" = displays ] ||
  [ "$part" = televisions ]; then
  if [[ "${2:-}" =~ ^[0-9]+$ ]]; then count="$2"; shift; fi
  if [[ "${2:-}" =~ ^[0-9]+$ ]]; then wide="$2"; shift; fi
fi
image="${2:-${PREFIX:-navi-optim}:now}"

clean() {
  docker rm -f "$name" >/dev/null 2>&1 || true
  [ -n "${VOLUME:-}" ] || docker volume rm "$volume" >/dev/null 2>&1 || true
  docker network rm "$name" >/dev/null 2>&1 || true
}
trap clean EXIT

start() {
  docker network create "$name" >/dev/null
  # One address stands for many clients: only its own limits are raised.
  docker run -d --name "$name" --network "$name" --memory "$memory" --memory-swap "$memory" \
    --cpus "$cpus" --pids-limit 128 --ulimit nofile=65536 --read-only --tmpfs /tmp:size=16m \
    ${MALLOC:+-e _RJEM_MALLOC_CONF="$MALLOC"} \
    -v "$volume":/data -v "$data/carriers":/input/carriers:ro \
    -v "$data/addresses":/input/addresses:ro \
    -e CARRIERS_DIR=/input/carriers -e ADDRESS_INDEX=/input/addresses/addresses.idx \
    -e RATE_FACTOR=100000 -e MAX_SOCKETS_PER_IP=100000 \
    -e TRUSTED_PROXIES="${PROXIES:-0}" "$image" >/dev/null
  until docker exec "$name" /bus-backend healthcheck >/dev/null 2>&1; do sleep 0.5; done
}

# Memory in MB, seconds of processor since the start.
usage() {
  local id
  id="$(docker inspect -f '{{.Id}}' "$name")"
  docker run --rm -v /sys/fs/cgroup:/groups:ro "$tools" bash -c '
    cd "$(find /groups -maxdepth 4 -type d -name "*'"$id"'*" | head -1)"
    awk "/^(anon|file|kernel|sock) / { printf \"%s %.1f MB  \", \$1, \$2 / 1e6 }" memory.stat
    awk "{ printf \"peak %.1f MB  \", \$1 / 1e6 }" memory.peak
    awk "/^oom_kill / { if (\$2) printf \"killed for memory %d  \", \$2 }" memory.events
    awk "/^usage_usec/ { printf \"processor %.2f s\n\", \$2 / 1e6 }" cpu.stat'
}

load() {
  docker run --rm --network "$name" --ulimit nofile=65536 -v "$clients":/target "$tools" \
    /target/release/examples/load "$@"
}

case "$part" in
  rest)
    start
    echo "started      $(usage)"
    # Several refreshes, and once the maintenance of every ten minutes at least.
    sleep 60
    echo "a minute     $(usage)"
    sleep "${SECONDS_AT_REST:-300}"
    echo "at rest      $(usage)"
    docker restart "$name" >/dev/null
    until docker exec "$name" /bus-backend healthcheck >/dev/null 2>&1; do sleep 0.5; done
    sleep 60
    echo "restarted    $(usage)"
    ;;
  latency)
    start
    sleep 5
    for _ in 1 2 3; do load latency "$name:8080" 120; done
    echo "after        $(usage)"
    sleep 75
    echo "idle again   $(usage)"
    ;;
  rush)
    start
    sleep 5
    for _ in 1 2 3; do load rush "$name:8080" 64 10; done
    echo "after        $(usage)"
    ;;
  sockets)
    start
    sleep 5
    load sockets "$name:8080" "$count" 90 "$wide" &
    sleep 40
    echo "settled      $(usage)"
    sleep 60
    echo "60 s later   $(usage)"
    wait
    ;;
  attack)
    # Clients that never read, for the limits of docs/security/audit-2.md.
    start
    sleep 5
    load silent "$name:8080" "$count" 60
    echo "after        $(usage)"
    docker inspect -f 'killed for its memory: {{.State.OOMKilled}}, restarts: {{.RestartCount}}, running: {{.State.Running}}' "$name"
    ;;
  displays)
    # Screens of shops: links made first, then a question every 15 seconds each.
    start
    sleep 5
    echo "before       $(usage)"
    load displays "$name:8080" "$count" 120 "$wide" &
    sleep 90
    echo "settled      $(usage)"
    sleep 30
    echo "30 s later   $(usage)"
    wait
    ;;
  televisions)
    # Each has its own address: the number of codes behind one address is not raised.
    PROXIES=1 start
    sleep 5
    echo "before       $(usage)"
    for state in ${STATES:-waiting displaying flood}; do
      many="$count"
      [ "$state" = flood ] && many=40000
      docker run --rm --network "$name" --ulimit nofile=65536 -v "$clients":/target "$tools" \
        /target/release/examples/televisions "$state" "$name:8080" "$many" 90 &
      sleep 75
      echo "$state     $(usage)"
      sleep 15
      echo "15 s later   $(usage)"
      wait
    done
    ;;
  stages | disk)
    # Without a server: the same code in a process of its own.
    docker run --rm -v "$volume":/data -v "$data/carriers":/input/carriers:ro \
      -e DATA_DIR=/data -e CARRIERS_DIR=/input/carriers -v "$clients":/target --cpus "$cpus" \
      -e FEED_MODE=replay "$tools" bash -c '
        costs=/target/release/examples/costs
        mkdir -p /data/day
        $costs prepare /data/network.bin /input/carriers
        case '"$part"' in
          stages) $costs refresh /data/network.bin /input/carriers ;;
          disk) $costs day /data/network.bin /data/day; du -sh /data/day/* ;;
        esac'
    ;;
  *)
    echo "unknown part: $part" >&2
    exit 2
    ;;
esac
