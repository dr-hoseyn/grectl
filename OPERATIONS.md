# Operating model

## Boundaries

Each grectl instance owns a primary Linux GRE interface and up to eight optional backup devices, its point-to-point IPv4 address, optional main-table routes marked with protocol 242 and a private IPv4 nftables table. The service side normally needs no NAT table. The manager listens for route, link and address events on Netlink and uses iproute2 and nft for changes. Rust performs no packet forwarding. This keeps the implementation synchronous and auditable at the cost of spawning short-lived utilities on each poll. The daemon requires no inbound management port.

The controller uses serde for strict configuration and state, toml for the input format, serde_json for kernel tool output and reports, ipnet for validated prefixes, anyhow for error context and signal-hook for Unix shutdown/reload. There is no custom crypto or application unsafe code.

System prerequisites include ip_gre support and CAP_NET_ADMIN plus CAP_NET_RAW. The systemd unit limits capabilities and makes system paths read-only. Protect the binary, configuration, state and entire command search path from untrusted writers. Only use GRECTL_STATE for a private trusted directory in tests. Commands run with elevated network privileges. No secrets belong in TOML. Snapshots contain endpoint addresses and GRE keys in plain text. Review diagnostics before sharing.

## Transport configuration

Use the same mode, address order and UDP ports at both ends. In TOML, omit `fou_port` for native GRE or set it to the UDP port for that path. The wizard renders `--mode auto` as a native primary and a keyed FOU backup on the same pair. It reserves one backup slot and uses separate inner addresses. Make the service reachable on each path. The GRE key distinguishes interfaces and provides no authentication.

For FOU check `ip -4 fou show` or `ip -6 fou show`. The UDP listener must use the configured local and peer addresses, peer port and protocol 47. A conflicting listener stops setup. The manager recreates missing managed registrations and removes its own on deletion. Check UDP filtering and any port translation in both directions. Use `sudo grectl doctor` and verify the actual service under load before choosing a permanent transport.

## Reconciliation

1. Read the current kernel state, persisted instance record and route to the outer remote. Refuse existing unowned interfaces or conflicting nftables tables.
2. Validate local MTU and selected routes. Never set the default route, flush shared tables, rewrite sysctls or modify the administrator's filter policy. Static routes are opt-in. Avoid any subnet overlapping management, DNS or existing service routes. A more-specific static route can redirect management traffic even if the default route stays in place.
3. Add missing objects, apply the NAT batch in one nft transaction and atomically rename the state file. Failed applies attempt compensating operations. There is no cross-kernel transaction. Concurrent privileged edits, process kills and power loss can leave partial state. Stop competing writers. Inspect ownership before manual cleanup. Do not assign routes, addresses or policy objects to an interface managed by grectl.
4. Poll each instance independently. A missing owned object can be restored. An observed mismatch in an existing interface, IPv4 address, managed route or table blocks reconciliation for that instance and logs a warning. A manually deleted object can reappear. For permanent removal stop the unit, use the delete command and update the configuration. Backoff and jitter limit retries. The file lock prevents concurrent grectl writers for the same name and state directory.

## Backup continuity

On an ingress host with forwarding enabled and a configured backup, the daemon can exclude a manually disabled primary from probes. It checks the saved configuration, link identity and attributes other than the UP flag, the peer address, configured route conflicts and the owned firewall. The normal failure threshold still applies. The switch validates the selected target and checks the firewall again. Restore the original link state to let the primary rejoin normal selection. Do not rely on disabling one interface to stop forwarding on other paths.

A healthy active path can coexist with errors in `profile.path_errors`. `grectl_path_blocked` reflects exclusion at the last audit. `grectl_path_present` reflects the current link name in the kernel, independent of ownership or reachability. Per-path bytes, packets, errors and drops use the labels `primary`, `backup`, `backup2` and so on. The unlabelled RX/TX series still count the primary only. Query received bits per second per tunnel with `8 * rate(grectl_path_bytes_total{direction="rx"}[1m])`. Interface replacement can reset counters.

Confirmed deletion runs ownership checks on every configured path before the first removal. It repeats checks for each path during removal. A concurrent edit or kernel failure during that phase can still leave partial state.

## Missing echo replies

A missed ICMP probe still increases the loss counters. The selector waits for the configured failure threshold before an outage decision. If the active path is eligible for TCP outage checks, the ingress attempts a fresh 650 ms TCP connect on the same configured destination port across eligible paths. It prefers the port used in the current outage, then a previously successful scheduled port, then the current rotation target. It verifies the peer route and the local address of a successful socket. A previously observed handshake alone cannot keep a path active.

- If the active path succeeds, it remains active and quality switching pauses for 30 seconds. The usual split policy may still reduce the share of paths with high echo loss.
- If the active check fails and an alternate answers ICMP, normal emergency selection applies. If all echo probes fail, a switch with reason `tcp_outage` requires two matching comparisons 3â€“12 seconds apart on the same port, with the same active path failing and the same alternative succeeding both times.
- The TCP outage check is skipped for blocked paths, when service checks are disabled, when no TCP target exists, when an explicit UDP echo target is configured or when measured conntrack use reaches 90%. ICMP failover remains available. A configured UDP echo target enables the UDP checks below.

The `outage_tcp` record identifies the path that was active **before** the decision. A list of confirmed alternative indexes is provided in `confirmed`. The root `active` field identifies the resulting path. A successful check during an echo outage produces `tcp_reachable` with `grectl_tcp_reachable_without_echo 1` and `grectl_probe_success 0`. Check the stale flag and timestamps. The scheduled `service` report has its own timestamp. A TCP handshake does not prove that the application returned data or that UDP is usable.

### Explicit UDP echo target

An ingress `udp_echo_port` selects UDP evidence for outage decisions even when TCP ports are present. The scheduled TCP rotation is still available during normal operation. Each eligible path sends one 96-byte datagram in parallel with ICMP probing. A connected socket bound to that path's inner address accepts only the expected peer and port. The reply must match the request byte for byte. The tag is for correlation only and provides no authentication.

A timeout, refused request or mismatched response is a missed sample. A blocked interface, missing route, failed local bind or unsent probe provides no observation and does not increase the UDP loss denominator. The rolling UDP window covers up to 60 seconds. Conntrack pressure is sampled before starting the probes each round. At 90% or higher optional service probes pause. The passive reply counters remain separate.

After repeated ICMP loss the current round appears under `outage_udp`. The same two-comparison rule applies when all ICMP probes fail. The switch reason is `udp_outage`. With a valid reply on the resulting active path, the daemon reports `udp_reachable` and exports `grectl_udp_reachable_without_echo 1`. ICMP loss and RTT stay independent. A UDP-only configuration without an echo target continues to use ICMP for outage decisions.

## MTU discovery

With no fixed MTU, the daemon checks a full-size IPv4 echo with DF and a small control echo after a failure. Two size failures with successful small probes on the same saved link start a read-only search. It tests multiples of eight from 576 up to, but excluding, the current MTU. A search sends at most 15 size probes, including a recheck at the original size and a second success at the selected size. Results older than 15 seconds are discarded. The worker cannot configure the network.

While a confirmation or search is pending, the daemon requests a one-second monitoring interval. This is a scheduling target. The initial probes and the five-minute ceiling retry still run in the daemon. A failed reachability check cancels the pending search. On acceptance the daemon checks configuration, local budget, saved snapshot, live link identity, peer address and peer route. A path change with identical local properties can still escape detection. The search assumes a stable size threshold. Random loss or ICMP filtering can bias the result downward.

The metric `grectl_path_mtu_searching` is one while a search is pending. A zero value alone does not establish that the current MTU works. Compare the MTU with an actual service transfer and with `grectl diagnose`, which probes the local ceiling. Existing TCP sessions may retain the MSS negotiated during their handshake.

## Diagnosis

- **Connection not working:** Compare the on-host address with local, check the outer route, the chosen transport in both directions and provider support. The examples assume directly addressable endpoints. Do not treat successful public ICMP as a GRE test.
- **Unreachable:** Each host sends an independent ICMP echo through the GRE device. Defaults are one probe per four seconds, one-second timeout, three consecutive losses. Probe cadence varies with recent loss and jitter. Missing replies alone never authorize link recreation. An ICMP filter, overloaded peer or path failure may all look alike. A successful echo does not test the actual service.
- **Echo succeeds, client fails:** Check the service bind address, forwarding policy on ingress, reverse-path filtering, NAT chain precedence, existing conntrack state and return route. GRE management cannot restore a remote service. Use a fresh client connection after a port reload.
- **Small packets work:** Automatic MTU subtracts 20 bytes for IPv4 or 40 for IPv6, four for GRE, four for an optional key and eight for optional FOU, from the smaller known route/device budget. Explicit mtu must fit. IPv6 uses disabled encaplimit. TTL defaults to 64 and TOS to zero. A large DF echo failure suggests investigating PMTU, ICMP and hidden encapsulation. It cannot prove a particular cause. Measure the path and set a lower manual MTU when necessary.
- **Conflict after reboot:** Review journal and compare the saved record with ip and nft output. Prevent other managers from restoring the same devices or tables. A stale record never authorizes adopting a replacement device with a new interface index.

## Security scope

Both modes lack confidentiality, authentication and replay protection. Restrict native IP protocol 47 or the configured FOU UDP ports to the peer and restrict forwarded services to their intended audience. For an existing WireGuard or IPsec deployment, route the outer endpoints through the independently secured network and account for its effective MTU. grectl does not provision keys, verify IPsec coverage or enforce an encrypted path. Check these policies separately. No REST API or remote shell is exposed. Only CLI metrics are provided.
