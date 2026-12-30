#!/usr/bin/env bash
set -Eeuo pipefail
cd "$(dirname "$0")/.."
bin=$PWD/target/release/grectl
tmp=$(mktemp -d)
a=ga$$ b=gb$$ u=gu$$
cleanup(){
  for n in "$u" "$a" "$b"; do
    ip netns pids "$n" | xargs -r kill || true
    ip netns del "$n" || true
  done
  rm -rf -- "$tmp"
}
trap cleanup EXIT
for n in "$a" "$b" "$u"; do ip netns add "$n"; ip -n "$n" link set lo up; done
ip link add wan netns "$a" type veth peer name wan netns "$b"
ip link add lan netns "$a" type veth peer name lan netns "$u"
for n in "$a" "$b"; do ip -n "$n" link set wan up; done
for n in "$a" "$u"; do ip -n "$n" link set lan up; done
ip -n "$a" addr add 192.0.2.1/32 dev wan
ip -n "$b" addr add 198.51.100.2/32 dev wan
ip -n "$a" route add 198.51.100.2 dev wan
ip -n "$b" route add 192.0.2.1 dev wan
ip -n "$a" addr add 203.0.113.1/24 dev lan
ip -n "$u" addr add 203.0.113.2/24 dev lan
ip -n "$u" route add default via 203.0.113.1
ip netns exec "$a" sysctl -qw net.ipv4.ip_forward=1
sed 's/^# routes/routes/' examples/iran.toml > "$tmp/a.toml"
A(){ ip netns exec "$a" env GRECTL_STATE="$tmp/left" "$bin" -c "$tmp/a.toml" "$@"; }
B(){ ip netns exec "$b" env GRECTL_STATE="$tmp/right" "$bin" -c examples/foreign.toml "$@"; }
trap 'ip -n "$a" -j -d link; ip -n "$a" -j addr; ip -n "$a" -j route; ip netns exec "$a" nft list ruleset; cat "$tmp"/left/*.json || true' ERR
if [[ ${1:-} == backup* ]]; then
  source tests/backup.sh
  exit 0
fi
if [[ ${1:-} == directions ]]; then
  source tests/directions.sh
  exit 0
fi
if [[ ${1:-} == fou ]]; then
  source tests/fou.sh
  exit 0
fi
if [[ ${1:-} == load ]]; then
  source tests/load.sh
  exit 0
fi
if [[ ${1:-} == port-benchmark ]]; then
  source tests/port-benchmark.sh
  exit 0
fi
if [[ ${1:-} == port-sets ]]; then
  source tests/port-sets.sh
  exit 0
fi
if [[ ${1:-} == mtu ]]; then
  source tests/mtu.sh
  exit 0
fi
if [[ ${1:-} == quality ]]; then
  source tests/quality.sh
  exit 0
fi
if [[ ${1:-} == compare ]]; then
  source tests/compare.sh
  exit 0
fi
set -x
A config backup
cmp "$tmp/a.toml" "$tmp/a.toml.bak"
if A config backup; then exit 1; fi
# Cause a late failure after link creation to verify compensation.
mkdir "$tmp/tools"
cat > "$tmp/tools/nft" <<'STUB'
#!/bin/sh
if [ "$1" = "-f" ]; then cat >/dev/null; exit 42; fi
exec /usr/sbin/nft "$@"
STUB
chmod +x "$tmp/tools/nft"
if ip netns exec "$a" env PATH="$tmp/tools:$PATH" GRECTL_STATE="$tmp/left" "$bin" -c "$tmp/a.toml" apply; then exit 1; fi
if ip -n "$a" link show gre1; then exit 1; fi
test ! -e "$tmp/left/gre1.json"
B apply
A plan | python3 -c 'import sys,json; print(json.load(sys.stdin)["nft_batch_for_new_table"])' | ip netns exec "$a" nft -c -f -
A apply
A apply | grep false
ip -n "$a" link set wan mtu 1450
A apply
ip -n "$a" link show gre1 | grep 'mtu 1426'
ip -n "$a" link set wan mtu 1500
A apply
ip -n "$a" link show gre1 | grep 'mtu 1476'
A diagnose
ip netns exec "$a" ping -c 1 -W 2 10.77.0.2
ip netns exec "$b" ping -c 1 -W 2 10.77.0.1
ip netns exec "$b" python3 tests/echo.py server &
sleep 1
ip netns exec "$u" python3 tests/echo.py 8443
ip -n "$a" route del 10.88.0.0/24
A apply
ip -n "$a" route show 10.88.0.0/24 | grep gre1
ip -n "$a" link set gre1 mtu 1320
if A apply; then exit 1; fi
ip -n "$a" link show gre1 | grep 'mtu 1320'
ip -n "$a" link set gre1 mtu 1476
# A reload must wake probes even if the previous interval was long.
sed -i 's/^interval = 4/interval = 60/' "$tmp/a.toml"
ip netns exec "$a" env GRECTL_STATE="$tmp/left" "$bin" -c "$tmp/a.toml" run &
pid=$!
sleep 2
A health
A profile | grep '"port": 8443'
sed -i 's/8443/8444/;s/^interval = 60/interval = 4/' "$tmp/a.toml"
kill -HUP "$pid"
for i in {1..30}; do
  if A profile | grep '"port": 8444'; then break; fi
  sleep .1
done
A profile | grep '"port": 8444'
ip netns exec "$u" python3 tests/echo.py 8444
# Capture a complete rate window and retain it across a real link recreation.
old_index=$(ip -n "$a" -o link show gre1 | cut -d: -f1)
mkdir "$tmp/old-report"
for i in {1..25}; do
  cp "$tmp/left/gre1.health" "$tmp/old-report/gre1.health"
  if grep -q '"latest_mbps": *\[' "$tmp/old-report/gre1.health"; then break; fi
  sleep 1
done
old_dashboard(){
  ip netns exec "$a" env GRECTL_STATE="$tmp/old-report" "$bin" -c "$tmp/a.toml" dashboard --once
}
old_dashboard > "$tmp/old-screen"
grep 'observed RX/TX' "$tmp/old-screen"
A metrics | grep -Fx "grectl_path_ifindex{path=\"primary\"} $old_index"
A metrics | grep '^grectl_path_drops_last_interval.*direction="rx"'
ip -n "$a" link del gre1
sleep 6
A health
before=$(ip -n "$a" -o link show gre1 | cut -d: -f1)
test "$old_index" != "$before"
old_dashboard > "$tmp/new-screen"
if grep 'observed RX/TX' "$tmp/new-screen"; then exit 1; fi
grep -E 'gre1 +- +-' "$tmp/new-screen"
for i in {1..15}; do
  A metrics > "$tmp/metrics"
  if grep -Fx "grectl_path_ifindex{path=\"primary\"} $before" "$tmp/metrics"; then break; fi
  sleep .5
done
grep -Fx "grectl_path_ifindex{path=\"primary\"} $before" "$tmp/metrics"
echo PATH_REPLACEMENT_PASS
ip -n "$b" link set gre1 down
sleep 15
if A health; then exit 1; fi
test "$before" = "$(ip -n "$a" -o link show gre1 | cut -d: -f1)"
ip -n "$b" link set gre1 up
sleep 6
A health
kill -TERM "$pid"
wait "$pid"
ip netns exec "$a" nft add chain ip grectl_gre1 operator
if A apply; then exit 1; fi
ip netns exec "$a" nft delete chain ip grectl_gre1 operator
A tunnel delete --confirm
B tunnel delete --confirm
if ip -n "$a" link show gre1; then exit 1; fi
echo PASS
