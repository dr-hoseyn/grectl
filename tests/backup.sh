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
fi
peer(){ ip netns exec "$b" env GRECTL_STATE="$tmp/right" "$bin" -c "$tmp/b.toml" "$@"; }
peer apply
A apply
ip netns exec "$a" ping -c1 -W2 -I gre1_b 10.77.1.2
ip netns exec "$b" python3 tests/echo.py server &
ip netns exec "$a" env GRECTL_STATE="$tmp/left" "$bin" -c "$tmp/a.toml" run &
pid=$!
sleep 2
A health
ip netns exec "$u" python3 tests/echo.py 8443
ip -n "$b" link set gre1 down
sleep 7
A health | grep '"using_backup": true'
ip netns exec "$u" python3 tests/echo.py 8443 10.77.1.1
ip -n "$b" link set gre1 up
sleep 6
A health | grep '"using_backup": false'
ip netns exec "$u" python3 tests/echo.py 8443
kill -TERM "$pid"
wait "$pid"
A tunnel delete --confirm
peer tunnel delete --confirm
if ip -n "$a" link show gre1_b; then exit 1; fi
echo BACKUP_PASS
