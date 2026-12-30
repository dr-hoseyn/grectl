#!/usr/bin/env bash
set -ex
sed -i '1i service_checks = false' "$tmp/a.toml"
B apply
A apply
ip netns exec "$b" python3 tests/load.py listen &
ip netns exec "$a" env GRECTL_STATE="$tmp/left" "$bin" -c "$tmp/a.toml" run &
pid=$!
ip netns exec "$b" env GRECTL_STATE="$tmp/right" "$bin" -c examples/foreign.toml run &
service_pid=$!
sleep 2
ip netns exec "$u" timeout 100 python3 tests/load.py connect "$tmp/live" &
clients=$!
for i in {1..900}; do
 [[ -f $tmp/live ]] && break
 kill -0 "$clients"
 sleep .1
done
test -f "$tmp/live"
B dashboard --once > "$tmp/once"
grep 'Host TCP established 10000 ' "$tmp/once"
ip netns exec "$b" env GRECTL_STATE="$tmp/right" timeout 4 "$bin" -c examples/foreign.toml dashboard > "$tmp/dashboard" || test $? = 124
grep 'sample age pending' "$tmp/dashboard"
grep 'Host TCP established 10000 ' "$tmp/dashboard"
test "$(grep -c 'GRECTL    gre1' "$tmp/dashboard")" -ge 3
A dashboard --once | grep 'RX includes user downloads'
rm "$tmp/live"
wait "$clients"
kill -TERM "$service_pid"
wait "$service_pid"
echo DASHBOARD_LIVE_PASS
ps -p "$pid" -o pid,rss,pcpu
for spec in "50 1" "100 5" "150 10" "200 15" "300 20"; do
 read -r delay loss <<< "$spec"
 ip netns exec "$a" tc qdisc replace dev gre1 root netem delay "${delay}ms" loss "$loss%"
 ip netns exec "$a" ping -n -q -I gre1 -c 40 -i .05 -W 2 10.77.0.2
done
ip netns exec "$a" tc qdisc del dev gre1 root
sleep 6
A health
kill -TERM "$pid"
wait "$pid"
A tunnel delete --confirm
B tunnel delete --confirm
echo LOAD_PASS
