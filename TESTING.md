# Test and performance report

## Release 0.5.0

[Ubuntu 24.04 CI](https://github.com/dr-hoseyn/grectl/actions/runs/52607767589) exercised commit 922de60. The packaged installer was tested on both roles, including checksum rejection, repeat setup, menu startup, diagnostics, BBR, upgrade from simulated older state, loss of volatile links and firewall tables, service restart, restoration and removal. In the isolated installer test the opposite server is deliberately absent. Preflight reports no response and setup continues. This is a reboot simulation, not a physical power cycle.

The isolated three-namespace lab ran 10,000 simultaneous TCP connections, verified two echoes per live connection, then applied netem delay/loss settings of 50 ms/1%, 100 ms/5%, 150 ms/10%, 200 ms/15% and 300 ms/20%. Each impairment used 40 probes. Actual loss varies by sample. Tests also covered service translation, MTU reduction, MSS counters, one-way output loss, quality selection, a second backup, recovery and protection of manual changes. Run `sudo bash tests/netns.sh load` after building on a disposable Linux VM. The stress generator is restricted by its fixed lab addresses and topology.

### Two-host trial

The ten-minute test used two dedicated test interfaces on each host and an isolated client network namespace. A temporary firewall restricted ingress to the test client. Every five seconds the client opened a fresh TCP connection and sent a UDP request through port forwarding, verifying a 96-byte echo per protocol with a two-second socket timeout. The same daemon binary as the published package ran on both hosts. The setup wizard and host tuning were tested separately in CI. The trial measures availability and resident memory over the observed interval. It does not establish a bandwidth guarantee or prove absence of memory leaks.

During a shorter interval within the same test, direct UDP echoes to the two inner service addresses succeeded 229/240 times on primary and 228/240 on backup with a one-second timeout. These omit the ingress port-forward rule. ICMP echo from ingress over GRE returned 344/360 replies on IPv4 (101.11 ms mean RTT) and 343/360 on IPv6 (97.58 ms). Reverse ICMP returned 343/360 and 341/360 respectively. The tests sample different intervals and protocols. They cannot isolate the cause of the loss. A later direct ICMP sample on the public addresses, outside GRE, returned 184/200 replies on IPv4 and 138/200 on IPv6. Public ICMP can also be affected by filtering or rate limits. This sample does not imply a corresponding throughput loss.

Each test host ran for ten minutes. The service started and stopped approximately five seconds before the ingress. While both were up, 119/119 TCP and 111/119 UDP checks succeeded (eight UDP timeouts). At the service stop timestamp the last client round received connection refused on both protocols. Including that round gives 119/120 and 111/120. The temporary test wrappers reported exit 1 on scheduled termination. Both daemons recorded a single startup and orderly shutdown, and cleanup was verified. No performance guarantee follows from this short sample.

Ingress switched to IPv6 once for quality and returned to IPv4 once. All 39 periodic snapshots on each host showed healthy status, though transient suspect events were visible between samples. Sampled resident memory was 1460-1496 KiB on ingress and 1492-1516 KiB on the service host. No production service was installed.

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
