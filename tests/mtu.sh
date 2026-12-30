#!/usr/bin/env bash
# Compare the verified previous package and the candidate on the same pair.
set -ex
candidate=$bin
sed -i 's/^interval = 4/interval = 1/' "$tmp/a.toml"
B apply
ip netns exec "$b" nft -f - <<'EOF'
table ip mtu_test {
 chain check {
  type filter hook input priority 0; policy accept;
  iifname "gre1" ip protocol icmp ip length > 1199 counter drop
 }
}
EOF
start_monitor(){
  A apply
  ip netns exec "$a" env GRECTL_STATE="$tmp/left" "$bin" -c "$tmp/a.toml" run &
  pid=$!
}
for expected in 1024 1192; do
  bin="$PWD/target/grectl-previous"
  if [[ $expected == 1192 ]]; then bin=$candidate; fi
  start_monitor
  python3 - "$tmp/left/gre1.health" "$expected" <<'PY'
import json,sys,time
from pathlib import Path
report=Path(sys.argv[1])
expected=int(sys.argv[2])
start=time.monotonic()
last=None
gaps=[]
search=set()
while time.monotonic()-start < 22:
    time.sleep(.04)
    if not report.exists():
        continue
    h=json.loads(report.read_bytes())
    if h["state"]!="healthy":
        continue
    if h.get("mtu_searching")==[True]:
        search.add(h["attempts"])
    if last is None or h["attempts"]!=last[0]:
        now=time.monotonic()
        if last:
            gaps.append(now-last[1])
        last=h["attempts"],now
    if h["mtu"]==[expected]:
        print("MTU_SAMPLE",expected,"elapsed",round(time.monotonic()-start,2),
              "max_report_gap",round(max(gaps),2),"reports_during_search",len(search))
        if expected==1192:
            assert len(search)>=2
        break
else:
    raise RuntimeError(report.read_text())
PY
  ip -n "$a" link show gre1 | grep "mtu $expected "
  ip netns exec "$a" ping -c1 -W1 -I gre1 -M do -s "$((expected-28))" 10.77.0.2
  kill -TERM "$pid"
  wait "$pid"
  A apply
  ip -n "$a" link show gre1 | grep "mtu $expected "
  ready="$tmp/ready-$expected"
  ip netns exec "$b" python3 tests/mtu-transfer.py server "$expected" "$ready" &
  listener=$!
  for i in {1..100}; do
    if [[ -f $ready ]]; then break; fi
    sleep .05
  done
  test -f "$ready"
  ip netns exec "$u" python3 tests/mtu-transfer.py client "$expected" "$ready"
  wait "$listener"
  A tunnel delete --confirm
done

# An administrative edit made mid-search must invalidate the result.
start_monitor
for i in {1..120}; do
  if A metrics | grep -Fx 'grectl_path_mtu_searching{path="primary"} 1'; then break; fi
  sleep .1
done
A metrics | grep -Fx 'grectl_path_mtu_searching{path="primary"} 1'
ip -n "$a" link set gre1 mtu 1320
sleep 5
ip -n "$a" link show gre1 | grep 'mtu 1320 '
A metrics | grep -Fx 'grectl_path_mtu_searching{path="primary"} 0'
kill -TERM "$pid"
wait "$pid"
ip -n "$a" link set gre1 mtu 1476
A tunnel delete --confirm
B tunnel delete --confirm
echo MTU_SEARCH_PASS
