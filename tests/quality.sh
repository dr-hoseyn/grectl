#!/usr/bin/env bash
set -x
sed -i 's/^interval = 4/interval = 1/' "$tmp/a.toml"
B apply
A apply
ip netns exec "$b" nft -f - <<'EOF'
table ip test {
 chain check {
  type filter hook input priority 0; policy accept;
  iifname "gre1" ip protocol icmp ip length > 1410 drop
  iifname "gre1" tcp flags syn tcp option maxseg size <= 1360 counter
 }
}
EOF
ip netns exec "$b" python3 tests/echo.py server &
sleep 1
ip netns exec "$a" env GRECTL_STATE="$tmp/left" "$bin" -c "$tmp/a.toml" run &
pid=$!
for i in {1..15}; do
 if ip -n "$a" link show gre1 | grep -q 'mtu 1400 '; then break; fi
 sleep 1
done
ip -n "$a" link show gre1 | grep 'mtu 1400 '
ip netns exec "$u" python3 - <<'PY'
import concurrent.futures, socket
def request(i):
    udp = i % 2
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM if udp else socket.SOCK_STREAM) as s:
        s.settimeout(4)
        s.connect(("192.0.2.1",8080 if udp else 443))
        if udp:
            s.send(b"probe")
        assert s.recv(64)==(b"10.77.0.1:8080" if udp else b"10.77.0.1:8443")
with concurrent.futures.ThreadPoolExecutor(12) as pool:
    list(pool.map(request,range(1200)))
PY
ip netns exec "$b" nft list table ip test | grep -E 'counter packets [6-9][0-9]{2} '
for i in {1..22}; do
 if A profile | grep -Eq '"udp_reply_packets": [1-9]'; then break; fi
 sleep 1
done
A profile
A profile | grep '"netlink": true'
A profile | grep '"ok": true'
A profile | grep -E '"udp_reply_packets": [1-9]'
for i in {1..15}; do
 if A metrics | grep -q '^grectl_path_observed_bits_per_second'; then break; fi
 sleep 1
done
A dashboard --once | grep 'observed RX/TX'
A metrics | grep '^grectl_path_peak_bits_per_second.*direction="tx"'
A metrics
kill -TERM "$pid"
wait "$pid"
A apply
ip -n "$a" link show gre1 | grep 'mtu 1400 '
echo QUALITY_PASS
