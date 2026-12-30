#!/usr/bin/env bash
# Sourced by backup.sh on disposable ingress and service namespaces.
await_report() {
  local pattern=$1 report
  for i in {1..20}; do
    report=$(A health || true)
    if grep -F "$pattern" <<<"$report"; then return 0; fi
    sleep 1
  done
  return 1
}
ip -n "$a" link set gre1 down
await_report '"using_backup": true'
A health | grep 'administratively down'
A metrics | grep -Fx 'grectl_path_blocked{path="primary"} 1'
ip -n "$a" -j link show gre1 | python3 -c 'import json,sys; assert "UP" not in json.load(sys.stdin)[0]["flags"]'
ip netns exec "$u" python3 tests/echo.py 8443 10.77.1.1

if A profile | grep -E 'gre1 (no_return_traffic|possible_one_way_or_filtered_echo)'; then exit 1; fi
# Metrics must still work without an IPv4 route to the primary endpoint.
ip -n "$a" route del 198.51.100.2 dev wan
A metrics | grep -E '^grectl_path_bytes_total\{path="backup",direction="rx"\} [1-9]'
ip -n "$a" route add 198.51.100.2 dev wan
# A second change must never be treated like an isolated admin-down event.
ip netns exec "$a" nft add chain ip grectl_gre1 operator
ip -n "$a" link add audit0 type dummy
await_report '"state": "conflict_or_error"'
ip netns exec "$a" nft list chain ip grectl_gre1 operator
ip netns exec "$a" nft delete chain ip grectl_gre1 operator
ip -n "$a" link set gre1 up
await_report '"state": "healthy"'
A metrics | grep -Fx 'grectl_path_blocked{path="primary"} 0'

ip -n "$a" link del gre1_b
for i in {1..15}; do
  if ip -n "$a" link show gre1_b && A health | grep -E '"recoveries": [1-9]'; then break; fi
  sleep 1
done
A health | grep -E '"recoveries": [1-9]'
ip netns exec "$a" ping -c1 -W2 -I gre1_b 10.77.1.2
kill -TERM "$pid"
wait "$pid"
mtu=$(ip -n "$a" -j link show gre1_b | python3 -c 'import sys,json; print(json.load(sys.stdin)[0]["mtu"])')
ip -n "$a" link set gre1_b mtu "$((mtu-8))"
if A tunnel delete --confirm; then exit 1; fi
ip -n "$a" link show gre1
ip netns exec "$a" nft list table ip grectl_gre1
test -s "$tmp/left/gre1.json"
ip -n "$a" link set gre1_b mtu "$mtu"
A tunnel delete --confirm
peer tunnel delete --confirm
echo BACKUP_SAFETY_PASS
