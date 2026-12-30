# Isolated namespaces provided by tests/netns.sh
set -x
modprobe fou
modprobe fou6
ip -n "$a" addr add 2001:db8:99::1/64 dev wan nodad
ip -n "$b" addr add 2001:db8:99::2/64 dev wan nodad
peer(){ ip netns exec "$b" env GRECTL_STATE="$tmp/right" "$bin" -c "$tmp/b.toml" "$@"; }
for mode in fou auto v6 mixed; do
  left=192.0.2.1 right=198.51.100.2
  flags=(--mode "$mode")
  ingress=()
  extra=()
  remote=()
  if [[ $mode == v6 ]]; then
    left=2001:db8:99::1 right=2001:db8:99::2
    flags=(--mode fou)
    ingress=(--ingress-ipv4 192.0.2.1)
  elif [[ $mode == mixed ]]; then
    flags=(--mode gre --backup-mode fou)
    extra=(--backup-local 2001:db8:99::1 --backup 2001:db8:99::2)
    remote=(--backup-local 2001:db8:99::2 --backup 2001:db8:99::1)
  fi
  bash setup.sh iran --local "$left" --peer "$right" "${flags[@]}" "${ingress[@]}" "${extra[@]}" --ports tcp:443:8443,both:8080,both:10000-10002:20000-20002 --print > "$tmp/a.toml"
  bash setup.sh foreign --local "$right" --peer "$left" "${flags[@]}" "${remote[@]}" --print > "$tmp/b.toml"
  if [[ $mode == fou ]]; then
    ip netns exec "$a" ip fou add port 4754 ipproto 47 local "$left" peer "$right" peer_port 4754
    if A apply; then exit 1; fi
    ip netns exec "$a" ip fou del port 4754 local "$left" peer "$right" peer_port 4754
  fi
  peer apply
  A apply
  A apply
  ip -n "$a" -d link show
  ip netns exec "$a" ping -c2 -i .1 -W1 -I gre1 10.77.0.2
  if [[ $mode == fou ]]; then
    ip -n "$a" link show gre1 | grep 'mtu 1468 '
    ip netns exec "$a" ip fou del port 4754 local "$left" peer "$right" peer_port 4754
    A apply
    ip netns exec "$a" ping -c1 -W1 -I gre1 10.77.0.2
    ip netns exec "$b" python3 tests/echo.py server &
    echo_pid=$!
    sleep 1
    ip netns exec "$u" python3 tests/echo.py 8443
    kill "$echo_pid"
    wait "$echo_pid" || true
  elif [[ $mode == v6 ]]; then
    ip -n "$a" link show gre1 | grep 'mtu 1448 '
  else
    ip netns exec "$a" ping -c2 -i .1 -W1 -I gre1_b 10.77.1.2
    if [[ $mode == auto ]]; then
      ip -n "$a" link show gre1_b | grep 'mtu 1464 '
      ip netns exec "$a" env GRECTL_STATE="$tmp/left" "$bin" -c "$tmp/a.toml" run &
      pid=$!
      sleep 2
      A metrics | grep 'grectl_fou_tx_limit_mbps.* 40'
      ip netns exec "$a" tc qdisc change dev gre1_b root handle 9a00: tbf rate 25mbit burst 1514 latency 100ms
      for i in {1..12}; do
        if A profile | grep -q 'pacing_paused_path_1\|manual queue change'; then break; fi
        sleep 1
      done
      A profile | grep 'manual queue change'
      ip netns exec "$a" tc qdisc show dev gre1_b | grep 'rate 25Mbit'
      echo MANUAL_PACING_PASS
      ip -n "$b" link set gre1 down
      for i in {1..30}; do
        if A health | grep -q '"using_backup": true'; then break; fi
        sleep 1
      done
      A health | grep '"using_backup": true'
      ip -n "$b" link set gre1 up
      kill -TERM "$pid"
      wait "$pid"
    fi
  fi
  A tunnel delete --confirm
  peer tunnel delete --confirm
  for ns in "$a" "$b"; do
    for family in -4 -6; do
      test -z "$(ip netns exec "$ns" ip "$family" fou show)"
    done
  done
  echo FOU_PASS "$mode"
done
