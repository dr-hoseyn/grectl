# grectl

[راهنمای فارسی نصب و تنظیم](SETUP-FA.md) · [Debian release](https://github.com/dr-hoseyn/grectl/releases/tag/v0.9.0)

## Adaptive FOU in 0.9.0

New installations with `--mode fou` and the FOU leg of `--mode auto` use adaptive pacing. Each host controls its **own transmit direction**. Ingress controls upload and the service host controls download. Native GRE keeps its previous behavior. Choose the same transport on both hosts. [WAN measurements and limitations](BENCHMARK-0.9.0.md)

| Setup option | Effect on each FOU path |
|---|---|
| No rate option | Start at 40 Mbit/s with a 1000 Mbit/s ceiling |
| `--fou-max-mbps 80` | Adapt within a lower ceiling |
| `--fou-rate-mbps 40` | Fixed pacing as in 0.8.1 |

Use only one rate option. Existing configurations retain their behavior. The setup helper writes `fou_max_mbps` only for adaptive paths. Do not mix it with `fou_rate_mbps`. Queue changes require Linux TBF and iproute2. An upgrade leaves existing fixed rates and unshaped paths unchanged. To migrate an existing path, recreate it in a maintenance window with the desired setting.

The daemon uses real traffic. It does not generate continuous speed tests. Check `sudo grectl dashboard --once`, `sudo grectl profile` or `sudo grectl metrics` to see the local limit, stable rate, queue delay estimate and control state. Check both ends. A ceiling is shared across flows and is no guarantee of delivered application speed.

## FOU pacing in 0.8.1

For a path that passes small probes yet stalls during TCP uploads, try `--mode fou --fou-rate-mbps 40` on **both** hosts at initial setup. With `--mode auto --fou-rate-mbps 40` only the FOU path is shaped. This is a per-device transmit ceiling in decimal Mbit/s. A slower ceiling can improve delivered throughput by smoothing bursts. Check [the measured tradeoff](BENCHMARK-0.8.1.md) before choosing a value.

The installer writes `fou_rate_mbps = 40` alongside each `fou_port`. Accepted range is 1 to 10000. In 0.9.0, omitting the rate at setup selects adaptive pacing. The kernel needs `sch_tbf` and iproute2's `tc`. The manager adds a token bucket with a roughly one-packet burst and a 100 ms queue limit when creating the interface. It leaves physical interfaces, native GRE and existing queues alone. Inspect the active setting with `tc -s qdisc show dev gre1` (use `gre1_b` for the FOU leg of auto).

An upgrade preserves existing configuration. To trial the same setting on an existing FOU device with default noqueue and inner MTU up to 1464, use `sudo tc qdisc add dev gre1 root tbf rate 40mbit burst 1514 latency 100ms` at each end. This is temporary. Only undo a queue you added yourself, after confirming it is still the same queue, with `sudo tc qdisc del dev gre1 root`. To persist the setting, plan a controlled tunnel recreation with the rate in the new config. A running manager does not overwrite manual queue changes.

## Transport selection in 0.8.0

Choose the same mode on both servers. The wizard asks for it, or pass the option with the peer address to skip that prompt. [Persian unattended commands](SETUP-FA.md#نصب-و-تنظیم-بدون-پرسش-با-یک-دستور-در-هر-سرور) · [10-minute WAN comparison](BENCHMARK-0.8.0.md)

| Option | Paths on the primary address pair | Allow in both directions between peers |
| --- | --- | --- |
| `--mode gre` (default) | Native GRE | IP protocol 47 |
| `--mode fou` | GRE in UDP | UDP 4754 |
| `--mode auto` | Native GRE plus keyed GRE in UDP | Both |

Auto reserves the first backup slot. The ingress manager selects a path for new connections using health and quality, including measured capacity when comparable samples exist. A successful small probe may coexist with poor bulk transfer. Auto does not guarantee the highest throughput or preserve every existing connection during failover. Updating a package keeps the existing topology.

Use `--fou-port 4754` to set the first UDP port. Additional FOU paths use consecutive ports in configuration order. Use the same values at both ends and avoid collisions with forwarded services. For extra addresses use `--backup-mode gre` or `--backup-mode fou`. The default follows the primary mode, with native GRE for extra addresses in auto. Both servers need matching IP families per path and stable peer addresses and ports. The installer tries matching kernel modules for FOU and stops if unavailable. Neither mode provides encryption or peer authentication.

IPv6 can carry the primary or backup tunnel. Forwarded clients and inner endpoints still use IPv4. For an IPv6 primary with multiple local IPv4 addresses, specify `--ingress-ipv4 192.0.2.1` on ingress. With an outer MTU of 1500, calculated IPv4 inner MTUs are 1476 for GRE, 1468 for FOU and 1464 for the keyed FOU path in auto. IPv6 transport reduces each by another 20 bytes.

## One command per server

Use a fresh Ubuntu or Debian amd64 host with systemd, Python 3.9 or later available through APT, curl and sudo. Run the service host command first. Each line downloads a versioned package, checks a pinned SHA-256, displays the package metadata, installs dependencies with APT and launches the local wizard. No network setup runs during the installation of the package itself.

Review the [local wizard](setup.sh) first. On ingress it enables host-wide IPv4 forwarding if necessary and applies selective NAT. Both roles default to BBR and resource-aware TCP limits. The helper can install a matching kernel module package. Use `--no-bbr` to opt out. [Performance and rollback](PERFORMANCE.md).

```bash
# Service host
(set -e; d=$(mktemp -d); trap 'rm -f "$d/grectl.deb"; rmdir "$d"' EXIT; cd "$d"; curl -fLsS https://github.com/dr-hoseyn/grectl/releases/download/v0.9.0/grectl_0.9.0_amd64.deb -o grectl.deb; echo 'cc61a3d9ff92fc225a412bcf4c48275205bd2031adc04628471f381ee7e4b45f  grectl.deb' | sha256sum -c -; dpkg-deb -I grectl.deb; sudo apt-get update -qq; sudo apt-get install -y --no-remove ./grectl.deb; sudo /usr/bin/grectl-setup foreign)

# Ingress host
(set -e; d=$(mktemp -d); trap 'rm -f "$d/grectl.deb"; rmdir "$d"' EXIT; cd "$d"; curl -fLsS https://github.com/dr-hoseyn/grectl/releases/download/v0.9.0/grectl_0.9.0_amd64.deb -o grectl.deb; echo 'cc61a3d9ff92fc225a412bcf4c48275205bd2031adc04628471f381ee7e4b45f  grectl.deb' | sha256sum -c -; dpkg-deb -I grectl.deb; sudo apt-get update -qq; sudo apt-get install -y --no-remove ./grectl.deb; sudo /usr/bin/grectl-setup iran)
```

From a healthy packaged installation of v0.6.0 or later run `sudo grectl update` on each host to upgrade to the latest release. For a healthy packaged v0.5.0 installation run the following command on each host. It keeps the configuration and restarts the manager.

```bash
(set -e; d=$(mktemp -d); trap 'rm -rf -- "$d"' EXIT; cd "$d"; test "$(/usr/bin/grectl --version)" = 0.5.0; for v in 0.5.0 0.9.0; do curl -fsSL "https://github.com/dr-hoseyn/grectl/releases/download/v$v/grectl_${v}_amd64.deb" -o "$v.deb"; done; printf '%s\n' 'bb2afcb3dd0dd06ed60552c5a2d3b61e924e937b6fb7b1929d0e39c2bac97848  0.5.0.deb' 'cc61a3d9ff92fc225a412bcf4c48275205bd2031adc04628471f381ee7e4b45f  0.9.0.deb' | sha256sum -c -; dpkg-deb -x 0.9.0.deb pkg; sudo /usr/bin/python3 -I pkg/usr/bin/grectl-admin update-local 0.9.0.deb 0.5.0.deb)
```

Add `--print` before the closing parenthesis in a new installation command to preview settings after package installation. Use `sudo grectl-setup tune` to revisit performance settings.

Enter the **other** server's primary IPv4 or IPv6 and optional backup IPv4 or IPv6 on each host. On ingress enter a list like `tcp:443:8443,both:8000-8100`. Use `--ssh-port N` to reserve a custom management port. Explicit arguments skip prompts. Preview an ingress configuration without installing anything with the following command.

```bash
bash setup.sh iran --mode gre --local 192.0.2.1 --peer 198.51.100.2 --backup-local 2001:db8::1 --backup 2001:db8::2 --ports tcp:443:8443,both:8000-8100 --print
```

## Version 0.7

Run `sudo grectl dashboard` for per-interface RX/TX from the local host's perspective, the target split, conntrack use, per-core CPU load, kernel errors and congestion indicators. Do not add WAN and GRE byte counts together. The same payload can appear on both. `sudo grectl profile` reports RTT and loss windows of 10, 60 and 900 seconds. Short windows containing very few samples can be noisy. `sudo grectl history` returns JSON summaries stored once per minute in 168 rotating UTC hour files under /var/lib/grectl. A restart resets the in-memory windows. Empty periods have no records.

### Service host changes in 0.7.14

After both hosts complete a new measurement with 0.7.14, the service host supplies a 16-byte marker derived from its boot ID, ordered GRE interface indices, MTUs and endpoints. The raw boot ID remains local. The marker detects changes and does not authenticate the peer. The normal calibration port restrictions still apply.

While the sample is fresh, the ingress timer can check this marker at most once every five minutes. This uses a five-byte request and a 20-byte response over the existing primary GRE control connection on TCP 49472, excluding protocol overhead. It does not start a data listener. A changed marker discards the survey. A later eligible timer run can measure again. A timeout, malformed response or unreachable primary preserves the existing sample subject to normal expiry and local checks. This cannot identify an upstream route change that leaves the measured settings unchanged.

A mixed 0.7.13/0.7.14 pair can still measure speed. Cached measurements without a marker continue to use local checks until a new paired measurement. The existing calibration opt-out also disables marker checks.

### Capacity after link recovery in 0.7.13

The ingress host checks its boot ID, ordered GRE interface indices and MTUs before and after each measurement. The daemon checks the same values before using a cached survey. A changed link, a missing device or a legacy cache with no identity suspends speed-based weighting for the whole comparison. Quality-based selection continues. These local checks also apply when the service host does not support marker checks.

Automatic calibration keeps its five-minute minimum between attempts. Partial surveys with a missing GRE rate become eligible for another try after 30 minutes. A complete survey normally lasts six hours. Both peers must be available for a replacement measurement. No configuration change is needed.

### Counters after link recovery in 0.7.12

Each path has an independent baseline. A change of Linux interface index, any counter decrease, a missing sample or a gap longer than 75 seconds invalidates that path's passive rate history. The daemon waits for a new complete window before publishing another passive rate. Live dashboard deltas can resume on the next comparable read. The dashboard hides the old path's rate if its report refers to a different interface index.

`grectl profile` exposes `adaptive.observed[].ifindex` and `drop_delta` in RX, TX order. The latter is null without two comparable samples. In Prometheus, `grectl_path_ifindex` identifies the device and `grectl_path_drops_last_interval` reports new interface drops per path and direction during the most recent daemon interval. It is a gauge. Scrapes may repeat an interval. These interface drops and probe loss percentages measure different events.

### Live dashboard in 0.7.11

Interactive mode counts sockets in one background worker. The first screen shows `sample age pending` until a count is ready. Refreshes start at least 15 seconds after the last scan completed. `dashboard --once` still waits for a current count. Each tunnel rate uses the interval between reads of that interface. TCP counts include established connections only. UDP counts include listeners. These counts cover the host network namespace, including applications outside the tunnel. A missing count appears as a dash.

### Recovery after interrupted tuning in 0.7.10

The tuner records pending changes before writing queue settings, XPS masks or sysctls. The next tuning pass checks the kernel value before deciding what it still controls. A restore that cannot verify a tracked setting reports an error and keeps the recovery data for a retry. See [recovery details](PERFORMANCE.md#interrupted-tuning).

### Directional queue tuning in 0.7.9

The default auto profile now detects heavy transmission as well as reception on each managed GRE device. A sender can test transmit queue changes without touching receive steering on an idle return path. Each trial uses the byte rate and drops of the affected direction. The [performance guide](PERFORMANCE.md#load-feedback) explains thresholds and rollback. No configuration change is needed.

### Effective resources in 0.7.8

Run `grectl resources` on either package host, even before creating a tunnel. It prints a read-only JSON report of the calling process's CPU allowance, effective memory budget, baseline auto buffer target and current TCP default. The dashboard pairs each load with its actual CPU ID. The tuner uses visible parent limits, including cgroup v2 `memory.high`, and ignores unreliable core samples after CPU changes. [Interpreting the report](PERFORMANCE.md#effective-resource-report).

### UDP echo during ICMP loss in 0.7.7

On ingress, `--udp-echo-port PORT` now enables fallback decisions using a dedicated UDP responder you already operate on the service side. The same 96-byte probe feeds the quality window and the outage decision. The manager sends it alongside the ICMP probe. A matching reply keeps the active path in use and produces `udp_reachable` when ping repeatedly fails. Inspect `outage_udp` in `sudo grectl profile`. Skipped checks do not contribute to UDP loss.

This option takes precedence over TCP for outage checks, including on mixed configurations. Only specify it when the responder is available through all candidate tunnels and returns the exact datagram. An ordinary UDP service cannot serve as the responder. By default no active UDP probes are sent. [Decision rules](OPERATIONS.md#missing-echo-replies).

### When ping fails but TCP still works in 0.7.6

On ingress the manager now checks one configured TCP destination on eligible paths after repeated echo loss. If the active path still accepts the connection, grectl keeps it active and reports `tcp_reachable`. When no path answers ping, a switch requires the same alternative to succeed twice while the active path fails twice on the same TCP port. See `sudo grectl profile` under `outage_tcp`. The usual `health` command still exits with code 2 while echo is missing.

This test opens a connection without sending application data, normally every three seconds while echo loss continues. It can appear in service logs. Set top-level `service_checks = false` for sensitive services. UDP-only configurations and configurations with an explicit UDP echo port do not use this fallback. A handshake on one TCP port cannot verify the other services. [Decision rules](OPERATIONS.md#missing-echo-replies).

### Background MTU search in 0.7.5

If two full-size probes fail while small echoes still work, a background worker tests smaller packets in 8-byte steps using binary search. The daemon keeps checking reachability. It requires a second success at the selected size and another failure at the original size before it considers changing the link. Inspect `mtu` and `mtu_searching` in `sudo grectl profile`. A fixed `mtu` disables the search. [Limits and recovery](OPERATIONS.md#mtu-discovery).

### Monitoring large configurations in 0.7.4

The daemon builds the path list and an index of TCP destination ranges once at startup and again on accepted configuration reloads. A range such as `3000-65535` needs one index entry. Checks still rotate through individual destinations. Paths excluded from probing no longer trigger spurious no-return warnings. Check `profile.path_errors` for the reason a path was excluded. See the [configuration benchmark](TESTING.md#monitoring-cost).

### Backup continuity in 0.7.3

If an operator sets only the primary ingress tunnel down, grectl keeps it down and checks the other paths. Once the configured failure threshold is reached, new connections can use a responding backup. Existing flows may need to reconnect. Use `sudo grectl profile` to see which paths were excluded. A changed firewall still blocks steering. Before removing a tunnel, grectl checks the primary and every backup for conflicts. [Operational details](OPERATIONS.md#backup-continuity).

### Interpreting speed in 0.7.2

While TCP clients are active, run `sudo grectl doctor` on the service host. The TCP sender summary counts established local IPv4 sockets between the configured inner addresses and reports the algorithm per path. An application can choose a different algorithm from the host default. The summary groups sockets without printing individual clients. Other doctor sections contain network addresses and logs. Review before sharing. A sample can miss short connections. An ingress that forwards TCP cannot choose an external client's algorithm.

The dashboard reports whether capacity weighting is available. If a GRE sample is missing for any configured path, the selector uses the quality-based fallback for all paths. After at least three observed windows, two windows over 1 Mbit/s and above twice the short GRE sample in the same direction also suspend weighting. The corresponding `probe_below_traffic_path_N` alert identifies the path. The limit is a conservative heuristic. Live traffic can include concurrent streams and other protocols. Emergency failover still operates. The eligibility check is repeated as the 15-minute history rolls over. The Prometheus gauge is `grectl_capacity_weighting_available`.

[Download the offline Persian comparison](https://github.com/dr-hoseyn/grectl/releases/download/v0.7.2/grectl-performance-fa.html). It shows earlier paired VPS and Linux port tests. [Test methodology](TESTING.md).

### Large port lists in 0.7.1

The manager groups unchanged port numbers and forwarding guards in anonymous nftables sets with at most 128 ranges per rule. It coalesces adjacent mappings only when their protocols and destination offsets match. Management exclusions and collision checks still run before grouping. Existing managed tables migrate on reconciliation. Operator edits cause a conflict rather than an overwrite. Grouped counters cover the whole group. See the [rule counts and verification](TESTING.md#sparse-port-list).

### Observed traffic in 0.7.1

`sudo grectl dashboard --once` uses the daemon's last complete interval for its first RX/TX rates, with a dash while waiting for the first sample. Subsequent interactive frames show live deltas. The passive series uses counters on each GRE interface. It includes all traffic crossing that interface, including probes. No additional connections or packets are needed. RX and TX always use the local interface's perspective. At ingress RX normally includes downloads from the remote service. Do not add a tunnel rate to the physical NIC rate.

`sudo grectl profile` exposes `adaptive.observed` with the latest completed interval and independent maxima for RX and TX over the preceding 15 minutes. A window spans at least 10 seconds, with exact duration in `interval_ms`. The two maxima may come from different windows. A reset, missing counter, sampling gap above 75 seconds or daemon restart clears the in-memory series. The minute history includes the latest observations. These measurements reflect offered load and do not determine the maximum possible link speed.

Prometheus output from `sudo grectl metrics` includes `grectl_path_observed_bits_per_second` and `grectl_path_peak_bits_per_second`, labeled by path and direction. Missing measurements are omitted. The active transfer estimates below are displayed separately.

### Directional path samples

Packaged installs with the resource timer active coordinate a short measurement at the UTC minute boundary. Keep both clocks synchronized. The service side listens on its primary inner TCP port 49472 for up to 16 seconds per tick. Both sides require a healthy report no more than 30 seconds old. A paused service check or known conntrack usage at 90% or higher suppresses scheduled samples. A temporary data listener on TCP 49473 uses the appropriate outer address for a direct measurement or the service inner address for a GRE measurement. These two ports must be free on the service side. The helper does not change firewall policy. It accepts the configured source address and checks a per-session random token sent over GRE. GRE provides no encryption or peer authentication. Restrict access to your peer. For deployments where active measurements are unsuitable, create `/etc/grectl/gre1.no-calibration` on both hosts before setup, or set `service_checks = false` to disable the other active service tests too.

For each path the helper tries direct TCP and GRE, plus separate BBR and CUBIC sockets over the primary GRE link where supported. The transfer limit is 4 MiB per direction per trial, up to 48 MiB for two paths or 160 MiB for nine, excluding protocol overhead and retries by TCP. Each invocation has a 50-second limit. A missing responder or port conflict can leave gaps. A failed initial calibration can retry after five minutes. A valid sample normally lasts six hours between checks, reduced to 30 minutes on congestion or warnings. The manager ignores samples older than seven hours or with mismatched endpoints. Disablement stops future measurements. Delete `/var/lib/grectl/gre1.capacity` to discard the current file immediately.

`sudo grectl dashboard` reports sampled receive and send rates in Mbit/s from the ingress perspective, along with host established TCP and UDP socket counts and the last queue decision. UDP sockets include listeners. `sudo grectl profile` includes the machine-readable survey. A GRE sample below 70% of its direct counterpart triggers a directional alert. A greater than 5:1 imbalance raises a separate alert. These are short transfer estimates sensitive to TCP startup, losses and other demand. They cannot establish a provider limit. The comparison never switches the global congestion algorithm.

The path score blends the existing latency cost with a weighted penalty for relative speed, loss, longer-term loss, latency and jitter (40/25/15/10/10). Speed uses the geometric mean of the two measured GRE directions. Service failures, congestion and emergency failover remain independent safeguards. When both paths have measurements, optional balancing distributes new flows in 5-point steps from 10% to 90%, adjusted for current path quality. Without paired samples the previous quality-based weights apply.

### Balancing new connections

The default is single-path forwarding with automatic failover. Add `--balance` to the ingress setup command alongside `--backup` or `--mode auto` to enable adaptive selection of two paths. On an existing installation set top-level `balance = true` in the ingress TOML and run `sudo grectl config validate && sudo grectl config reload`. No corresponding option is needed on the service host. Use the same backup order on both sides.

The ingress uses nftables random selection in the NAT prerouting hook. Conntrack remembers a flow's NAT binding. Only new connections receive new weights. Each weight is a statistical target, and one large transfer can dominate bytes on a path. After warmup, the manager ranks eligible paths using recent loss, delay, congestion and optional UDP echo observations. Three consistent proposals and a 30-second hold limit weight changes. Path failure can override that hold. The ordinary active path remains the fallback if no split is eligible. A change of active path can reset weights. Existing flows on a broken path may need to reconnect.

### UDP and congestion

Passive UDP reply counts per path are enabled on ingress and reset when NAT rules change. For an explicitly configured echo responder that returns the original datagram, add `--udp-echo-port PORT` to ingress setup or set top-level `udp_echo_port = PORT`. This is the service-side port. No public echo listener is installed. Each round sends a 96-byte probe per path with a 650 ms timeout. Do not point it at DNS or other non-echo services. Set `service_checks = false` to disable both active TCP and UDP service probes.

Host kernel counters are deltas since the previous sample. Fragmentation, buffer pressure and retransmissions may include unrelated applications. Simultaneous path congestion and TCP retransmissions trigger a congestion-control review alert with the current default. Live traffic does not trigger a system-wide algorithm change. Existing BBR setup stays in place. See [performance settings](PERFORMANCE.md).

### Subsequent updates

From a healthy packaged 0.6 or later installation run `sudo grectl update` on each host. The menu also offers a confirmed update. The helper fetches the latest and installed versions from GitHub Releases and verifies both package digests before touching the installation. It backs up the config and rollback package under /var/lib/grectl/upgrade. After restart it requires a fresh healthy report and checks for regression in previously healthy sampled TCP and backup state. It attempts an APT downgrade if verification fails. Concurrent configuration edits stop the rollback. If the underlying link is down, even the previous version can fail verification. Review the journal and retained backup. Package rollback does not revert third-party dependencies.

## Managing a packaged installation

Run `sudo grectl menu` to manage ports, backup addresses, performance, restart, restore, update or uninstall. `sudo grectl doctor` shows recent logs, routing, firewall and network interface diagnostics. The installer tests GRE before configuring a new tunnel. With the resource timer active, automatic directional measurements start at a later UTC minute boundary. An unanswered peer gives a warning so the first host can be installed independently.

Menu edits require a healthy starting tunnel. A failed trial restores the previous file and restarts the manager. The 25-second check includes the sampled TCP destination if enabled. UDP monitoring is passive unless you configure an echo port. Test each service after edits. Backup topology changes recreate the managed links and require matching addresses on both hosts. Port edits reload in place. Keep an independent backup of custom files, because the menu serializes TOML without comments. Updates use the GitHub release asset digest.

## Backup paths

Pass one to eight ordered addresses (up to seven in auto mode) as a comma-separated `--backup` argument. For example, `--backup 198.51.100.3,2001:db8::2` uses IPv4 and IPv6. Optionally pass a matching ordered list to `--backup-local`. Each host must use the same path order. The wizard assigns 10.77.N.1 and 10.77.N.2 on backup N, numbered from 1 through 8. Reserve devices gre1_b and gre1_2 through gre1_8. Existing `[backup]` remains the first backup. For each additional path append a `[[backups]]` block with equivalent fields.

The optional secondary tunnel uses GRE over IPv4 or ip6gre over IPv6, with IPv4 inside both. Each end needs an address in the selected family. The service stays on 10.77.0.2. It sees 10.77.1.1 on backup. This is path redundancy between the same two hosts. It does not duplicate the service on another machine or move static routes. Configure both sides together. Example on ingress, reversing local/remote and inner/peer on the other host:

```toml
[backup]
local = "2001:db8::1"
remote = "2001:db8::2"
inner = "10.77.1.1"
peer = "10.77.1.2"
```

In run mode the ingress checks all configured paths in parallel. Three consecutive misses by default and a responding alternate path can trigger emergency switching even during cooldown, subject to the configured service check above. For slower degradation the base score uses the latest 12 samples using mean RTT in ms + twice the mean absolute change between successful RTTs + 5 per percentage point of loss. For routing, an isolated miss receives a reduced weight of 0.5 per percentage point. Raw loss remains visible. Switching requires at least eight samples on each path, three consecutive wins, no higher loss and a score improvement above both 25% and 15 points. After a switch, quality decisions pause for 30 seconds. Primary can win again within 5% plus two points of the backup score.

Only new forwarded flows switch. Existing TCP sessions may need to reconnect and UDP flows may retain a NAT mapping until timeout. Allow GRE on both paths and ICMP between both inner pairs. Use the packaged menu for backup changes or remove the instance using its original config before reapplying.

The controller learns a per-path mean RTT for each UTC hour with exponential smoothing. It saves the averages every five minutes and uses them as a small score adjustment (at most 2.5 points per path). Three markedly slower probes trigger a warning. Failed probes with rising receive counters suggest possible asymmetric loss or ICMP filtering. Neither symptom proves a specific cause.

## Automatic monitoring

- Run `sudo grectl dashboard` for rates, RTT, jitter, loss, MTU, drops, host CPU and process memory. The first frame shows the latest complete rate window when available. Use `sudo grectl profile` for JSON, `sudo grectl metrics` for Prometheus and `sudo grectl health` for the latest report. Health exit status measures tunnel reachability. Inspect `service.ok` separately.
- A default 4-second probe interval becomes 1 second after a missed active-path probe or warning, 2 seconds during high variation and 5 seconds on a stable path. Route Netlink events trigger early checks. Link counters come from RTNETLINK when available, with sysfs as a fallback. Periodic audits run every 20 seconds, or every 4 seconds without Netlink. Configuration changes still use iproute2 and nftables.
- DF probes start at the local MTU budget. Two failed large probes with small packets still succeeding trigger a search for a smaller working size. After five minutes grectl briefly tests the ceiling again and rolls back on failure. Set a top-level `mtu` to disable discovery. Forwarded TCP handshakes use route-based MSS clamping.
- Ingress tries one configured destination TCP port per round, normally rotating at intervals of at least 15 seconds. The handshake sends no application data but may appear in service logs. Set top-level `service_checks = false` for sensitive or single-client services. By default UDP uses passive translated reply counters that reset on table replacement. Silence is inconclusive. A recent successful TCP check can favor an alternate when the active path failed the same destination check. A differing TCP result triggers a separate test on the same port after at least three seconds. Switching on service health requires the second failure, an available alternative and three qualifying monitor cycles. Check `service_paths` and `active` in the health report.
- At 80% conntrack utilization the profile warns. At 90% it pauses optional TCP checks. The auto tuner can raise the host limit once when it equals the bucket count and usage reaches 80%. Growth is capped at 25%, budgeting 1 KiB per entry within 2% of effective RAM. No session flushing or timeout changes. This limit can affect other services. An existing limit equal to the bucket count is indistinguishable from a default. Use the balanced profile to disable this adjustment.

## Architecture

[![Linux](https://github.com/dr-hoseyn/grectl/actions/workflows/linux.yml/badge.svg)](https://github.com/dr-hoseyn/grectl/actions/workflows/linux.yml)

Rust control plane for point-to-point Linux GRE over IPv4 or IPv6. The kernel handles GRE and connection tracking. The ingress host forwards only selected TCP and UDP ports to the service on the other end.

**Experimental.** Validate in an isolated lab before deployment. The test report describes the measured paths and their limitations. GRE has no authentication or confidentiality. A GRE key is a selector. Use an authenticated, encrypted underlay or appropriate end-to-end protection for sensitive traffic.

## Traffic path

```text
client -> ingress public IPv4:443 -> DNAT and SNAT -> GRE -> service 10.77.0.2:8443
client <- ingress public IPv4:443 <- reverse translation <- GRE <- reply
```

On the primary path the service sees 10.77.0.1. Account for this when configuring logs, allowlists and per-client rate limits. Linux IP forwarding is required on ingress. Existing firewall policy still applies. The daemon does not modify global sysctls. The one-command installer can enable forwarding.

## Build and test

On a disposable Ubuntu 24.04 or Debian host with current stable Rust (1.89+), iproute2, iputils-ping, nftables, coreutils, Python 3 and kernel GRE support:

```sh
cargo test --locked
cargo build --release --locked
sudo bash tests/netns.sh
```

The integration test requires network administration privileges, creates three temporary namespaces and exercises the client, ingress and service. It never uses the public Internet for test packets. See [testing and benchmarking](TESTING.md).

## Alternative manual installation from source

1. Check routes and allow the selected transport only between the two endpoints as described above. Permit ICMP echo between inner addresses for monitoring and permit necessary path MTU feedback. Review ingress forwarding policy and host filtering. Keep an independent console available.
2. Build and run `sudo sh packaging/install.sh` on each machine. It installs the binary and unit without starting them. Back up any existing installation first.
3. On ingress, use [iran.toml](examples/iran.toml) as the template. On the service host, use [foreign.toml](examples/foreign.toml). Replace the documentation addresses with your own endpoints. Use distinct unused inner addresses. Save as `/etc/grectl/gre1.toml`, root-owned mode 0600. The instance name and config name must match. Reserve all custom SSH ports via `management_ports`. TCP 22 is always reserved. Do not overlap local services or other forwarding rules.
4. Bind the destination service to its inner address. Validate the plans. On ingress check `sysctl net.ipv4.ip_forward` is 1. Configure any prerequisite changes separately under your own network policy.

```sh
sudo grectl config validate
sudo grectl plan
sudo systemctl enable --now grectl@gre1
sudo grectl status
sudo grectl diagnose
sudo grectl health --json
sudo journalctl -u grectl@gre1 -n 30
```

Start the service host first. Verify both inner probes and an actual client request before directing traffic to the ingress. Initial apply installs the configured forwarding table even if the remote service is offline. For a staged rollout, start with no forward blocks and add them by reload after both probes succeed.

## Port rules

```toml
[[forward]]
protocol = "both"
ports = ["8080", "10000-10002"]
targets = ["80", "20000-20002"]
```

Use one of `tcp`, `udp`, `both`. Entries are strings. Omitting targets preserves port numbers. Equal-width ranges map by offset, so 10001 maps to 20001. Overlapping inputs for the same protocol are rejected. Shifted ranges use chunks of explicit netfilter maps. Test very large changes for transaction size limits. Rules apply to packets entering non-tunnel interfaces for the specified local address. Limit sources and interfaces using existing host policy.

## Operations

Use `-c FILE` for another tunnel. Each instance needs distinct addresses, interfaces, route prefixes and non-overlapping ingress rules. Cross-instance conflicts are not detected. Use one writer per host network resource.

| Command | Behavior |
|---|---|
| `config validate`, `plan` | Offline checks and proposed configuration with the initial nft batch |
| `apply`, `tunnel create`, `tunnel up` | Reconcile once with no background process |
| `run` | Reconcile periodically, write health reports and log transitions |
| `config reload` | Request SIGHUP via systemd. An accepted reload schedules a new check immediately. Check the journal and profile for the result |
| `tunnel list`, `status`, `tunnel inspect` | Kernel devices, routes, counters and last probe report |
| `diagnose` | Local MTU budget, sysctls and two probe sizes with DF |
| `health` | Last report, exit 2 for stale or unhealthy |
| `resources` | Effective CPU and memory budget, BBR availability and automatic tuning candidates |
| `metrics` | Prometheus text for one instance. Use a protected collector |
| `tunnel down --confirm`, `tunnel delete --confirm` | Remove managed network objects and retain TOML |

Default output is formatted JSON. `--json` emits compact JSON and for metrics returns the health report. Errors go to stderr with exit 1. Reload changes ports, management exclusions, probe settings and MTU. Existing tracked flows may continue on previous translations. Run `sudo grectl config backup` before editing. It creates a sibling `.toml.bak` without overwriting an earlier backup. For endpoint, static route or GRE header changes, stop and remove with the **original** TOML, then apply the new configuration.

Stopping the daemon leaves networking intact. For a packaged gre1 deployment, use `sudo grectl-setup remove && sudo apt-get purge -y grectl`. Modified configuration and host forwarding are preserved. Add `--restore-forwarding` to the remove command only if no other service needs forwarding and this installation enabled it. Dependencies stay installed. For a legacy installation, back up your configuration and remove the old installation before switching to the package. The following commands apply only to source installations:

```sh
sudo systemctl disable --now grectl@gre1
sudo grectl tunnel delete --confirm
sudo sh packaging/uninstall.sh
```

Keep `/var/lib/grectl` private and persistent. Never delete ownership records while the link exists. See [architecture, troubleshooting and safety limits](OPERATIONS.md).
