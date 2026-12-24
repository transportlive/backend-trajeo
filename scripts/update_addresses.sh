#!/bin/sh
# Downloads the weekly BeSt Address register of Wallonia and replaces the index.
# The server opens the new file at the next search, without a restart.
# usage: update_addresses.sh <folder of addresses.idx> [image]
set -eu
url=https://opendata.bosa.be/download/best/openaddress-bewal.zip
folder=$(cd "$1" && pwd)
image=${2:-bus-backend}
work=$(mktemp -d "$folder/.update.XXXXXX")
trap 'rm -rf "$work"' EXIT
curl --fail --silent --show-error --proto =https --max-filesize 200000000 --max-time 900 \
  -o "$work/register.zip" "$url"
# The new index replaces the old one only when it is complete, and not when it
# is much smaller: that would mean a broken export. The file comes from outside:
# the memory and processes of its reader are limited.
docker run --rm --network none --memory 512m --memory-swap 512m --cpus 2 --pids-limit 64 \
  --user "$(id -u):$(id -g)" --read-only --cap-drop ALL \
  -v "$folder":/addresses "$image" \
  build-addresses "/addresses/$(basename "$work")/register.zip" /addresses/addresses.idx
