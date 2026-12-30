#!/usr/bin/env bash
# Sourced after both paths and the echo service have been started.
set -ex
proto=tcp
if [[ $1 == backup-udp ]]; then proto=udp; fi
test_service(){
 if [[ $proto == udp ]]; then
   ip netns exec "$u" python3 tests/udp-continuity.py client "$1"
 else
   ip netns exec "$u" python3 tests/echo.py 8443 "$1"
 fi
}
wait_state() {
  python3 - "$tmp/left/gre1.health" "$proto" "$@" <<'PY'
import json,sys,time
from pathlib import Path
src,proto,state,active,reason=sys.argv[1:]
key="outage_"+proto
deadline=time.monotonic()+22
while time.monotonic()<deadline:
    h=json.loads(Path(src).read_bytes())
    if h["state"]==state and h["active"]==int(active) and (reason=="any" or h["switch_reason"]==reason):
        print("ICMP_TEST",state,active,h["switches"],h[key],flush=True)
        if state==proto+"_reachable":
            assert h["latency_ms"] is None and h["lost"]>=3
            assert h[key]["paths"][int(active)] is True
            if reason==proto+"_outage":
                assert h[key]["confirmed"]==[1]
        else:
            assert h[key] is None
        break
    time.sleep(.1)
else:
    raise RuntimeError(h)
PY
}
ip netns exec "$b" nft -f - <<'EOF'
table ip block_echo {
 chain input {
  type filter hook input priority 0; policy accept;
  iifname "gre1" icmp type echo-request drop
 }
}
EOF
wait_state "${proto}_reachable" 0 any
if A health > "$tmp/degraded"; then exit 1; fi
A metrics | grep -Fx "grectl_${proto}_reachable_without_echo 1"
A metrics | grep -Fx 'grectl_probe_success 0'
A profile | grep "\"outage_$proto\": {"
test_service 10.77.0.1
# Keep the backup usable while both echo paths are unavailable.
ip netns exec "$b" nft add rule ip block_echo input iifname gre1_b icmp type echo-request drop
if [[ $proto == udp ]]; then
 # Return a same-length mismatch on the primary, a valid echo on the backup.
 touch "$tmp/corrupt"
else
 ip netns exec "$b" nft add rule ip block_echo input iifname gre1 drop
fi
wait_state "${proto}_reachable" 1 "${proto}_outage"
test_service 10.77.1.1
ip netns exec "$b" nft delete table ip block_echo
wait_state healthy 1 "${proto}_outage"
A metrics | grep -Fx "grectl_${proto}_reachable_without_echo 0"
kill -TERM "$pid"
wait "$pid"
if [[ $proto == udp ]]; then
  test -s "$tmp/probes"
  cp "$tmp/probes" "$tmp/frozen"
  sed -i '1i service_checks = false' "$tmp/a.toml"
  ip netns exec "$a" env GRECTL_STATE="$tmp/left" "$bin" -c "$tmp/a.toml" run &
  pid=$!
  sleep 3
  A health
  kill -TERM "$pid"
  wait "$pid"
  cmp "$tmp/frozen" "$tmp/probes"
  echo UDP_CONTINUITY_PASS
fi
A tunnel delete --confirm
peer tunnel delete --confirm
echo ICMP_CONTINUITY_PASS
