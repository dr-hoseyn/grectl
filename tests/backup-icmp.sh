#!/usr/bin/env bash
# Sourced after both paths and the echo service have been started.
set -ex
wait_state() {
  python3 - "$tmp/left/gre1.health" "$@" <<'PY'
import json,sys,time
from pathlib import Path
src,state,active,reason=sys.argv[1:]
deadline=time.monotonic()+22
while time.monotonic()<deadline:
    h=json.loads(Path(src).read_bytes())
    if h["state"]==state and h["active"]==int(active) and (reason=="any" or h["switch_reason"]==reason):
        print("ICMP_TEST",state,active,h["switches"],h["outage_tcp"],flush=True)
        if state=="tcp_reachable":
            assert h["latency_ms"] is None and h["lost"]>=3
            assert h["outage_tcp"]["paths"][int(active)] is True
            if reason=="tcp_outage":
                assert h["outage_tcp"]["confirmed"]==[1]
        else:
            assert h["outage_tcp"] is None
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
wait_state tcp_reachable 0 any
if A health > "$tmp/degraded"; then exit 1; fi
A metrics | grep -Fx 'grectl_tcp_reachable_without_echo 1'
A metrics | grep -Fx 'grectl_probe_success 0'
A profile | grep '"outage_tcp": {'
ip netns exec "$u" python3 tests/echo.py 8443
# Keep the backup usable while both echo paths are unavailable.
ip netns exec "$b" nft add rule ip block_echo input iifname gre1_b icmp type echo-request drop
ip netns exec "$b" nft add rule ip block_echo input iifname gre1 drop
wait_state tcp_reachable 1 tcp_outage
ip netns exec "$u" python3 tests/echo.py 8443 10.77.1.1
ip netns exec "$b" nft delete table ip block_echo
wait_state healthy 1 tcp_outage
A metrics | grep -Fx 'grectl_tcp_reachable_without_echo 0'
kill -TERM "$pid"
wait "$pid"
A tunnel delete --confirm
peer tunnel delete --confirm
echo ICMP_CONTINUITY_PASS
