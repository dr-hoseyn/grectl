# grectl

[![Linux](https://github.com/dr-hoseyn/grectl/actions/workflows/linux.yml/badge.svg)](https://github.com/dr-hoseyn/grectl/actions/workflows/linux.yml)

Rust control plane for point-to-point Linux GRE over IPv4. The kernel handles GRE and connection tracking. The ingress host forwards only selected TCP and UDP ports to the service on the other end.

**Experimental.** Validate in an isolated lab before deployment. No real WAN path or sustained throughput is certified. GRE has no authentication or confidentiality. A GRE key is a selector. Use an authenticated, encrypted underlay or appropriate end-to-end protection for sensitive traffic.

## Traffic path

```text
client -> ingress public IPv4:443 -> DNAT and SNAT -> GRE -> service 10.77.0.2:8443
client <- ingress public IPv4:443 <- reverse translation <- GRE <- reply
```

The service sees 10.77.0.1. Account for this when configuring logs, allowlists and per-client rate limits. Linux IP forwarding is required on ingress. Existing firewall policy still applies. The manager does not enable forwarding or change global sysctls.

## Build and test

On a disposable Ubuntu 24.04 or Debian host with current stable Rust (1.89+), iproute2, iputils-ping, nftables, coreutils, Python 3 and kernel GRE support:

```sh
cargo test --locked
cargo build --release --locked
sudo bash tests/netns.sh
```

The integration test requires network administration privileges, creates three temporary namespaces and exercises the client, ingress and service. It never uses the public Internet for test packets. See [testing and benchmarking](TESTING.md).

## Configure

1. Ensure both endpoints have local IPv4 addresses, routes to each other and bidirectional IP protocol 47. Allow GRE only from the expected peer at the perimeter. Permit ICMP echo between inner addresses for monitoring and permit necessary path MTU feedback. Review ingress forwarding policy and host filtering. Keep an independent console available.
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
| `config reload` | Request SIGHUP via systemd. Check journal for success |
| `tunnel list`, `status`, `tunnel inspect` | Kernel devices, routes, counters and last probe report |
| `diagnose` | Local MTU budget, sysctls and two probe sizes with DF |
| `health` | Last report, exit 2 for stale or unhealthy |
| `metrics` | Prometheus text for one instance. Use a protected collector |
| `tunnel down --confirm`, `tunnel delete --confirm` | Remove managed network objects and retain TOML |

Default output is formatted JSON. `--json` emits compact JSON and for metrics returns the health report. Errors go to stderr with exit 1. Reload changes ports, management exclusions, probe settings and MTU. Existing tracked flows may continue on previous translations. Run `sudo grectl config backup` before editing. It creates a sibling `.toml.bak` without overwriting an earlier backup. For endpoint, static route or GRE header changes, stop and remove with the **original** TOML, then apply the new configuration.

Stopping the daemon leaves networking intact. To remove an instance:

```sh
sudo systemctl disable --now grectl@gre1
sudo grectl tunnel delete --confirm
sudo sh packaging/uninstall.sh
```

Keep `/var/lib/grectl` private and persistent. Never delete ownership records while the link exists. See [architecture, troubleshooting and safety limits](OPERATIONS.md).
