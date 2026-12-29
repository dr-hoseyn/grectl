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
cp packaging/tune.py "$tmp/"
cp target/release/grectl "$tmp/grectl-linux-x86_64"
(cd "$tmp" && sha256sum grectl-linux-x86_64 > grectl-linux-x86_64.sha256)
# The release doesn't exist yet. Substitute only asset retrieval and package installation.
sed -e '/^ apt-get /d' -e 's|^fetch().*|fetch(){ cp "$FIXTURES/$1" "$tmp/$1"; }|' setup.sh > "$tmp/setup"
run_setup(){
 ip netns exec installtest env FIXTURES="$tmp" bash "$tmp/setup" "$@"
}
for side in foreign iran; do
 args=("$side" --peer 192.0.2.2 --backup 2001:db8:20::2)
 if [[ $side == iran ]]; then args+=(--ports tcp:443:8443,both:8080); fi
 original=$(ip netns exec installtest sysctl -n net.ipv4.tcp_congestion_control)
 run_setup "${args[@]}"
 run_setup "${args[@]}"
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
 test -s /var/lib/grectl/gre1.health
 systemctl disable --now "$unit"
 ip netns exec installtest /usr/local/bin/grectl tunnel delete --confirm
 rm -f /etc/grectl/gre1.toml /var/lib/grectl/gre1.health
 sh packaging/uninstall.sh
done
rm -f "$drop/network.conf"
rmdir "$drop"
systemctl daemon-reload
echo BOOTSTRAP_PASS
