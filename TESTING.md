# Test and performance report

## Release 0.4.0

[Ubuntu 24.04 verification](https://github.com/dr-hoseyn/grectl/actions/runs/52601655666) tested commit 82e2b42. A shared Linux runner with 4 logical CPUs hosted three isolated network namespaces. The ingress and service shared the same kernel. These short measurements cannot predict international throughput or sustained performance.

- Debian install, repeat setup, simulated legacy state upgrade, systemd restart, BBR, restoration and removal on both roles. The checksum test intentionally corrupts a copy and requires rejection.
- Loss of ICMP packets above 1410 bytes forced a reduction from MTU 1476 to 1400. The destination counted at least 600 SYN packets with MSS at most 1360. Twelve workers checked 600 TCP and 600 UDP exchanges and verified the translated address and port.
- The IPv4 backup test delayed the primary by 65 ms with 5 ms variation. The IPv6 backup test took the primary offline. Both required a working backup and recovery to primary. The lab also tests link recreation, live configuration reload and preservation of manual changes.

Each iperf3 cell below is one two-second receiver sample. TCP values are Gbit/s. UDP values are percent lost at 10 Mbit/s for two payload sizes. The parallel tests use eight streams. Optional service checks are disabled during iperf3 to avoid occupying its listener.

| Mode | TCP forward | TCP reverse | Eight forward | Eight reverse | UDP 1200 B | UDP 128 B |
|---|---:|---:|---:|---:|---:|---:|
| manual | 17.13 | 18.12 | 45.23 | 48.93 | 0.00 | 0.00 |
| managed | 16.85 | 17.45 | 43.95 | 46.67 | 0.00 | 0.00 |
| bbr | 16.35 | 16.11 | 44.41 | 43.62 | 0.00 | 0.00 |
| auto | 16.52 | 15.55 | 44.96 | 38.53 | 0.00 | 0.00 |
| tuned | 9.77 | 21.76 | 44.62 | 37.04 | 0.00 | 0.00 |

## Earlier measured lab sample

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

## Installer v0.2.1 lab check

[Run 52593638547](https://github.com/dr-hoseyn/grectl/actions/runs/52593638547) used 4 logical CPUs and 15701 MiB of RAM in a shared VM. Both roles enabled BBR and restored their original TCP defaults. The selected auto target was 16 MiB. Installation of a missing package was simulated separately. The runner already had the kernel module.

| Eight streams, two seconds each | Client to service, Gbit/s | Service to client, Gbit/s |
|---|---:|---:|
| Managed, original defaults | 104.06 | 107.87 |
| BBR only | 101.42 | 80.34 |
| Auto with BBR | 102.82 | 65.25 |
| Throughput with BBR | 88.41 | 67.58 |

The reverse direction was slower in all three BBR configurations in this single sequential sample. This is a local namespace test, with no WAN delay and no physical NIC. A single short sample cannot isolate a cause or establish a fastest profile. Compare with `sudo grectl-tune balanced off` on your own test path and use fresh sockets for each measurement.
