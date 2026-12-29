#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
test "$(id -u)" = 0
for tool in ip ping nft timeout systemctl; do command -v "$tool" >/dev/null; done
test -x target/release/grectl
install -d -m 0700 /etc/grectl /var/lib/grectl
install -m 0755 target/release/grectl /usr/local/bin/grectl
install -m 0644 packaging/grectl@.service /etc/systemd/system/grectl@.service
systemctl daemon-reload
echo 'Installed. No network changes made. Configure both endpoints before enabling the unit.'
