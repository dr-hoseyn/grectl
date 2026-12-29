#!/usr/bin/env bash
set -ex
sed -i '1i service_checks = false' "$tmp/a.toml"
B apply
A apply
ip netns exec "$b" python3 tests/load.py listen &
ip netns exec "$a" env GRECTL_STATE="$tmp/left" "$bin" -c "$tmp/a.toml" run &
pid=$!
sleep 2
ip netns exec "$u" timeout 100 python3 tests/load.py connect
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
