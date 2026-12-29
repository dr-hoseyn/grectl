# Test and performance report

## Measured lab sample

[Ubuntu CI run 52563622312](https://github.com/dr-hoseyn/grectl/actions/runs/52563622312) at commit bd98008, using three network namespaces on a shared GitHub runner. The same kernel, veth topology, 1476-byte GRE MTU and generated nftables rules were used for each variant. First, iproute2 configured GRE manually. The test then recreated GRE with the two managers active. iperf3 ran once per mode for two seconds each.

| Receiver statistic | Manual | Managed |
|---|---:|---:|
| TCP client to service, Gbit/s | 23.07 | 22.57 |
| TCP reverse, Gbit/s | 25.40 | 25.94 |
| UDP 1200-byte payload at 10 Mbit/s, loss | 0% | 0% |
| UDP 128-byte payload at 10 Mbit/s, loss | 0% | 0% |

These are single-host smoke measurements. The two TCP directions changed in opposite directions. A single pair of short sequential samples cannot establish a performance advantage, bound overhead or predict WAN throughput. No real endpoint, carrier, censorship, latency, or endurance result is implied. The workflow retains raw JSON in the namespace-samples artifact for the repository retention period.

## Reproduce

Build the release binary and install the dependencies in README plus iperf3. Use a disposable Linux VM where the test user can create namespaces. Run from the checkout.

```sh
cargo test --locked
cargo build --release --locked
sudo bash tests/netns.sh
sudo env ROUNDS=3 SECONDS_PER_TEST=15 RATE=10M bash tests/netns.sh compare
```

The first lab checks both directions, TCP, UDP, unchanged and shifted ranges, a negative UDP case, static route loss, MTU changes, conflict handling, live reload, link recreation and peer outage. The comparison stores per-mode JSON, process samples and tunnel metrics in bench-results. The process sample is a snapshot, not integrated CPU accounting for helper processes.

For longer runs on authorized test systems, expose a temporary iperf3 service only to your test client and configure both TCP and UDP forwarding for its control/data port. On the client run `ROUNDS=5 SECONDS_PER_TEST=60 RATE=10M bash tests/bench.sh managed INGRESS_IP 5201 results`. Repeat with manual in place of managed using identical GRE and NAT policy. Alternate baseline order across runs. Keep other load, CPU allocation, MTU and offload settings fixed.

Use conservative UDP rates appropriate for the lab. Inspect receiver loss and jitter as well as payload throughput. Sample CPU and RAM for the entire service cgroup and collect RTT and application health over time. Record medians, spread, kernel versions and all errors. Retain the raw data. A longer soak, multiple paired runs, concurrent tunnel testing and real network validation are still required before production acceptance.
