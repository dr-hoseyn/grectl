#!/usr/bin/env bash
# Disposable GitHub-hosted VM only. Use systemd with isolated network namespaces.
set -Eeuo pipefail
[[ ${GITHUB_ACTIONS:-} == true && ! -e /etc/grectl/gre1.toml && ! -e /usr/local/bin/grectl ]]
tmp=$(mktemp -d)
unit=grectl@gre1.service
drop=/run/systemd/system/$unit.d
[[ ! -e $drop ]]
trap 'systemctl disable --now "$unit" || true; ip netns del installtest || true; rm -rf -- "$tmp"' EXIT
ip netns add installtest
ip -n installtest link set lo up
ip -n installtest link add wan type dummy
ip -n installtest link set wan up
ip -n installtest addr add 192.0.2.1/24 dev wan
ip -n installtest addr add 2001:db8:20::1/64 dev wan nodad
mkdir "$drop"
printf '[Service]\nNetworkNamespacePath=/run/netns/installtest\n' > "$drop/network.conf"
deb=grectl_0.9.0_amd64.deb
(cd target && sha256sum --strict -c "$deb.sha256")
cp "target/$deb" "$tmp/bad.deb"
printf 'x' >> "$tmp/bad.deb"
if echo "$(cut -d' ' -f1 "target/$deb.sha256")  $tmp/bad.deb" | sha256sum --strict -c -; then exit 1; fi
run_setup(){
 ip netns exec installtest /usr/bin/grectl-setup "$@"
}
for side in foreign iran; do
 apt-get install -y --no-install-recommends "./target/$deb"
 test ! -f /etc/grectl/gre1.toml
 if systemctl is-active --quiet "$unit"; then exit 1; fi
 systemctl daemon-reload
 if [[ $side == foreign ]]; then
   # The packaged read-only report must work before configuration exists.
   systemd-run --wait --pipe --quiet --collect -p CPUQuota=150% -p MemoryHigh=1024M -p MemoryMax=2048M /usr/bin/grectl --json resources > "$tmp/resources"
   python3 - "$tmp/resources" <<'PY'
import json,sys
r=json.load(open(sys.argv[1]))
assert 0 < r["quota_cores"] <= 1.5, r
assert r["cpu_budget"] == min(len(r["allowed_cpus"]),r["quota_cores"])
assert r["memory_high_mib"]==1024 and r["memory_max_mib"]==2048, r
assert r["effective_ram_mib"]==1024 and r["auto_base_buffer_mib"] is None, r
print("RESOURCE_LIMITS_PASS",r)
PY
   cpu=$(python3 -c 'import os;print(max(os.sched_getaffinity(0)))')
   taskset -c "$cpu" grectl resources | python3 -c 'import json,sys; r=json.load(sys.stdin);assert r["allowed_cpus"]==[int(sys.argv[1])] and r["cpu_budget"]<=1; print("AFFINITY_PASS",r["allowed_cpus"])' "$cpu"
   test ! -f /etc/grectl/gre1.toml
 fi
 systemd-analyze verify grectl@gre1.service grectl-refresh.timer grectl-performance.service
 args=("$side" --peer 192.0.2.2 --fou-rate-mbps 40)
 if [[ $side == iran ]]; then
   args+=(--mode auto --ports tcp:443:8443,both:8080)
 else
   args+=(--mode fou --backup-mode gre --backup 2001:db8:20::2)
 fi
 run_setup "${args[@]}" --print > "$tmp/preview"
 test ! -f /etc/grectl/gre1.toml
 original=$(ip netns exec installtest sysctl -n net.ipv4.tcp_congestion_control)
 run_setup "${args[@]}"
 run_setup "${args[@]}"
 systemctl stop "$unit"
 # Simulate the volatile state loss of a reboot.
 ip -n installtest link del gre1
 ip -n installtest link del gre1_b
 ip -n installtest -4 fou del port 4754 local 192.0.2.1 peer 192.0.2.2 peer_port 4754
 ip netns exec installtest nft delete table ip grectl_gre1
 python3 - <<'PY'
import json,pathlib
for f in pathlib.Path('/var/lib/grectl').glob('gre1*.json'):
    s=json.loads(f.read_text())
    for k in ('learned_at','rule_version'):
        s.pop(k,None)
    s['cfg'].pop('service_checks',None)
    s['cfg'].pop('backups',None)
    s.pop('active',None)
    f.write_text(json.dumps(s))
PY
 run_setup upgrade
 printf '0\n' | ip netns exec installtest grectl menu
 ip netns exec installtest grectl doctor
 if ip -n installtest -o link |grep -q grepf; then exit 1;fi
 grep -q '"rule_version": 4' /var/lib/grectl/gre1.json
 if ip netns exec installtest sysctl -n net.ipv4.tcp_available_congestion_control | grep -qw bbr; then
   test "$(ip netns exec installtest sysctl -n net.ipv4.tcp_congestion_control)" = bbr
   echo BBR_ACTIVE
 fi
 systemctl is-active --quiet grectl-refresh.timer
 ip netns exec installtest grectl-tune refresh
 run_setup tune --profile throughput
 ip netns exec installtest grectl-tune boot
 ip netns exec installtest grectl-tune status
 run_setup tune --profile balanced --no-bbr
 test "$(ip netns exec installtest sysctl -n net.ipv4.tcp_congestion_control)" = "$original"
 ip netns exec installtest grectl-tune restore
 echo RESTORE_PASS
 if run_setup "$side" --peer 192.0.2.3 --ports tcp:8080; then exit 1; fi
 systemctl is-active "$unit"
 ip -n installtest link show gre1_b
 paced=gre1
 if [[ $side == iran ]]; then paced=gre1_b; fi
 ip netns exec installtest tc qdisc show dev "$paced" |grep -E 'tbf .*rate 40Mbit'
 echo "PACING_PASS $side"
 test -s /var/lib/grectl/gre1.health
 cmp "$tmp/preview" /etc/grectl/gre1.toml
 run_setup remove --restore-forwarding
 test ! -e /etc/grectl/gre1.toml
 if ip -n installtest link show gre1; then exit 1; fi
 test -z "$(ip -n installtest -4 fou show)"
 apt-get purge -y grectl
 test ! -e /usr/bin/grectl
 echo "DEB_PASS $side"
done
rm -f "$drop/network.conf"
rmdir "$drop"
systemctl daemon-reload
echo BOOTSTRAP_PASS
