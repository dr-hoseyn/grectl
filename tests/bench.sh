#!/usr/bin/env bash
# Run from a controlled test client against an explicitly configured iperf3 service.
set -euo pipefail
test "$#" = 4 || { echo "usage: $0 manual|managed|bbr|auto|tuned ingress-ip port output-directory"; exit 1; }
case "$1" in manual|managed|bbr|auto|tuned) ;; *) exit 2;; esac
dir="$4/$1-$(date -u +%Y%m%dT%H%M%SZ)"
mkdir -p "$dir"
uname -a > "$dir/system.txt"
iperf3 --version >> "$dir/system.txt"
for ((i=1;i<=${ROUNDS:-3};i++)); do
 for mode in forward reverse parallel parallel-reverse udp small; do
  opts=()
  case "$mode" in
   parallel) opts=(-P 8);;
   parallel-reverse) opts=(-P 8 -R);;
   reverse) opts=(-R);;
   udp) opts=(-u -b "${RATE:-10M}" -l 1200);;
   small) opts=(-u -b "${RATE:-10M}" -l 128);;
  esac
  iperf3 -c "$2" -p "$3" -t "${SECONDS_PER_TEST:-15}" -J "${opts[@]}" > "$dir/$i-$mode.json"
 done
done
echo "$dir"
