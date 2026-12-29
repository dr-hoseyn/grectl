#!/bin/sh
set -eu
test "$(id -u)" = 0
if systemctl list-units --state=active --no-legend 'grectl@*.service' | grep -q grectl; then
 echo 'Stop all grectl instances first.' >&2
 exit 1
fi
for state in /var/lib/grectl/*.json; do
 if test -f "$state"; then echo "Remove managed tunnel first: $state" >&2; exit 1; fi
done
if test -x /usr/local/bin/grectl-tune && test -f /etc/systemd/system/grectl-performance.service; then
 systemctl disable --now grectl-refresh.timer
 systemctl stop grectl-refresh.service
 systemctl disable --now grectl-performance.service
 rm -f /etc/systemd/system/grectl-refresh.service /etc/systemd/system/grectl-refresh.timer
 /usr/local/bin/grectl-tune restore
 rm -f /usr/local/bin/grectl-tune /etc/systemd/system/grectl-performance.service
fi
rm -f /etc/systemd/system/grectl@.service /usr/local/bin/grectl
systemctl daemon-reload
echo 'Configuration and history preserved.'
