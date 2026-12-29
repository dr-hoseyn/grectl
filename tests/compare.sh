#!/usr/bin/env bash
# Called in the isolated lab only. Reuse precisely the same NAT batch.
set -euo pipefail
test -n "$tmp" && test -d "$tmp" && test -n "$a" && test -n "$b"
sed -i '1i service_checks = false' "$tmp/a.toml"
cat >> "$tmp/a.toml" <<'EOF'

[[forward]]
protocol = "both"
ports = ["5201"]
EOF
manual_link(){
 ip -n "$1" link add gre1 type gre local "$2" remote "$3" ttl 64 tos 0
 ip -n "$1" link set gre1 mtu 1476 up
 ip -n "$1" addr add "$4" peer "$5/32" dev gre1
}
manual_link "$a" 192.0.2.1 198.51.100.2 10.77.0.1 10.77.0.2
manual_link "$b" 198.51.100.2 192.0.2.1 10.77.0.2 10.77.0.1
ip -n "$a" route add 10.88.0.0/24 dev gre1 proto 242
A plan | python3 -c 'import json,sys; print(json.load(sys.stdin)["nft_batch_for_new_table"])' | ip netns exec "$a" nft -f -
ip netns exec "$b" iperf3 -s > "$tmp/iperf.log" &
server_pid=$!
sleep 1
bench(){
 ip netns exec "$u" env ROUNDS="${ROUNDS:-1}" SECONDS_PER_TEST="${SECONDS_PER_TEST:-2}" bash tests/bench.sh "$1" 192.0.2.1 5201 "$PWD/bench-results"
}
bench manual
ip netns exec "$a" nft delete table ip grectl_gre1
ip -n "$a" link del gre1
ip -n "$b" link del gre1
ip netns exec "$b" env GRECTL_STATE="$tmp/right" "$bin" -c examples/foreign.toml run &
right_pid=$!
ip netns exec "$a" env GRECTL_STATE="$tmp/left" "$bin" -c "$tmp/a.toml" run &
left_pid=$!
sleep 2
bench managed
echo "logical CPUs: $(nproc)"
# Exercise performance settings in each namespace with separate restore records.
for side in "$a" "$b"; do
 mkdir -p "$tmp/$side"
 sed "s|/var/lib/grectl|$tmp/$side|" packaging/tune.py > "$tmp/$side/tune.py"
 ip netns exec "$side" python3 "$tmp/$side/tune.py" balanced on
 ip netns exec "$side" python3 "$tmp/$side/tune.py" status
done
# New listeners inherit the updated default congestion control.
kill "$server_pid"
wait "$server_pid" || true
sleep 1
ip netns exec "$b" iperf3 -s > "$tmp/tuned-iperf.log" &
sleep 1
bench bbr
for side in "$a" "$b"; do
 ip netns exec "$side" python3 "$tmp/$side/tune.py" auto on
done
bench auto
for side in "$a" "$b"; do
 ip netns exec "$side" python3 "$tmp/$side/tune.py" throughput on
done
bench tuned
for side in "$a" "$b"; do
 ip netns exec "$side" python3 "$tmp/$side/tune.py" restore
done
ps -p "$left_pid,$right_pid" -o pid,etimes,rss,pcpu,comm | tee bench-results/processes.txt
A metrics > bench-results/ingress.prom
B metrics > bench-results/peer.prom
kill -TERM "$left_pid" "$right_pid"
wait "$left_pid"
wait "$right_pid"
python3 - <<'PY'
import glob,json
for f in sorted(glob.glob('bench-results/*/*.json')):
    result=json.load(open(f))['end']
    summary=result.get('sum_received',result.get('sum',{}))
    print(f,summary.get('bits_per_second'),summary.get('jitter_ms'),summary.get('lost_percent'))
PY
