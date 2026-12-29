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
rm -f /etc/systemd/system/grectl@.service /usr/local/bin/grectl
systemctl daemon-reload
echo 'Configuration and history preserved.'
