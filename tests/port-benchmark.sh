#!/usr/bin/env bash
# Run only inside tests/netns.sh with two verified local binaries.
set -euo pipefail
baseline=${GRECTL_BASELINE:?pass a local 0.7.0 executable}
test "$("$baseline" --version)" = 0.7.0
test "$("$bin" --version)" = 0.7.1
mkdir -p bench-results/ports
# Neutral test address. Client connects to the last member, crossing all
# non-matching guard entries in the baseline. No pre-existing routes change.
B apply
ip netns exec "$b" iperf3 -s -B 10.77.0.2 -p 32046 > "$tmp/server.log" &
server=$!
sleep 1
kill -0 "$server"
for n in 1 128 1024; do
 python3 - "$tmp/a.toml" "$n" <<'PY'
import json,sys,pathlib
ports=[str(n) for n in range(32048-2*int(sys.argv[2]),32048,2)]
s=pathlib.Path("examples/iran.toml").read_text().split("[[forward]]")[0]
pathlib.Path(sys.argv[1]).write_text(s+'[[forward]]\nprotocol="both"\nports='+json.dumps(ports)+'\n')
PY
 # Use exactly the same GRE devices throughout. Only the test table changes.
 if [[ $n == 1 ]]; then A apply; fi
 for variant in old new; do
   exe=$bin
   if [[ $variant == old ]];then exe=$baseline;fi
   "$exe" -c "$tmp/a.toml" plan | python3 -c 'import json,sys; print(json.load(sys.stdin)["nft_batch_for_new_table"])' > "$tmp/$variant.nft"
 done
 for round in 1 2 3; do
   order=(old new)
   if [[ $round == 2 ]]; then order=(new old);fi
   for variant in "${order[@]}"; do
     { echo "delete table ip grectl_gre1"; cat "$tmp/$variant.nft"; } > "$tmp/batch"
     if ! ip netns exec "$a" nft -f "$tmp/batch" 2>"$tmp/errors";then
       head -c 500 "$tmp/errors"
       echo "SKIP $variant $n unable to apply batch"
       if [[ $variant == new ]];then exit 1;fi
       continue
     fi
     for direction in upload download;do
       options=()
       if [[ $direction == download ]];then options=(-R);fi
       out="bench-results/ports/$n-$round-$variant-$direction.json"
       ip netns exec "$u" timeout 10 iperf3 -c 192.0.2.1 -p 32046 -t 2 -J "${options[@]}" > "$out"
       python3 -c 'import json,sys; f=sys.argv[1]; print("PORT_RATE",f,json.load(open(f))["end"]["sum_received"]["bits_per_second"])' "$out"
     done
   done
 done
done
kill "$server"
wait "$server" || true
# netns.sh destroys the lab on exit, including any modified rule table.
echo PORT_BENCH_PASS
