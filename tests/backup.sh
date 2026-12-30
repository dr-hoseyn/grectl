#!/usr/bin/env bash
# Sourced in the isolated lab.
set -x
ip -n "$a" addr add 2001:db8:99::1/64 dev wan nodad
ip -n "$b" addr add 2001:db8:99::2/64 dev wan nodad
cp examples/foreign.toml "$tmp/b.toml"
for host in a b; do
  i=1
  if [[ $host == b ]]; then i=2; fi
  sed -i 's/^interval = 4/interval = 1/' "$tmp/$host.toml"
  cat >> "$tmp/$host.toml" <<EOF

[backup]
local = "2001:db8:99::$i"
remote = "2001:db8:99::$((3-i))"
inner = "10.77.1.$i"
peer = "10.77.1.$((3-i))"
EOF
done
if [[ $1 == backup4 ]]; then
 ip -n "$a" addr add 198.18.1.1/30 dev wan
 ip -n "$b" addr add 198.18.1.2/30 dev wan
 sed -i 's/2001:db8:99::/198.18.1./g' "$tmp/a.toml" "$tmp/b.toml"
 for host in a b; do
   i=1
   if [[ $host == b ]]; then i=2; fi
   cat >> "$tmp/$host.toml" <<EOF

[[backups]]
local = "2001:db8:99::$i"
remote = "2001:db8:99::$((3-i))"
inner = "10.77.2.$i"
peer = "10.77.2.$((3-i))"
EOF
 done
fi
peer(){ ip netns exec "$b" env GRECTL_STATE="$tmp/right" "$bin" -c "$tmp/b.toml" "$@"; }
if [[ $1 == backup-split ]]; then
 sed -i '1i balance = true' "$tmp/a.toml"
fi
if [[ $1 == backup-udp ]]; then
 sed -i '1i udp_echo_port = 38081' "$tmp/a.toml"
 sed -i 's/^protocol = .*/protocol = "udp"/' "$tmp/a.toml"
fi
peer apply
A apply
ip netns exec "$a" ping -c1 -W2 -I gre1_b 10.77.1.2
ip netns exec "$b" python3 tests/echo.py server &
if [[ $1 == backup-udp ]]; then
 ip netns exec "$b" python3 tests/udp-continuity.py server "$tmp" &
 for i in {1..100}; do if [[ -f $tmp/udp-ready ]]; then break; fi; sleep .05; done
 test -f "$tmp/udp-ready"
fi
ip netns exec "$a" env GRECTL_STATE="$tmp/left" "$bin" -c "$tmp/a.toml" run &
pid=$!
sleep 2
A health
if [[ $1 == backup-icmp || $1 == backup-udp ]]; then
 source tests/backup-icmp.sh
 exit 0
fi
if [[ $1 == backup-safety ]]; then
 source tests/backup-safety.sh
 exit 0
fi
if [[ $1 == backup-split ]]; then
 for i in {1..20}; do
   if A profile | grep -q '50,'; then break; fi
   sleep 1
 done
 A profile
 A history | grep '"time"'
 ip netns exec "$u" python3 - <<'PY'
import socket, collections
for kind,port in [(1,443),(2,8080)]:
    counts=collections.Counter()
    for _ in range(120):
        with socket.socket(2,kind) as s:
            s.settimeout(2)
            s.connect(("192.0.2.1",port))
            replies=set()
            for n in range(4 if kind==2 else 1):
                if kind==2:s.send(b"test")
                replies.add(s.recv(96).split(b":")[0])
            assert len(replies)==1
            counts.update(replies)
    print(counts)
    assert min(counts[b"10.77.0.1"],counts[b"10.77.1.1"])>25
PY
 kill -TERM "$pid"
 wait "$pid"
 ip netns exec "$b" python3 packaging/calibrate.py "$tmp/b.toml" "$tmp/right" &
 listener=$!
 sleep 1
 ip netns exec "$a" python3 packaging/calibrate.py "$tmp/a.toml" "$tmp/left"
 wait "$listener"
 python3 -c 'import json,sys; p=json.load(open(sys.argv[1]))["paths"]; assert len(p)==2 and all(min(r["gre"]+r["direct"])>0 for r in p)' "$tmp/left/gre1.capacity"
 # The daemon must accept a fresh measurement, then reject it after
 # replacing just the IPv6 backup without changing its endpoints.
 ip netns exec "$a" env GRECTL_STATE="$tmp/left" "$bin" -c "$tmp/a.toml" run &
 pid=$!
 for i in {1..20}; do
   A metrics > "$tmp/calibration-metrics"
   if grep -qx 'grectl_capacity_weighting_available 1' "$tmp/calibration-metrics"; then break; fi
   sleep .5
 done
 grep -x 'grectl_capacity_weighting_available 1' "$tmp/calibration-metrics"
 backup_index=$(ip -n "$a" -o link show gre1_b | cut -d: -f1)
 ip -n "$a" link del gre1_b
 for i in {1..30}; do
   A metrics > "$tmp/calibration-metrics"
   if ip -n "$a" -o link show gre1_b > "$tmp/new-backup" 2>/dev/null && grep -qx 'grectl_capacity_weighting_available 0' "$tmp/calibration-metrics"; then break; fi
   sleep .5
 done
 grep -x 'grectl_capacity_weighting_available 0' "$tmp/calibration-metrics"
 new_index=$(ip -n "$a" -o link show gre1_b | cut -d: -f1)
 test "$new_index" != "$backup_index"
 ip netns exec "$a" ping -c1 -W2 -I gre1_b 10.77.1.2
 A profile > "$tmp/recovered-profile"
 python3 - "$tmp/recovered-profile" <<'PY'
import json,sys
report=json.load(open(sys.argv[1]))
assert report["adaptive"]["survey"]["paths"]==[]
PY
 kill -TERM "$pid"
 wait "$pid"
 echo CAPACITY_INVALIDATION_PASS
 # Run a new survey and then replace only the remote IPv6 link.
 ip netns exec "$b" python3 packaging/calibrate.py "$tmp/b.toml" "$tmp/right" &
 listener=$!
 sleep 1
 ip netns exec "$a" python3 packaging/calibrate.py "$tmp/a.toml" "$tmp/left"
 wait "$listener"
 check_remote(){
   ip netns exec "$b" python3 packaging/calibrate.py "$tmp/b.toml" "$tmp/right" &
   listener=$!
   sleep 1
   ip netns exec "$a" python3 - "$tmp/left/gre1.capacity" "$1" <<'PY'
import json,sys,runpy
from pathlib import Path
out=Path(sys.argv[1])
cached=json.loads(out.read_text())
assert len(cached["peer_stamp"]) == 32
changed=runpy.run_path("packaging/calibrate.py")["check_peer"](cached["paths"][0],out,cached)
assert changed == (sys.argv[2]=="changed")
assert out.exists() != changed
PY
   wait "$listener"
 }
 check_remote same
 remote_index=$(ip -n "$b" -o link show gre1_b | cut -d: -f1)
 ip -n "$b" link del gre1_b
 peer apply
 test "$(ip -n "$b" -o link show gre1_b | cut -d: -f1)" != "$remote_index"
 test "$(ip -n "$a" -o link show gre1_b | cut -d: -f1)" = "$new_index"
 ip netns exec "$a" ping -c1 -W2 -I gre1_b 10.77.1.2
 check_remote changed
 echo PEER_CHANGE_PASS
 echo CALIBRATION_PASS
 A tunnel delete --confirm
 peer tunnel delete --confirm
 echo SPLIT_PASS
 exit 0
fi
ip netns exec "$u" python3 tests/echo.py 8443
if [[ $1 == backup4 ]]; then
 ip -n "$b" link set gre1_2 down
 ip netns exec "$a" tc qdisc add dev gre1 root netem delay 65ms 5ms
 for i in {1..30}; do
   if A health | grep -q '"switch_reason": "quality"'; then break; fi
   sleep 1
 done
 A health | grep '"switch_reason": "quality"'
 ip netns exec "$a" tc qdisc del dev gre1 root
 sleep 3
else
 ip netns exec "$b" nft -f - <<'EOF'
table ip oneway {
 chain reject_return {
  type filter hook output priority 0; policy accept;
  oifname "gre1" drop
 }
}
EOF
fi
sleep 7
A health | grep '"using_backup": true'
ip netns exec "$u" python3 tests/echo.py 8443 10.77.1.1
if [[ $1 == backup4 ]]; then
 ip -n "$b" link set gre1_2 up
 ip -n "$b" link set gre1 down
 ip -n "$b" link set gre1_b down
 for i in {1..18}; do
   if A health | grep -q '"active": 2'; then break; fi
   sleep 1
 done
 A health | grep '"active": 2'
 ip netns exec "$u" python3 tests/echo.py 8443 10.77.2.1
 ip -n "$b" link set gre1_b up
fi
if [[ $1 == backup ]]; then ip netns exec "$b" nft delete table ip oneway; fi
ip -n "$b" link set gre1 up
# Quality-based failback waits through the cooldown and rolling history.
for i in {1..55}; do
 if A health | grep -q '"using_backup": false'; then break; fi
 sleep 1
done
A health | grep '"using_backup": false'
ip netns exec "$u" python3 tests/echo.py 8443
kill -TERM "$pid"
wait "$pid"
A tunnel delete --confirm
peer tunnel delete --confirm
if ip -n "$a" link show gre1_b; then exit 1; fi
echo BACKUP_PASS
