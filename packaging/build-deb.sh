#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
umask 022
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
version=$(awk -F '"' '/^version = /{print $2;exit}' Cargo.toml)
out="target/grectl_${version}_amd64.deb"
test "$(target/release/grectl --version)" = "$version"
install -d "$root/DEBIAN" "$root/usr/bin" "$root/lib/systemd/system" "$root/usr/share/doc/grectl"
cat > "$root/DEBIAN/control" <<EOF
Package: grectl
Version: $version
Architecture: amd64
Section: net
Priority: optional
Maintainer: dr-hoseyn <95236112+dr-hoseyn@users.noreply.github.com>
Homepage: https://github.com/dr-hoseyn/grectl
Depends: bash, coreutils, diffutils, ethtool, python3 (>= 3.11) | python3-tomli, iproute2, iputils-ping, kmod, nftables, procps, python3 (>= 3.9), systemd, util-linux
Description: Linux point-to-point GRE manager with selective TCP and UDP forwarding
 Installs a Rust CLI, a local configuration wizard, optional performance
 settings and systemd units. Network setup is an explicit separate command.
EOF
install -m 0755 packaging/prerm "$root/DEBIAN/prerm"
install -m 0755 target/release/grectl "$root/usr/bin/grectl"
install -m 0755 packaging/admin.py "$root/usr/bin/grectl-admin"
install -m 0755 setup.sh "$root/usr/bin/grectl-setup"
install -m 0755 packaging/calibrate.py "$root/usr/bin/grectl-calibrate"
install -m 0755 packaging/tune.py "$root/usr/bin/grectl-tune"
for unit in packaging/*.service packaging/*.timer; do
 sed 's|/usr/local/bin/|/usr/bin/|g' "$unit" > "$root/lib/systemd/system/${unit##*/}"
done
# Load optional kernel modules before starting a configured FOU tunnel.
sed -i '/^ExecStartPre=.*config validate/a ExecStartPre=+/usr/bin/grectl-admin modules /etc/grectl/%i.toml' "$root/lib/systemd/system/grectl@.service"
install -m 0644 examples/*.toml "$root/usr/share/doc/grectl/"
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct)}"
dpkg-deb --root-owner-group -Zxz --build "$root" "$out"
dpkg-deb --info "$out"
dpkg-deb --contents "$out"
(cd target && sha256sum "${out##*/}" > "${out##*/}.sha256")
