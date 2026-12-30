#!/usr/bin/env bash
# Run only on a fresh, disposable CI VM after the package bootstrap tests.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true && ! -e /etc/grectl/gre1.toml ]]
tmp=$(mktemp -d)
unit=grectl@gre1.service
drop=/run/systemd/system/$unit.d
test ! -e "$drop"
old="$tmp/old.deb"
new="$PWD/target/grectl_0.7.14_amd64.deb"
curl -fsSL --retry 3 https://github.com/dr-hoseyn/grectl/releases/download/v0.7.13/grectl_0.7.13_amd64.deb -o "$old"
echo '385049feab5af057ade1ab9ccf885d1044ba905c06eac0dfcf358e05418d0da0  '"$old" | sha256sum -c -
trap 'systemctl stop "$unit" || true; ip netns del upgradetest || true; ip netns del upgradepeer || true; rm -rf -- "$tmp"' EXIT
ip netns add upgradetest
ip netns add upgradepeer
ip link add linka netns upgradetest type veth peer name linkb netns upgradepeer
ip -n upgradetest addr add 192.0.2.1/24 dev linka
ip -n upgradepeer addr add 192.0.2.2/24 dev linkb
ip -n upgradetest link set linka up
ip -n upgradepeer link set linkb up
ip -n upgradepeer link add gre1 type gre local 192.0.2.2 remote 192.0.2.1
ip -n upgradepeer address add 10.77.0.1 peer 10.77.0.2/32 dev gre1
ip -n upgradepeer link set gre1 up
mkdir "$drop"
printf '[Service]\nNetworkNamespacePath=/run/netns/upgradetest\n' > "$drop/network.conf"
apt-get install -y --no-install-recommends "$old"
# The paired MTU fixture stays fixed at the pre-discovery build.
curl -fsSL --retry 3 https://github.com/dr-hoseyn/grectl/releases/download/v0.7.4/grectl_0.7.4_amd64.deb -o "$tmp/mtu-base.deb"
echo '8cbeb7b009de860ab0428a9ad2597728383fed9eaaf692e236a8a55ba1c9ca13  '"$tmp/mtu-base.deb" | sha256sum -c -
dpkg-deb -x "$tmp/mtu-base.deb" "$tmp/mtu-base"
install -m 755 "$tmp/mtu-base/usr/bin/grectl" "$PWD/target/grectl-previous"
systemctl daemon-reload
ip netns exec upgradetest grectl-setup foreign --peer 192.0.2.2 --no-bbr --profile balanced
grectl health
dpkg-deb -x "$new" "$tmp/pkg"
helper="$tmp/pkg/usr/bin/grectl-admin"
# Force a post-install health failure and exercise real APT downgrade.
python3 - "$helper" "$new" "$old" <<'PY'
import runpy,sys
admin=runpy.run_path(sys.argv[1])
real=admin["verify_service"]
def fail_new(version,prior):
    if version=="0.7.14":
        assert admin["get"]("grectl","--version").strip()==version
        raise RuntimeError("deliberate health failure")
    real(version,prior)
admin["transaction"].__globals__["verify_service"]=fail_new
try:
    admin["update"](False,sys.argv[2:])
except RuntimeError as err:
    assert str(err)=="deliberate health failure"
else:
    raise Exception("expected rollback")
PY
test "$(grectl --version)" = 0.7.13
grectl health
echo DOWNGRADE_PASS
python3 -I "$helper" update-local "$new" "$old"
test "$(grectl --version)" = 0.7.14
grectl health
cmp /etc/grectl/gre1.toml /var/lib/grectl/upgrade/gre1.toml
echo UPGRADE_PASS
# Exercise the packaged automatic path, including the health gates, config
# validator and cached second run, without waiting for a minute boundary.
mkdir "$tmp/ingress"
cat > "$tmp/ingress/gre1.toml" <<'EOF'
name = "gre1"
local = "192.0.2.2"
remote = "192.0.2.1"
inner = "10.77.0.1"
peer = "10.77.0.2"
[[forward]]
protocol = "tcp"
ports = ["8443"]
EOF
# The peer is a kernel GRE device without a daemon. Supply a recent ready
# report on the client and exercise the real daemon report on the service.
ip netns exec upgradetest timeout 40 /usr/bin/grectl-calibrate &
listener=$!
ip netns exec upgradepeer timeout 40 python3 -I - "$tmp/ingress" <<'PY'
from pathlib import Path
import json, runpy, sys, time
root = Path(sys.argv[1])
config = root / "gre1.toml"
main = runpy.run_path("/usr/bin/grectl-calibrate")["main"]
def run():
    report = dict(state="healthy", checked=int(time.time()))
    (root/"gre1.health").write_text(json.dumps(report))
    main(config,root)
run()
cache = root/"gre1.capacity"
assert len(json.loads(cache.read_text())["peer_stamp"]) == 32
sample = json.loads(cache.read_text())["paths"][0]
assert min(sample["direct"]+sample["gre"]) > 0
(root/"gre1.attempt").unlink()
stamp = cache.stat().st_mtime_ns
run()
assert not (root/"gre1.attempt").exists()
assert stamp == cache.stat().st_mtime_ns
PY
wait "$listener"
echo AUTO_CALIBRATION_PASS

# Pair each role with the preceding package on the same isolated GRE link.
dpkg-deb -x "$old" "$tmp/old-package"
legacy="$tmp/old-package/usr/bin/grectl-calibrate"
current=/usr/bin/grectl-calibrate
for side in client server; do
 client="$current"
 server="$current"
 if [[ $side == client ]]; then client="$legacy"; else server="$legacy"; fi
 ip netns exec upgradetest timeout 40 "$server" /etc/grectl/gre1.toml /var/lib/grectl &
 listener=$!
 sleep 1
 ip netns exec upgradepeer timeout 40 "$client" "$tmp/ingress/gre1.toml" "$tmp/ingress"
 wait "$listener"
 python3 - "$tmp/ingress/gre1.capacity" <<'PY'
import json,sys
report=json.load(open(sys.argv[1]))
assert not report.get("peer_stamp")
assert min(report["paths"][0]["gre"]) > 0
PY
 echo MIXED_CALIBRATION_PASS "$side"
done
# Confirm that the installed diagnostic reads a live socket, even when
# its listener selected a different algorithm from the host default.
ip netns exec upgradetest timeout 30 python3 - "$tmp" <<'PY' &
import socket, sys, time
from pathlib import Path
base = Path(sys.argv[1])
with socket.socket() as listener:
    listener.setsockopt(socket.IPPROTO_TCP, socket.TCP_CONGESTION, b"reno")
    listener.bind(("10.77.0.2", 47342))
    listener.listen()
    (base / "listen").touch()
    with listener.accept()[0] as s:
        (base / "connected").touch()
        s.recv(1)
PY
sender=$!
for _ in {1..50}; do [[ -f $tmp/listen ]] && break; sleep .1; done
test -f "$tmp/listen"
ip netns exec upgradepeer timeout 30 python3 - "$tmp" <<'PY' &
import socket, sys,time
from pathlib import Path
with socket.create_connection(("10.77.0.2",47342),timeout=5) as s:
    while not (Path(sys.argv[1]) / "done").exists():
        time.sleep(0.1)
    s.sendall(b"x")
PY
receiver=$!
for _ in {1..50}; do [[ -f $tmp/connected ]] && break; sleep .1; done
test -f "$tmp/connected"
ip netns exec upgradetest grectl doctor > "$tmp/doctor"
grep -E 'Path 0 local TCP senders: .*reno=1' "$tmp/doctor"
touch "$tmp/done"
wait "$sender" "$receiver"
echo SOCKET_ALGORITHM_PASS
ip netns exec upgradetest grectl-setup remove
apt-get purge -y grectl
rm -f "$drop/network.conf"
rmdir "$drop"
systemctl daemon-reload
