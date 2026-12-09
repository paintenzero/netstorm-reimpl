#!/usr/bin/env bash
# End-to-end smoke test against the original CD data: a local AI skirmish,
# a campaign mission and a two-process network game over loopback.
# Each run opens a window, plays unattended, saves screenshots and a JSON
# report next to them, and exits non-zero on failure (including desync).
#
#   scripts/smoke.sh [OUT_DIR]
set -euo pipefail
cd "$(dirname "$0")/.."
[ -f env.sh ] && . ./env.sh
OUT="${1:-target/smoke}"
mkdir -p "$OUT"
cargo build -q -p ns_game
EXE=target/debug/netstorm
[ -x "$EXE.exe" ] && EXE="$EXE.exe"

echo "== skirmish"
"$EXE" --skirmish --autotest 60 --speed 4 --screenshot "$OUT/skirmish.png"

echo "== mission: surrounded"
"$EXE" --mission surrounded --autotest 120 --speed 6 --screenshot "$OUT/surrounded.png"

echo "== network: host + client on port 6811"
"$EXE" --host 6811 --ai 0 --name Host --speed 4 --autotest 90 --screenshot "$OUT/net_host.png" &
HOST=$!
sleep 3
"$EXE" --join 127.0.0.1:6811 --name Guest --autotest 90 --screenshot "$OUT/net_client.png"
wait "$HOST"

host_sum=$(grep -o '"checksum":"[0-9a-f]*"' "$OUT/net_host.json")
client_sum=$(grep -o '"checksum":"[0-9a-f]*"' "$OUT/net_client.json")
host_tick=$(grep -o '"tick":[0-9]*' "$OUT/net_host.json")
client_tick=$(grep -o '"tick":[0-9]*' "$OUT/net_client.json")
if [ "$host_tick" = "$client_tick" ] && [ "$host_sum" != "$client_sum" ]; then
    echo "network peers diverged: host $host_sum, client $client_sum at $host_tick" >&2
    exit 1
fi
echo "smoke test passed; screenshots and reports in $OUT"
