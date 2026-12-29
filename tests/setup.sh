#!/usr/bin/env bash
set -euo pipefail
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
bash -n setup.sh
test_case(){
 bash setup.sh "$@" --print > "$tmp/config"
 target/release/grectl -c "$tmp/config" config validate
}
unset SSH_CONNECTION
test_case iran --local 192.0.2.1 --peer 198.51.100.2 --ports tcp:443:8443,both:8000-8100 --backup-local 2001:db8::1 --backup 2001:db8::2
test_case foreign --local 198.51.100.2 --peer 192.0.2.1 --backup-local 2001:db8::2 --backup 2001:db8::1
test_case foreign --local 198.51.100.2 --peer 192.0.2.1
test_case iran --local 192.0.2.1 --peer 198.51.100.2 --backup-local 192.0.2.1 --backup 198.51.100.3 --ports udp:53
if bash setup.sh iran --local 192.0.2.1 --peer 198.51.100.2 --ports 'tcp:443;exit' --print; then exit 1; fi
if bash setup.sh foreign --local 192.0.2.1 --peer 198.51.100.2 --backup-local 2001:db8::1 --backup 198.51.100.3 --print; then exit 1; fi
test_case iran --local 192.0.2.1 --peer 198.51.100.2 --backup-local 192.0.2.1,2001:db8::1 --backup 198.51.100.3,2001:db8::2 --ports udp:53
test_case iran --local 192.0.2.1 --peer 198.51.100.2 --backup-local 192.0.2.1 --backup 198.51.100.3 --ports both:8080 --balance --udp-echo-port 8080
grep -q 'balance = true' "$tmp/config"
echo SETUP_PASS
