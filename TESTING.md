# Test and performance report

## Release 0.9.0

The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52708284223) passed at 59a072b. The package SHA-256 is `cc61a3d9ff92fc225a412bcf4c48275205bd2031adc04628471f381ee7e4b45f` and the executable SHA-256 is `05e53464a85422a4cab25db7173181a5c9b0e471032cee232d1d8f27ebd8536f`. The [WAN report](BENCHMARK-0.9.0.md) covers the receiver-side rates for the actual Linux executable and the limits of that comparison.

- 46 Rust and 50 Python tests passed on Linux, including trial rollback, cooldown, idle behavior, maximum rate and missing TCP counters.
- Namespace tests covered manual replacement of an adaptive queue setting, automatic failover, IPv6 transport, mixed backups, UDP continuity and 10,000 live TCP connections. The package tests covered both roles, fixed-rate recovery, upgrade from 0.8.1 and rollback.
- A separate isolated namespace pair on one host established two FOU paths over a virtual link, using ceilings of 55 and 30 Mbit/s. The manager reported initial limits of 40 and 30 and selected equal new-flow weights. This verifies selecting a split and distinct queue limits. The experiment cannot establish the gain from two independent WAN links.
- Local checks exercised 20 setup preview cases for both roles and validated the generated configurations. Eight published command lines accepted the package fixture and rejected a corrupted copy with privileged commands simulated.

## Release 0.8.1

The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52706216176) tested f555b85. All 44 Rust and 49 Python tests passed. Packaged setup verified a 40 Mbit/s TBF queue after simulated link loss on both the service FOU primary and the ingress auto FOU backup. Upgrade from 0.8.0 and rollback, all four FOU namespace scenarios, UDP continuity and 10,000 live TCP connections passed. Local setup previews also checked 12 combinations of role, mode and rate, including invalid rates and native-only rejection.

The amd64 package SHA-256 is `b50efce1ccdda643aba2e66e6e9d9f598a7e60f94b869316c924048f75dccd06` and the executable SHA-256 is `ad1699c849120e9a36b63934669a8769fec5a7356cb57da29b4d189d72e149c3`. The [two-host diagnostic](BENCHMARK-0.8.1.md) separately tested the queue settings on temporary links.

## Release 0.8.0

See the [10-minute comparison on two servers](BENCHMARK-0.8.0.md) for TCP transfer rates, incomplete uploads, UDP echo and TCP connection timings. The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52703908207) tested 0757b8f. The amd64 package SHA-256 is `347eb442beafc412356bfd1b0125f54f851feb250ff5639dc9b9c9a48b123148` and the executable SHA-256 is `efb40b56b7fee75cc38a56b7b8882095b90397a585de8c3a80d1aab9370a231b`.

All 43 Rust and 49 Python tests passed. Linux namespaces covered GRE over UDP on IPv4 and IPv6, a mixed IPv6 backup, native GRE failure with automatic selection of FOU, listener conflict and repair, MTU and cleanup. The packaged setup ran twice on each role, recovered after simulated link and listener loss and removed its configuration. Upgrade and downgrade, UDP continuity and 10,000 live TCP connections passed.

The eight published command lines were checked separately with local package fixtures and simulated privileged commands. Each accepted the expected file and stopped before installation when the package was corrupted. The WAN trial used temporary interfaces. It did not install the package or change system-wide TCP defaults on those servers.

## Release 0.7.14

The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52700698375) tested 3cb819c. The amd64 package SHA-256 is `509c022d3302d51547814c53140c26612b9dd6c1e89c585eb46fe6cfc02f9be1` and the executable SHA-256 is `8da1917ae8ad4c0bb2fc6e9c86a2000994fb7fdcae8c9438c37c0a48c821552a`.

All 42 Rust and 45 Python tests passed. A namespace test checked the service marker while both paths were unchanged and verified that the survey remained in place. It then recreated only the remote IPv6 backup, verified that the local index stayed constant, confirmed reachability and checked that a new marker removed the obsolete survey. The marker exchange was exercised directly. Timer eligibility, throttling, malformed responses, timeouts and preservation of newer samples were tested separately.

Both mixed-version pairs completed speed measurements using the packaged 0.7.13 and 0.7.14 helpers. Upgrade and rollback, automatic calibration, UDP continuity and 10,000 live TCP connections also passed. No new WAN benchmark was run.

## Release 0.7.13

The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52699350308) tested 5f5c13e. The amd64 package SHA-256 is `385049feab5af057ade1ab9ccf885d1044ba905c06eac0dfcf358e05418d0da0` and the executable SHA-256 is `ead9e19cf0920c13c36264ba4b5e3d062bd7cbdb477bb3617461978a44f953a8`.

All 42 Rust and 41 Python tests passed. A namespace test measured an IPv4 primary and an IPv6 backup, verified that the daemon accepted the survey, and removed only the ingress backup. The replacement answered a ping with the same endpoints and a new interface index (11 instead of 10). The capacity availability gauge changed from 1 to 0 and the profile no longer contained the old samples. Unit tests covered a changed boot, an MTU mismatch, incomplete samples and changes during measurement.

The workflow also verified packaged automatic calibration, upgrade and rollback with 0.7.12, UDP continuity and 10,000 live TCP connections. No new WAN benchmark was run.

## Release 0.7.12

The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52697981262) tested ccdf86c. The amd64 package SHA-256 is `93ed8618f64ca5a8a1e7590e857fa298a42ed26b7ff057ab3994efc913ff500b` and the executable SHA-256 is `05b181489b187dda99c88b000af4b5d0507fb48afc45914f6c1bf9c42be90aff`.

All 41 Rust and 38 Python tests passed. A namespace test saved a complete report from GRE interface 10, removed the device and let the daemon recreate it as interface 11. The saved report showed measured rates on the original device. On the replacement the same report displayed dashes and omitted the obsolete peak. Live metrics reported the new index. Unit tests also covered a replacement with larger counters, missing samples, long gaps, and simultaneous drops and resets on separate paths.

The run also verified upgrade and rollback with 0.7.11, UDP continuity and 10,000 live TCP connections. No new WAN benchmark was run.

## Release 0.7.11

The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52696553922) tested 09e4d3e. The amd64 package SHA-256 is `42fa47c08f340318be153acd4b74981cf4d0873a973a175cc431bc36481cebc2` and the executable SHA-256 is `2cf9c7aa8e6a0b4a83f2f9ff5e5272d5be17a15b821fb88552266237dd34ba8b`.

All 39 Rust and 38 Python tests passed. The service namespace held 10,000 live TCP connections open while the one-shot dashboard reported exactly 10,000. Interactive mode rendered a pending first frame followed by three frames with 10,000 established sockets and sample ages 0, 1 and 2 seconds. The ingress screen displayed the RX download and TX upload hint. BBR, restoration, upgrade and rollback with 0.7.10, MTU search, backup safety and UDP continuity passed.

A separate local Windows GNU Rust 1.101 optimized parser comparison used in-memory synthetic TCP rows with 75% established connections, alternating the previous and current parser order for 25 measured runs after warmup. At 10,000 rows median time fell from 1,321 to 334 microseconds. At 100,000 rows it fell from 17,483 to 5,055 microseconds. This excludes kernel table generation, disk access and display rendering. No new WAN benchmark was run.

## Release 0.7.10

The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52695246648) tested 3d5ac48. The amd64 package SHA-256 is `9089490b6df185c809cc821db8d75694a68d112bf96e18f8ca4b5ff494f3c58c` and the executable SHA-256 is `c674c25ccf0abb79d91c9d0fa754b5076de0b370784a0c489d6ea5b90186f3e4`.

All 37 Rust and 38 Python tests passed. In an isolated network namespace the test interrupted the tuner after an actual GRE queue write, before readback. Restore returned the queue length from 1,500 to 1,000. A separate run preserved the operator's 1,250 setting. The sysctl test used the namespace's IPv4 default TTL to check interruptions before and after a second write and preservation of an external change. XPS recovery used temporary files in unit tests.

BBR activation, restore, upgrade and rollback with 0.7.9, MTU search, backup safety, UDP continuity and 10,000 live TCP connections passed. Local checks also exercised eight documented install and upgrade commands with valid and corrupted packages using simulated downloads, package management and privileged commands. No new WAN benchmark was run.

## Release 0.7.9

The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52690572113) tested 0a9eb23. The amd64 package SHA-256 is `58151573e8990f2997c987fe5e4b5a8dde97c034d9d21ee8ffe1ecdb8fbae128` and the executable SHA-256 is `ad2695d2b00d0245bb75dec5289185ae0887aaab0b63ca92f16c8ca13c64419a`.

All 37 Rust and 30 Python tests passed. The directional test sent 1,024 UDP datagrams through GRE between two Linux network namespaces. It replayed kernel counter deltas at fixed 20 ms intervals, with offload discovery disabled and CPU steering excluded to isolate queue length. Only the sender reported TX pressure and only the receiver reported RX pressure. The sender's actual kernel queue length changed from 1,000 to 1,500 and returned to 1,000 on the first quiet interval. Both directions left the active state on the second quiet interval.

BBR activation and restore, downgrade and upgrade with 0.7.8, MTU search, backup safety, UDP continuity and 10,000 live TCP connections also passed. The fixed intervals test decisions and rollback. This run did not measure WAN speed.

## Release 0.7.8

The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52689293062) tested 0bf1645. The amd64 package SHA-256 is `d426c397319db3c3d2b669f26429d71a70b6837167e76cc62b9159af89ff90e4` and the executable SHA-256 is `52dfa9dcded83b6022edee0d85718e86f076953119d47e9b8b39c8e13cd7f11f`.

All 37 Rust and 26 Python tests passed. Before configuration, a transient systemd unit reported 15,983 MiB host RAM, a 1,024 MiB high threshold, a 2,048 MiB hard limit, and 1.5 CPU equivalents. The automatic budget was 1,024 MiB with no buffer increase. A separate taskset check reported only CPU 3. The suite also passed BBR activation and restore, downgrade and upgrade, MTU search, backup safety, UDP continuity and 10,000 live TCP connections in isolated Linux networking. This run did not measure WAN throughput.

## Release 0.7.7

The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52687851808) builds cbb1a27. The amd64 package SHA-256 is `71cbe6be48b0a34d270ac72b0a71473f7056a681cd66b81342d372192ff21b07` and the executable SHA-256 is `83ac00f645c2fe509eb9b775cd90d61276b953fa62bc3d832fc5fd89dbfa5ac2`. The installation suite exercises upgrade from 0.7.6 and rollback to that release.

### UDP-only continuity

The isolated `backup-udp` case uses a private, test-only UDP responder on port 38081, separate from the services reached through the public port maps. Only the fixture starts that process. The service records every probe and checks its length and tunnel source. With the primary ICMP path blocked, the ingress should retain a responding UDP path. With both echo paths filtered, the fixture alters one byte of each primary UDP reply while preserving its length. The alternative must return the original payload twice on the same path before the ingress moves new flows there.

The client checks the service-visible source address and destination port for 8080, 10000 and 10002 on both paths. After ICMP recovery the test restarts the manager with service checks disabled and compares the responder's request log before and after the disabled interval. Unit tests cover skipped samples and suspension under conntrack pressure. These checks do not measure throughput or prove availability of unrelated services.

The release run passed 36 Rust tests, 22 Python tests, the TCP and UDP continuity cases and the 10,000-connection load case. The UDP check kept path 0 when both responses matched. After two failed comparisons it switched once to path 1. The service saw ports 8080, 20000 and 20002 from the expected tunnel source before and after the switch. No additional probe reached the responder during the disabled interval.

## Release 0.7.6

The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52686489088) builds 2f3fdd3. The amd64 package SHA-256 is `1321d891c2b94bf79a9b7e52b82a7c97ae5688140e006444953df95dff85ef16` and the executable SHA-256 is `1928c2a3fba040f4feeeec27c87ab9e4574e7a769a46dff5a76351f9411c66f4`. The installation test upgrades from 0.7.5 and exercises a downgrade to that release. The MTU comparison still uses a separate pinned 0.7.4 package.

### Echo loss and TCP reachability

Run `sudo bash tests/netns.sh backup-icmp` on a disposable Linux host with the release binary in `target/release/grectl`. The client and two tunnel endpoints use isolated network namespaces. The primary uses IPv4 and the backup uses IPv6. The test drops ICMP echo requests arriving through the primary and expects `tcp_reachable`, a zero ICMP success metric, no change of active path and successful forwarded TCP and UDP requests. It then blocks backup echo requests and all primary input. A switch requires two failed TCP attempts on the active path and two successes on the same alternative and destination. The source address as seen by the service checks which path carried the new connections. Finally the test restores echo and checks that the degraded status clears.

Unit tests exercise old evidence, mismatched ports, unknown results, confirmation timing and loss accounting. This scenario does not test application errors behind a listening socket, ISP filtering, preservation of existing NAT bindings during an outage or WAN throughput.

The release run passed 34 Rust and 22 Python tests plus the namespace suite, including 10,000 live TCP connections. With primary echo filtered, port 8443 accepted connections on both paths and the switch count stayed at zero. With both echo paths filtered and the primary blocked, the TCP results were false and true respectively. The confirmed target was index 1. After removing the filters the state returned to healthy on path 1 with one switch in total.

## Release 0.7.5

The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52685052626) builds commit 353368d. The amd64 package SHA-256 is `5d9c810f1f325c98d105b0459173a1c654170accaea4aa603e7a63ef20401cd9` and the executable SHA-256 is `58e295942efd7d6a2fabc30139e07efbcc86c39af3767798c9f8fa4f7803191e`. The reload test starts with a 60-second interval, switches the monitored destination from 8443 to 8444 and requires a fresh service report within 30 short polling attempts. An earlier run exposed a race between this report and the next scheduled check. The daemon now schedules a check as soon as it accepts a reload.

The final build passed 31 Rust tests, 22 Python tests, package installation, downgrade, upgrade, the 10,000-connection test and the network suite. The first log line showing port 8444 followed the reload event by about 37 ms on this runner. The final paired run reproduced the MTU and TCP_MAXSEG values below. The old and new times to the learned MTU were 6.64 s and 6.27 s respectively, with longest healthy report gaps of 3.46 s and 1.45 s.

### Background MTU search

The [paired transfer run](https://github.com/dr-hoseyn/grectl/actions/runs/52684626470) tested the MTU implementation at fa1a033 before the independent reload scheduling fix. The test used the checksum-verified 0.7.4 Debian package and the candidate on the same pair of Linux namespaces, in that order. On the service host, nftables dropped incoming IPv4 ICMP packets longer than 1,199 bytes on the GRE link. This simulates a size threshold for discovery. The rule does not drop TCP packets. The client opened a fresh connection through the ingress translation from port 443 to 8443. Both ends read TCP_MAXSEG and verified an 8 MiB payload in each direction.

| One paired run | 0.7.4 | Background search |
| --- | ---: | ---: |
| Learned MTU in bytes | 1,024 | 1,192 |
| TCP_MAXSEG on both sockets in bytes | 972 | 1,140 |
| Time to first report with learned MTU | 6.68 s | 6.28 s |
| Longest gap between healthy reports while learning | 3.50 s | 1.49 s |

The report file was polled every 40 ms with a one-second monitoring interval. The test also verifies persistence after reapply and preservation of a manual MTU change during search. The separate quality test uses a 1,410-byte ICMP limit and checks a learned MTU of 1,408 with a TCP MSS option at most 1,368. These tests do not establish WAN throughput, long-term reliability or performance under random loss.

## Release 0.7.4

The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52683080015) builds commit a16eff5. The amd64 package SHA-256 is `8cbeb7b009de860ab0428a9ad2597728383fed9eaaf692e236a8a55ba1c9ca13` and the executable SHA-256 is `aa65ea46a9b1005522bec586f44fce9851d0194546eae71e004ba0f9b183bad3`. The upgrade test deliberately fails verification after installation, recovers 0.7.3 and then installs 0.7.4. The reload test checks the monitored TCP destination before and after the change from 8443 to 8444. The backup test also checks that a manually disabled interface does not cause a false no-return warning.

The workflow passed 30 Rust and 22 Python tests plus the namespace suite, including 10,000 live TCP connections. A single `ps` sample immediately after the client test showed 1,644 KiB RSS and 0.1% CPU for the manager. The earlier 0.7.3 job showed 1,680 KiB and 0.1% on another runner. These readings omit child processes and kernel forwarding, and the load scenario disables service checks. They do not establish an overall CPU or memory improvement.

### Monitoring cost

Run `python tests/monitor-cost.py` from a checkout with the v0.7.3 commit available locally, Python 3, Git and Rust. It works in a temporary directory. The benchmark models one service-check round with two paths, no capacity file and sparse ports configured for both protocols. It uses the actual v0.7.3 configuration parser and path builder and reproduces its five path-list constructions and TCP selection loop. The comparison reuses paths and looks up the next destination in the new range index. Every selected port is compared for equality before timing.

Median nanoseconds per round across 11 interleaved batches on Windows x64, rustc 1.101.0, release profile.

| Ports | 0.7.3 configuration work | 0.7.4 configuration work |
| ---: | ---: | ---: |
| 1 | 5,190 | 2 |
| 128 | 213,711 | 12 |
| 1,024 | 2,083,200 | 15 |

These are isolated timings. Values in the low nanoseconds are sensitive to platform and compiler effects. Setup, reload, reading saved state, kernel operations, probes, packet forwarding and service response time are excluded. The saving at 1,024 ports was about 2 ms on a service-check round. This does not measure total daemon CPU, memory use or WAN throughput.

## Release 0.7.3

The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52622439866) tested e98f75b on Ubuntu 24.04. It passed 28 Rust tests, 22 Python tests, setup, rollback to 0.7.2, upgrade to 0.7.3 and the namespace suite. The amd64 package SHA-256 is `de8a6e960acf810ace841aa9eb3b321347308d6641869eacbb16821e62c2a357` and the executable SHA-256 is `45fae935a59a08e3f57b33388c3b75399544b5e127731ade496f66ae7bc23c3d`.

The new `backup-safety` case disables the primary ingress tunnel, verifies that it remains down, and checks fresh translated TCP and UDP connections over the IPv6 backup. It reads a nonzero backup RX counter after removing the primary outer route. A manually added nftables chain triggers a conflict and is preserved. After restoring the primary, the test deletes the backup device, verifies its recovery and checks that a manually changed backup MTU blocks removal of the primary device, state and firewall. This test does not measure WAN speed or guarantee migration of existing connections.

## Release 0.7.2

The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52620645000) built commit fce5f54. The package SHA-256 is `ae0f52f3f3c1afb1b659f3814ae2011f929b8807a722726d6315706e0007359d`. All 26 Rust and 22 Python tests passed. The isolated upgrade test starts with the published 0.7.1 package and includes a listener with a per-socket Reno override. A second network namespace opens a TCP connection through GRE. The installed doctor command must identify that active connection as Reno. Local parser tests cover unrelated sockets, alternate paths, missing algorithm data and the forwarding-only role.

The selector tests cover incomplete samples, repeated traffic above the short probe rate and the warmup period before the guard takes effect. No additional public WAN traffic was used for this patch. The [offline report](https://github.com/dr-hoseyn/grectl/releases/download/v0.7.2/grectl-performance-fa.html) uses the 48 measurements from the 0.7.0 WAN trial and the 36 receiver measurements from the 0.7.1 port benchmark below.

## Release 0.7.1

The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52618877891) built commit 5bf381a. The SHA-256 of the amd64 package is `462fb830989fa7b53f5181255c3089a15fcc2bc3e8d5036a608bc9d2c6259be5`. All 26 Rust tests and 21 Python tests passed, with Clippy warnings treated as errors. The following integration checks use disposable Linux namespaces. The paired VPS comparison below remains the 0.7.0 trial. No additional WAN load was generated for this maintenance release.

- Rust tests cover rate conversion, independent RX and TX peaks, counter resets, sampling gaps, expiry and the Prometheus labels. The Linux traffic test requires both an observed dashboard window and exported rates.
- Calibration tests cover pressure and clock checks, endpoint changes, cache reuse, opt-out and input validation. The installed helper test uses a real service health report, a simulated recent ingress report and live GRE peers. A second invocation must reuse the cache. It invokes the automatic code path without waiting for the timer.
- The package test installs the prior 0.7.0 release, exercises a deliberate verification failure, checks rollback and retries the upgrade. The installer, backup, port forwarding and load checks remain in the same workflow.

### Sparse port list

A local plan comparison used `examples/iran.toml` with its forwarding section replaced by a single `both` rule. The input was every second port starting at 30000, without destination translation or a backup. The two builds were 0357e2c and 5bf381a. Sizes count UTF-8 bytes in the decoded `nft_batch_for_new_table` field. Counts include the forwarding guard drop rules for both protocols.

| Ports | Previous bytes | Grouped bytes | Previous guards | Grouped guards |
|---:|---:|---:|---:|---:|
| 1 | 1836 | 1836 | 2 | 2 |
| 32 | 33766 | 3162 | 64 | 2 |
| 128 | 132646 | 7194 | 256 | 2 |
| 1024 | 1055526 | 51910 | 2048 | 16 |

The Linux integration test adds the same 1024-port list alongside the example rules, checks a second apply, sends TCP and UDP at group boundaries and verifies that adjacent unlisted ports cannot reach listening services. The size reduction concerns rule text and rule counts. It does not measure throughput or imply a proportional reduction in kernel memory.

### Throughput with sparse port lists

The [reproducible port benchmark](https://github.com/dr-hoseyn/grectl/actions/runs/52619903565) extracted the two published, checksum-pinned Debian packages. One Ubuntu runner used three isolated network namespaces. The GRE interfaces, route, iperf3 listener and client remained in place. Each package generated a firewall batch for the same set of every second port ending at 32046. The lab applied the batch on the ingress and sent a single TCP stream to that last port. No daemon retuning or public WAN link was involved.

Each sample is receiver throughput in decimal Mbit/s for a two-second slot. The version order was reversed in the second of three rounds. Each direction has its own median. Upload is client to service. Download is service to client.

| Ports | Direction | 0.7.0 runs | Median | 0.7.1 runs | Median | Change |
|---:|---|---|---:|---|---:|---:|
| 1 | upload | 26164.8, 26273.7, 26266.5 | 26266.5 | 25674.4, 25921.8, 25911.4 | 25911.4 | -1.4% |
| 1 | download | 26074.7, 26481.4, 26912.0 | 26481.4 | 26008.5, 26811.6, 27060.8 | 26811.6 | +1.2% |
| 128 | upload | 7134.9, 7288.6, 6276.4 | 7134.9 | 26085.0, 25788.1, 26170.6 | 26085.0 | +265.6% |
| 128 | download | 19654.4, 19718.3, 19575.1 | 19654.4 | 26496.5, 26875.8, 26494.4 | 26496.5 | +34.8% |
| 1024 | upload | 1312.0, 1106.1, 1420.7 | 1312.0 | 21370.7, 21891.0, 21309.2 | 21370.7 | +1528.8% |
| 1024 | download | 3090.3, 3265.5, 2941.7 | 3090.3 | 25812.7, 26381.7, 25837.0 | 25837.0 | +736.1% |

For a single port the two median rates differed by less than 2%. For 128 and 1024 sparse ports, grouped lookups significantly reduced the cost of processing packets on this runner. The last member and a sparse list deliberately exercise the long rule chain. A single contiguous range already fits in a short rule. Large local rates are possible because traffic stays in one kernel. The results cannot predict performance between two VPS hosts.

To repeat, use the Port benchmark workflow or supply the 0.7.0 executable as `GRECTL_BASELINE` and place the 0.7.1 executable in `target/release/grectl` on a disposable Linux VM. Run `sudo env GRECTL_BASELINE=/absolute/path/to/old/grectl bash tests/netns.sh port-benchmark`. Run `python3 tests/report-ports.py bench-results/ports` on a fresh output directory to regenerate this table. If the older kernel batch could not load, those cells are marked incomplete.

## Release 0.7.0

### Verification

The [Linux workflow](https://github.com/dr-hoseyn/grectl/actions/runs/52615412391) built the release package from f0fc6e1. Its SHA-256 is `67420c095c526cff58dfbf16addc258b85221d572e04b7f6b72522a29932cb56`. The WAN trial used the executable extracted from that package and the executable from the 0.6.0 release. Only documentation changed after this build.

- 21 Rust, 12 tuning and 5 admin tests passed. Clippy emitted two style warnings.
- The package bootstrap, deliberate post-upgrade failure, real APT downgrade to 0.6.0 and successful retry passed on an Ubuntu 24.04 runner.
- Linux namespace tests exercised MTU reduction and MSS, IPv4 and IPv6 backup, capacity collection over both transports, 120 TCP and 120 UDP flow decisions, and 10,000 live TCP connections. The calibration integration test invoked the two helpers directly. It did not wait for the full timer schedule.

### Ten-minute paired VPS trial

The hosts had six and eight logical CPUs. Both managers ran throughout the same ten-minute window. The benchmark sent TCP payload in consecutive stages. The first used the public IPv4 link directly. The next two used a client in an isolated ingress network namespace, selective NAT and a private service via GRE, with a primary IPv4 and backup IPv6 path. Both versions initially had balancing off. In the fourth stage the 0.7 ingress reloaded with balancing enabled. Timings include warmup and the wait for path eligibility. A short directional calibration began near the end of stage three after its scheduled bulk slots.

The test used per-socket TCP algorithms on the two senders. It left the host-wide CUBIC defaults intact and did not install the package or tune the VPS kernels. Download means bytes received in Iran. Upload means bytes reported by the foreign receiver. The client-to-ingress Internet leg is outside this test. Each observation uses a seven-second scheduled window including TCP startup. Within each stage the round order was BBR, CUBIC, BBR. Each round tested download and upload first with one TCP stream and then with eight parallel streams. Rates are decimal Mbit/s.

**Raw observations in BBR / CUBIC / BBR order**

| Stage | Download 1 | Upload 1 | Download 8 | Upload 8 |
|---|---:|---:|---:|---:|
| Direct IPv4 | 94.779 / 2.166 / 92.828 | 197.582 / 200.428 / 189.568 | 714.205 / 25.417 / 808.703 | 1565.749 / 1527.625 / 1518.263 |
| 0.6 auto | 106.764 / 1.297 / 137.837 | 199.229 / 197.432 / 210.239 | 647.875 / 16.057 / 639.215 | 1462.089 / 952.407 / 1530.546 |
| 0.7 auto | 101.187 / 2.447 / 92.608 | 202.825 / 184.849 / 192.489 | 603.873 / 14.96 / 596.143 | 1464.711 / 1071.944 / 1467.557 |
| 0.7 balance enabled | 102.049 / 1.846 / 67.635 | 185.898 / 151.969 / 186.122 | 698.159 / 19.031 / 431.391 | 1512.87 / 980.344 / 1482.612 |

**Means of the two BBR rounds, Mbit/s**

| Stage | Download 1 | Upload 1 | Download 8 | Upload 8 |
|---|---:|---:|---:|---:|
| Direct IPv4 | 93.80 | 193.58 | 761.45 | 1542.01 |
| 0.6 auto | 122.30 | 204.73 | 643.55 | 1496.32 |
| 0.7 auto | 96.90 | 197.66 | 600.01 | 1466.13 |
| 0.7 balance enabled | 84.84 | 186.01 | 564.78 | 1497.74 |

The primary stayed active through the initial three stages. Both hosts supported BBR. The service sender selected BBR or CUBIC for the download sockets, and the test client selected it for upload. TCP default changes on an ingress that only forwards packets cannot choose a remote sender's algorithm.

The short calibration completed on both IPv4 and IPv6, including direct and tunneled transfers. The ingress flagged asymmetry on the direct IPv4 link too. The short probes are useful for relative ranking, with much lower rates than the sustained runs on this high-latency path. They should not be read as a link speed test. The first 0.7 split was 65/35 at second 378, two seconds into the first download slot in that stage. Established flows keep their original binding.

The 0.7 single-path eight-stream BBR download reached 78.8% of the direct reference, below the 90% target. Upload reached 95.1%. Compared with 0.6 the same two means were 6.8% and 2.0% lower. Version, algorithm and path effects must be kept separate. The largest observed difference was between sender congestion algorithms for downloads, including direct traffic. Sequential short slots, two BBR rounds and only one CUBIC round per stage are insufficient to establish causality or a sustained speed guarantee.

With balancing enabled the eight-stream upload mean rose slightly over single-path 0.7, while the two download observations varied from 431.391 to 698.159 Mbit/s. Single-path failover remains the default.

### Health during the trial

From second 486 to second 512, ingress dropped both local and forwarded outbound IPv4 traffic on the two primary GRE devices. The temporary rules counted 90 local and 10 forwarded packets. Both versions started the incident on the primary. Version 0.7 was also assigning 40% of new connections to the backup just before the block. The manager recorded a switch to IPv6 after approximately 7 seconds on 0.6 and 3 seconds on 0.7. Of the echo probes started during the block, 0.6 completed 7/9 TCP and 9/13 UDP. Version 0.7 completed 9/9 TCP and 12/13 UDP. This was a single incident with different pre-existing backup use. The numbers do not predict a worst-case recovery time, and the trial did not test migration of existing sessions.

Across the entire window, the client opened a TCP echo connection approximately every three seconds and sent a 96-byte UDP echo approximately every two seconds for each version. The socket timeout was 1.7 seconds. Medians use successful attempts. CPU includes the manager and waited children as a percentage of one core. It excludes most kernel forwarding work, the benchmark and separate calibration helper.

| Measurement | 0.6 | 0.7 |
|---|---:|---:|
| TCP echo success and median | 193/195, 201.3 ms | 195/195, 207.4 ms |
| UDP echo success and median | 283/293, 100.5 ms | 287/293, 103.1 ms |
| Ingress CPU and mean RSS | 1.77%, 1695 KiB | 1.72%, 1688 KiB |
| Service CPU and mean RSS | 2.28%, 1666 KiB | 2.62%, 1718 KiB |

Version 0.7 returned to primary at second 566 and resumed 65/35 sharing at second 583. Version 0.6 was still on backup at the last snapshot. The ingress lab supervisor reached its 600-second timeout during teardown after all 48 bulk slots and the echo series had completed. The remaining test devices, namespace, forwarding and firewall state were explicitly cleaned up and checked on both hosts. No persistent installation was made.

## Release 0.6.0

### Linux verification

The [package build](https://github.com/dr-hoseyn/grectl/actions/runs/52611548939) used commit 7125aa6. Only tests, CI and documentation changed after this build. The release uses the same Debian artifact as the WAN test. Its SHA-256 is `e443c64d0e1931b5047a2a127f4929d3caffae4588ad32200aad4e8b05e59962`.

- 20 Rust tests, 10 tuning tests and 5 administration tests passed. Clippy reported two style warnings.
- Installer, quality, IPv4 and IPv6 backup tests passed on Ubuntu 24.04. A separate namespace test held 10,000 live TCP connections.
- Of 120 new TCP connections, 58 used the first path and 62 used the second. For UDP the counts were 66 and 54. Each UDP socket received all four replies from one path.
- The [upgrade test](https://github.com/dr-hoseyn/grectl/actions/runs/52612292272) installed the published 0.5.0 package with a live GRE peer in an isolated namespace. An injected verification failure after installing 0.6.0 exercised APT downgrade and service recovery. A second upgrade succeeded and the config matched its backup.

### Ten-minute paired WAN trial

Both versions ran during the same 600-second window on two VPS hosts with an IPv4 primary and IPv6 backup. An isolated client on the Iran ingress connected through the forwarding rules to a private echo and bulk service on the other host. Public clients could not access the test ports. The client-to-ingress Internet leg is outside this measurement.

The 0.5.0 baseline used automatic failover. Version 0.6.0 used optional balancing and active UDP echo. The trial compares these configurations together. Both used the existing CUBIC host defaults, with no host performance profile installed. This trial does not measure a BBR change or isolate the effect of the new binary.

Bulk transfers used alternating 10-second slots for each version, reversing order in round two. Download measures data received in Iran. Upload counts bytes reported by the remote receiver. Each cell gives three observations and their median in decimal Mbit/s. Echo checks ran alongside bulk transfers.

| Direction and parallel TCP streams | 0.5.0 samples | Median | 0.6.0 samples | Median |
|---|---|---:|---|---:|
| Download, 1 | 0.47, 1.213, 0.711 | 0.711 | 0.73, 1.447, 0.608 | 0.73 |
| Download, 8 | 12.585, 11.778, 7.977 | 11.778 | 8.967, 7.941, 6.448 | 7.941 |
| Upload, 1 | 166.252, 195.664, 207.566 | 195.664 | 184.392, 153.512, 179.831 | 179.831 |
| Upload, 8 | 1191.969, 914.149, 1126.171 | 1126.171 | 858.626, 1011.771, 983.617 | 983.617 |

| Measurement | 0.5.0 | 0.6.0 with split |
|---|---:|---:|
| TCP echo success, median including connect | 195/195, 202.3 ms | 195/195, 211.7 ms |
| UDP echo success, median | 290/293, 100.8 ms | 288/293, 105.7 ms |
| Ingress CPU, mean RSS | 1.90%, 1517 KiB | 2.49%, 1666 KiB |
| Service CPU, mean RSS | 2.39%, 1505 KiB | 2.36%, 1678 KiB |

Echo medians include successful requests only. CPU represents a percentage of one core for the manager and waited children. It excludes kernel forwarding costs outside those processes. The ingress reported 50/50 in 155 of 298 snapshots and 80/20 in 66. Both versions recorded four suspect ingress snapshots. On the service host both reported unreachable in ten snapshots during the ICMP block.

A 25-second outbound ICMP block on the two primary test interfaces dropped 84 packets. The old manager recorded a switch to IPv6 about 4 seconds after the block started. The new manager recorded it after about 6 seconds. During that interval each version completed all 8 TCP and 13 UDP echo probes started by the test client. This checks reaction to a lost health signal. It does not simulate a complete data-plane outage or demonstrate migration of established sessions.

The sample is short and the two directions differed substantially. The three slots per condition cannot separate changes in network capacity from implementation differences. Balancing is opt-in via `--balance` on ingress. The default continues to use one active path with automatic failover. No persistent installation was made on either test host.

Eight-stream download had a 32.6% lower median with the candidate configuration. Eight-stream upload was 12.7% lower. A repeat with identical single-path settings would be needed to estimate the version effect alone.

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
