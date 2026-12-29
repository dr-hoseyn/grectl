#!/usr/bin/env bash
# Run only on a fresh, disposable CI VM after the package bootstrap tests.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true && ! -e /etc/grectl/gre1.toml ]]
tmp=$(mktemp -d)
unit=grectl@gre1.service
drop=/run/systemd/system/$unit.d
test ! -e "$drop"
old="$tmp/old.deb"
new="$PWD/target/grectl_0.7.1_amd64.deb"
curl -fsSL --retry 3 https://github.com/dr-hoseyn/grectl/releases/download/v0.7.0/grectl_0.7.0_amd64.deb -o "$old"
echo '67420c095c526cff58dfbf16addc258b85221d572e04b7f6b72522a29932cb56  '"$old" | sha256sum -c -
trap 'systemctl stop "$unit" || true; ip netns del upgradetest || true; ip netns del upgradepeer || true; rm -rf -- "$tmp"' EXIT
ip netns add upgradetest
ip netns add upgradepeer
ip link add linka netns upgradetest type veth peer name linkb netns upgradepeer
ip -n upgradetest addr add 192.0.2.1/24 dev linka
ip -n upgradepeer addr add 192.0.2.2/24 dev linkb
ip -n upgradetest link set linka up
ip -n upgradepeer link set linkb up
ip -n upgradepeer link add grepeer type gre local 192.0.2.2 remote 192.0.2.1
ip -n upgradepeer address add 10.77.0.1 peer 10.77.0.2/32 dev grepeer
ip -n upgradepeer link set grepeer up
mkdir "$drop"
printf '[Service]\nNetworkNamespacePath=/run/netns/upgradetest\n' > "$drop/network.conf"
apt-get install -y --no-install-recommends "$old"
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
    if version=="0.7.1":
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
test "$(grectl --version)" = 0.7.0
grectl health
echo DOWNGRADE_PASS
python3 -I "$helper" update-local "$new" "$old"
test "$(grectl --version)" = 0.7.1
grectl health
cmp /etc/grectl/gre1.toml /var/lib/grectl/upgrade/gre1.toml
echo UPGRADE_PASS
ip netns exec upgradetest grectl-setup remove
apt-get purge -y grectl
rm -f "$drop/network.conf"
rmdir "$drop"
systemctl daemon-reload
