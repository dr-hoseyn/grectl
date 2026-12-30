# Host performance settings

## Per-path FOU controller in 0.9.0

A new adaptive device gets its own TBF queue with handle `9a00:`. The controller reads the kernel's transmitted byte count, backlog and drops each monitor cycle. It uses the interval between samples and the actual queue limit. It does not interpret queued bytes as delivered application throughput. A successful increase means the queue sustained load without the configured warning signals.

- After two samples at or above 68% utilization with no pressure, try a 25% increase rounded up, capped at the configured maximum. Require two further loaded samples for confirmation. A trial that falls below 42% utilization returns to the previous stable limit. Traffic ending during a trial can also cause that rollback.
- Pressure includes failed echo, a rise above 1.4 times the recent delay floor plus 12 ms, estimated drop pressure or excessive backlog. Sustained pressure under load reduces a confirmed rate by 20% with a floor of 5 Mbit/s or the lower user ceiling. The cooldown after backoff lasts 45 seconds. Host TCP counters can reinforce an existing signal, but cannot attribute every retransmission to a particular tunnel.
- Burst allowance follows the inner MTU with 50 bytes of headroom and a minimum of 1514 bytes. At a rate change, the queue latency parameter is 75% of the measured delay floor, bounded to 35–100 ms. Existing background DF checks, MTU recovery and routed MSS adjustment continue per path.
- The private `.pace` record includes the last queue settings, endpoint identity and stable rate. On link recreation a matching record up to 24 hours old supplies the initial rate. A normal service restart keeps the live queue. Changed interface identity, queue options or hierarchy pause control. The manager leaves external changes intact.

For complete and comparable calibration samples, the capacity score assigns 30 points each to download and upload deficits, 15 to loss, 10 to measured upload retransmissions, 10 to delay and 5 to jitter. A short Linux TCP_INFO structure or a small upload leaves the retransmission term unavailable. The score is combined with existing service, congestion and recovery checks.

For two independently routed FOU links, use `--mode fou --backup <other-peer-address>` on both hosts and add `--balance` only on ingress. Configure matching endpoint order and permit the corresponding UDP ports. A host considers one or two active paths out of up to nine candidates. Adaptive FOU sharing needs two CPU cores below 95% load and a healthy queue. The scheduler avoids new splits during backoff. Separate addresses alone cannot establish that the routes have independent capacity. A single flow stays on one path.

The Debian package includes a separate host helper. Run the following on each configured package host to reapply the automatic profile.

```bash
sudo grectl-setup tune
sudo grectl-tune status
```

## Effective resource report

Run `grectl --json resources` for compact JSON. This packaged command does not require a configured tunnel. It does not write settings, run the optimizer, load a module or install anything. It shows the limits visible to the caller. A shell, the setup command and a systemd refresh service can run with different affinity or cgroup limits.

| Field | How to interpret it |
| --- | --- |
| `allowed_cpus` | Linux logical CPU IDs in the current affinity mask. Gaps are normal. |
| `quota_cores`, `cpu_budget` | Smallest visible CPU quota in core equivalents, then the smaller of this quota and the affinity count. A null quota means none was detected. |
| `host_ram_mib` | MemTotal visible through procfs, in MiB. |
| `memory_max_mib`, `memory_high_mib` | Lowest visible hard and high memory thresholds, including ancestors. A missing or unlimited threshold is null. |
| `effective_ram_mib` | Minimum of reported total RAM and detected thresholds. The tuner conservatively treats the high threshold as a sizing budget. |
| `auto_base_buffer_mib` | Base automatic TCP buffer ceiling per direction. Null means no automatic increase. Existing settings and later pressure adjustments can differ. |
| `cpu_load_percent`, `auto_steering_candidates` | Recent loads keyed by Linux CPU ID and eligible IDs before the queue, profile and traffic checks. These are candidates, not an applied mask. |
| `tcp_default`, `bbr_available` | Current TCP default and whether the kernel currently lists BBR. |

For example, affinity to eight CPUs, a 1.5-core quota, 8 GiB of RAM and a 1 GiB high threshold give a budget of 1.5 cores and 1,024 MiB. Automatic buffer growth stays off. A quota does not identify specific cores. CPU IDs always come from affinity and the kernel's per-CPU samples.

Core data requires a readable, recent daemon report. If the caller lacks access, try `sudo grectl resources`. An empty load map can also mean startup, a stale report, or a counter reset. A newly online CPU needs two comparable observations. The `adaptive.core_ids` and `adaptive.cores` arrays in the profile use matching positions. Unlabelled old samples are ignored for steering.

## Choosing a profile

| Setup flag | Default TCP algorithm | TCP buffer ceilings | GRE receive processing |
|---|---|---|---|
| `--profile auto` (default) | BBR when available | Scale with CPU, memory and traffic | Adapt under pressure |
| `--profile balanced` | BBR when available | Preserve originals | Preserve originals |
| `--profile throughput` | BBR when available | Raise based on RAM | Enable eligible RPS on 2+ available logical CPUs |

Add `--no-bbr` to skip BBR installation and release any BBR override made by this helper. The installer uses the same flags for iran, foreign and tune. To change only the performance profile after install:

```bash
sudo grectl-tune balanced on
sudo grectl-tune throughput on
sudo grectl-tune auto on
```

Choose one of these commands. The second argument controls BBR. The helper loads available modules when requested. Only the installer attempts package installation. The grectl-performance service restores the selected profile on reboot. It does not install packages at boot. The daemon remains independent of the tuning helper.

## Scope and rollback

- These TCP defaults apply host-wide in the current network namespace. A local TCP sender uses congestion control. GRE forwarding and UDP do not become BBR connections. Existing sockets and listening services can retain old defaults. Check a fresh application connection with `ss -tin`. Schedule any required listener restart separately.
- The installer first checks the active algorithms and tries tcp_bbr. If the module is missing it searches configured APT repositories for packages matching the running kernel. It inspects the package contents before installation, including the module's release path. It can reinstall an already installed kernel image package at the same version to restore missing files. It does not select a new kernel or reboot the host. A container, a restricted VPS, a kernel compiled without BBR or an unavailable package can prevent activation. Inspect warnings and verify with `sysctl net.ipv4.tcp_congestion_control`.
- Auto checks its own CPU affinity, CPU quota, total RAM and visible cgroup v1/v2 limits including parent slices. The systemd timer rechecks every minute. It also samples managed GRE packet and drop counters. It cannot see limits hidden by a hypervisor. The helper uses the smaller target allowed by each column below. Only the maximum fields of tcp_rmem and tcp_wmem are adjusted. Throughput follows the memory column subject to the same minimum CPU requirement. These are starting points for testing. Monitor memory pressure under load. Existing larger limits and minimum/default fields stay intact.
- Receive Packet Steering (RPS) uses the allowed CPU affinity mask on managed single-queue gre1 and backup interfaces when their mask is otherwise zero. It skips existing custom masks. NIC hardware queues, qdiscs, IRQ affinity, CPU isolation and unrelated interfaces are untouched. Cross-CPU work can reduce throughput or raise latency. After a kernel link recreation reapply the profile if necessary.
- Run `sudo grectl-tune restore` to restore tracked values that still match the helper's changes and clear the boot profile. This leaves packages and kernel modules installed. The packaged uninstall script restores settings before removing the helper. Operator changes detected during restoration are preserved. The helper records the boot ID with each planned sysctl or XPS write so an interrupted run can still restore earlier changes from the same boot.

## Interrupted tuning

During the same boot, the helper records the prior value and requested target before a write. It reads back the result. If the process stops in between, the next tuning or restore pass compares the live setting with the record. A previous successful adjustment remains recoverable even when a subsequent write never reached the kernel. A third value is treated as an external edit. A manual write identical to the expected value cannot be distinguished from the helper's own write.

Device records are scoped to a boot and interface index. An interface with a different index does not inherit the previous device's settings. A temporary loss of access to a queue can leave a pending restore. Check the warning, the device alias and the availability of the indicated kernel file. Retry `sudo grectl-tune restore` if you intended to disable tuning. This operation restores all tracked settings it can safely change. Missing traffic counters alone do not prevent queue restoration. Restarting a host resets the scope of the records.

## Automatic buffer targets

| Target per direction | Effective CPUs | RAM (MiB) |
|---|---:|---:|
| Original value | below 1 | below 1536 |
| 8 MiB | 1 to below 4 | 1536-3583 |
| 16 MiB | 4 to below 8 | 3584-7679 |
| 32 MiB | 8 or more | 7680 or more |

For example, eight CPUs with 4 GiB yields 16 MiB. A two-CPU quota with 16 GiB yields 8 MiB. No buffer is preallocated by the helper. Existing larger ceilings stay in place. If the allocation shrinks, previously raised values can be lowered to the new target or restored to the original ceiling. Inspect the timer with `systemctl status grectl-refresh.timer`.

## Load feedback

In auto mode an average of at least 20,000 packets/s in either direction or at least ten new drops in a sample interval triggers the higher target. The two directions are evaluated separately. After upgrade, the first sample establishes both byte counters. If drops trigger the threshold, only directions with new drops qualify. Counter resets and gaps longer than 15 minutes invalidate a sample and prevent accepting a queue trial based on it. Two quiet intervals release each direction independently. GRO and RPS follow receive pressure. GSO, TSO, transmit queue length and eligible XPS masks follow transmit pressure on that device. The host buffer ceiling still reacts to load in either direction. With at least two effective CPUs and 2 GiB the helper can enable supported GRO/GSO, set an unused RPS mask and increase a default 1000-packet GRE queue to 1500 or 2048. Throughput mode requests this continuously when applied. Device changes are tracked by boot and interface index. The helper does not adjust physical NIC offloads. When busy with at least four effective CPUs and 4 GiB, the auto buffer target can grow by up to 8 MiB, capped at 40 MiB. Check the journal for driver restrictions.

### Feedback in 0.6

With a recent health report the auto profile uses per-core load for receive steering on eligible GRE devices. It excludes cores at or above 95% utilization when at least two less busy cores remain. CPU quotas still limit total capacity.

At each refresh the helper compares host UDP send and receive buffer error counters in /proc/net/snmp with its previous sample. An increase opens a 120-second window. With at least 2 GiB of effective RAM it can raise udp_rmem_min and udp_wmem_min to 8 KiB, or 16 KiB at 8 GiB and above. Higher existing settings take precedence. At the first refresh after the window expires it releases its changes unless pressure recurs. These are host-wide minimums under memory pressure. Other UDP applications can also trigger this behavior.

Correlated RTT inflation and TCP retransmissions warrant reviewing the current congestion control algorithm. The daemon reports this condition without changing the host default while connections are active.

### Queue trials in 0.7

On each eligible managed device the auto profile stages at most one new change per sample among GRO, GSO, TSO, RPS and transmit queue length. The next interval must show at least 5% higher byte rate in the affected direction without an increase in drops per second, or fewer drops with at least 95% of baseline throughput. A late evaluation beyond 150 seconds also fails. An unsuccessful new setting is withdrawn and enters a 15-minute cooldown. A change to a previously managed value first restores the prior setting, then normal ownership cleanup applies. These are passive observations under changing demand. Other tuning actions, including host buffer targets, follow their own limits.

A separate XPS check applies only on managed devices with two or more transmit queues and at least one usable CPU per queue. It partitions the available CPU list across unused masks during high load or in throughput mode. A pre-existing nonzero mask prevents claiming the set. This has no effect on a single transmit queue. Use `sudo grectl-tune restore` for tracked tuning changes.

The [active measurement protocol](README.md#directional-path-samples) compares BBR and CUBIC on individual local sockets. It does not set the algorithm for remote clients or existing services. The installer retains its BBR default. Slow samples alone never change that host setting.

## Connection tracking

The auto profile checks the host conntrack table when applied and at each one-minute refresh. If usage reaches 80% and the current limit matches the bucket count, grectl may make one increase of up to 25%. A conservative sizing estimate limits the new entry count to 2% of effective RAM at 1 KiB per entry. This heuristic cannot guarantee actual memory usage. The helper skips unknown or larger limits and keeps its increase until profile change, restore or reboot. An operator change after tuning takes precedence. Choose balanced if you manage these limits separately. See `sudo grectl profile` for current count, limit, percentage and alerts.

## Measure before selecting throughput

Compare balanced and throughput with the same BBR choice. Test one and eight streams in both directions. Check latency, loss and CPU per core under the same load. A single stream is not guaranteed to use all cores. Run `sudo bash tests/netns.sh compare` on a disposable Linux VM after building to exercise manual, managed, BBR-only, auto and throughput modes. Raw results are in bench-results. Shared-runner results cannot predict performance on a specific relay or WAN.

See the Linux documentation on [TCP defaults and buffers](https://docs.kernel.org/networking/ip-sysctl.html) and [receive steering](https://docs.kernel.org/networking/scaling.html).
