#!/usr/bin/python3 -I
"""Host TCP defaults and optional single-queue GRE receive steering."""

import fcntl
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import tempfile
from typing import NamedTuple
import re

ROOT = Path("/var/lib/grectl")
STATE = ROOT / "performance.state"
PROFILE = ROOT / "performance.profile"
NET = Path("/proc/sys/net/ipv4")
DEV = Path("/sys/class/net")
CC = NET / "tcp_congestion_control"


def read(path):
    return " ".join(path.read_text().split())


def save(path, data):
    if path.exists() and json.loads(path.read_text()) == data:
        return
    tmp = path.with_suffix(".new")
    tmp.write_text(json.dumps(data) + "\n")
    tmp.replace(path)


def mask(cpus):
    bits = sum(1 << cpu for cpu in set(cpus))
    s = f"{bits:x}"
    s = s.zfill((len(s) + 7) // 8 * 8)
    return ",".join(s[n : n + 8] for n in range(0, len(s), 8))


def normalized(path, value):
    if path.name in ("rps_cpus", "xps_cpus"):
        return hex(int(value.replace(",", ""), 16))
    return " ".join(value.split())


def resource_limits(cpus, ram, membership, base=Path("/sys/fs/cgroup")):
    # Keep the physical, soft and hard limits separate for diagnostics.
    quotas = []
    memory = {"max": [], "high": []}
    for entry in membership.splitlines():
        parts = entry.split(":", 2)
        if len(parts) != 3:
            continue
        _, names, relative = parts
        controllers = names.split(",")
        if not names:
            root = base
        elif "cpu" in controllers or "memory" in controllers:
            root = base / names
            if not root.is_dir():
                root = base / ",".join(sorted(controllers))
            if not root.is_dir():
                root = base / ("cpu" if "cpu" in controllers else "memory")
        else:
            continue
        path = root
        for component in ("", *Path(relative.strip("/")).parts):
            if component == "..":
                break
            path = path / component
            try:
                if not names:
                    quota, period = read(path / "cpu.max").split()
                elif "cpu" in controllers:
                    quota = read(path / "cpu.cfs_quota_us")
                    period = read(path / "cpu.cfs_period_us")
                else:
                    quota, period = "max", "1"
                if quota != "max" and int(quota) > 0 and int(period) > 0:
                    quotas.append(int(quota) / int(period))
            except (OSError, ValueError, OverflowError):
                pass
            files = {"max": "memory.max", "high": "memory.high"}
            if names:
                files = {"max": "memory.limit_in_bytes"} if "memory" in controllers else {}
            for kind, filename in files.items():
                try:
                    value = read(path / filename)
                    if value != "max" and int(value) >= 0:
                        memory[kind].append(int(value) // 1048576)
                except (OSError, ValueError):
                    pass
    return {
        "allowed_cpus": list(cpus),
        "quota_cores": min(quotas, default=None),
        "cpu_budget": min([float(len(cpus)), *quotas]),
        "host_ram_mib": ram,
        "memory_max_mib": min(memory["max"], default=None),
        "memory_high_mib": min(memory["high"], default=None),
        "effective_ram_mib": min([ram, *memory["max"], *memory["high"]]),
    }


def budget(cpus, ram, membership, base=Path("/sys/fs/cgroup")):
    report = resource_limits(cpus, ram, membership, base)
    return report["cpu_budget"], report["effective_ram_mib"]


def resources():
    cpus = sorted(os.sched_getaffinity(0))
    ram = int(Path("/proc/meminfo").read_text().split("MemTotal:")[1].split()[0]) // 1024
    return resource_limits(cpus, ram, Path("/proc/self/cgroup").read_text())


def limits(profile, capacity, ram_mb):
    # Only adjust ceilings. Existing larger administrator values take precedence.
    if profile == "balanced" or ram_mb < 1536 or capacity < 1:
        return 0
    memory_cap = 32 if ram_mb >= 7680 else 16 if ram_mb >= 3584 else 8
    cpu_cap = 32 if capacity >= 8 else 16 if capacity >= 4 else 8
    return min(memory_cap, cpu_cap) if profile == "auto" else memory_cap


def queues():
    for name in ("gre1", "gre1_b", *(f"gre1_{i}" for i in range(2, 9))):
        device = DEV / name
        try:
            if read(device / "ifalias") != "grectl:" + name:
                continue
            rx = list((device / "queues").glob("rx-*"))
            if len(rx) == 1 and (rx[0] / "rps_cpus").exists():
                yield rx[0] / "rps_cpus"
        except OSError:
            continue


def transmit_targets(state, cpus, base=DEV, senders=None):
    targets = {}
    if len(cpus) < 2:
        return targets
    for name in ("gre1", "gre1_b", *(f"gre1_{i}" for i in range(2, 9))):
        if senders is not None and name not in senders:
            continue
        dev = base / name
        try:
            if read(dev / "ifalias") != "grectl:" + name:
                continue
            queues_tx = sorted((dev / "queues").glob("tx-*/xps_cpus"))
            if not 2 <= len(queues_tx) <= len(cpus):
                continue
            # Only claim a complete set of unused masks.
            for path in queues_tx:
                old = state.get(str(path))
                expected = old["set"] if old else "0"
                if (old and index(path) != old["index"]) or normalized(path, read(path)) != normalized(path, expected):
                    break
            else:
                for i, path in enumerate(queues_tx):
                    targets[str(path)] = mask(cpus[i::len(queues_tx)])
        except (ValueError, OSError):
            continue
    return targets


class Traffic(NamedTuple):
    busy: bool = False
    rate: float = 0
    drops: float = 0


def queue_sample(rec, counters, tx, sizes, now):
    # Preserve the three old counters and total bytes for downgrade.
    prev = rec.get("counts", counters)
    old_tx = rec.get("tx_packets", tx)
    old_sizes = rec.get("direction_bytes")
    seconds = now - rec.get("at", now)
    rec.update(counts=counters, tx_packets=tx, at=now, bytes=sum(sizes), direction_bytes=sizes)
    if (
        not 0 < seconds <= 900
        or len(prev) != 3
        or not old_sizes or len(old_sizes) != 2
        or any(a > b for a, b in zip(prev, counters))
        or tx < old_tx
        or any(a > b for a, b in zip(old_sizes, sizes))
    ):
        return {"rx": Traffic(), "tx": Traffic()}
    rx, rx_drops, tx_drops = (b - a for a, b in zip(prev, counters))
    total = rx_drops + tx_drops

    def sample(i, packets, drops):
        busy = packets >= 20000 * seconds or (total >= 10 and drops > 0)
        return Traffic(busy, (sizes[i] - old_sizes[i]) / seconds, drops / seconds)

    return {"rx": sample(0, rx, rx_drops), "tx": sample(1, tx - old_tx, tx_drops)}


def direction(key):
    return "rx" if key in ("gro", "rps") else "tx"


def features(name):
    result = subprocess.run(["ethtool", "-k", name], text=True, capture_output=True, timeout=4)
    return {
        key: m[1]
        for key, field in (
            ("gro", "generic-receive-offload"),
            ("gso", "generic-segmentation-offload"),
            ("tso", "tcp-segmentation-offload"),
        )
        if (m := re.search("^" + field + r": (on|off)$", result.stdout, re.M))
    }


def steer(cpus, loads):
    # A missing sample is not a busy CPU. Require two measured alternatives.
    if sum(i in loads and loads[i] < 95 for i in cpus) < 2:
        return cpus
    return [i for i in cpus if i not in loads or loads[i] < 95]


def recent_health():
    try:
        h = json.loads((ROOT / "gre1.health").read_text())
        if h.get("state") != "stopped" and 0 <= time.time() - h["checked"] < 90:
            return h
    except (OSError, ValueError, TypeError, KeyError, AttributeError):
        pass
    return {}


def cpu_loads(h):
    try:
        ids = h["adaptive"]["core_ids"]
        loads = h["adaptive"]["cores"]
        if not isinstance(ids, list) or not isinstance(loads, list) or len(ids) != len(loads):
            return {}
        if any(type(i) is not int or i < 0 for i in ids) or len(set(ids)) != len(ids):
            return {}
        if any(type(v) not in (int, float) or not 0 <= v <= 100 for v in loads):
            return {}
        return dict(zip(ids, loads))
    except (OSError, ValueError, TypeError, KeyError, AttributeError):
        return {}


def resource_report():
    report = resources()
    cpus = report["allowed_cpus"]
    loads = cpu_loads(recent_health())
    capacity, ram = report["cpu_budget"], report["effective_ram_mib"]
    report.update(
        cpu_load_percent={i: loads[i] for i in cpus if i in loads},
        auto_steering_candidates=steer(cpus, loads),
        auto_base_buffer_mib=limits("auto", capacity, ram) or None,
        tcp_default=read(CC),
        bbr_available=available(),
    )
    return report


def udp_limits(state, ram, pressure, base=NET):
    targets = {}
    for name in ("udp_rmem_min", "udp_wmem_min"):
        path = base / name
        try:
            original = int(state.get(str(path), {}).get("initial") or read(path))
            limit = 16384 if ram >= 8192 else 8192
            if pressure and ram >= 2048 and original < limit:
                targets[str(path)] = str(limit)
        except (OSError, ValueError):
            continue
    return targets


def feedback():
    h = recent_health()
    if not h:
        return {}, False
    loads = cpu_loads(h)
    try:
        lines = [
            l.split()
            for l in Path("/proc/net/snmp").read_text().splitlines()
            if l.startswith("Udp:")
        ]
        values = dict(zip(*lines))
        errors = sum(int(values[k]) for k in ("RcvbufErrors", "SndbufErrors"))
        file = ROOT / "udp.state"
        prev = json.loads(file.read_text()) if file.exists() else {}
        boot = read(Path("/proc/sys/kernel/random/boot_id"))
        busy = prev.get("boot") == boot and errors > prev.get("errors", errors)
        until = (
            time.monotonic() + 120
            if busy
            else prev.get("until", 0)
            if prev.get("boot") == boot
            else 0
        )
        save(file, dict(boot=boot, errors=errors, until=until))
        return loads, time.monotonic() < until
    except (OSError, ValueError, TypeError, KeyError, AttributeError):
        return loads, False


def queue_trial(rec, desired, values, traffic, now):
    """Test one change under sustained demand. Prefer rollback on weak evidence."""
    trial = rec.pop("trial", None)
    if trial:
        key, before, previous, baseline, lost, started = trial
        if key in rec["owned"] and values.get(key) == rec["owned"][key][1]:
            _, rate, drops = traffic[direction(key)]
            gain = rate >= baseline * 1.05 and drops <= lost
            safer = lost > 0 and drops < lost and rate >= baseline * 0.95
            if key in desired and 0 < now - started <= 150 and (gain or safer):
                rec["action"] = "kept " + key
            else:
                rec["action"] = "reverted " + key
                rec.setdefault("cool", {})[key] = now + 900
                rec["rollback"] = [key, before, previous]
    for k, until in rec.get("cool", {}).items():
        if now < until:
            desired.pop(k, None)
    if "rollback" in rec:
        k, before, previous = rec["rollback"]
        if previous is not None and k in rec["owned"]:
            desired[k] = before
        else:
            desired.pop(k, None)
    pending = None
    for k in list(desired):
        if k not in values or k in rec["manual"] or values[k] == desired[k]:
            continue
        if k == "rps" and k not in rec["owned"] and values[k] != "0x0":
            desired.pop(k)
            continue
        if "rollback" in rec and rec["rollback"][0] == k:
            continue
        busy, rate, drops = traffic[direction(k)]
        if trial or "rollback" in rec or pending or not busy or rate <= 0:
            if k in rec["owned"]:
                desired[k] = values[k]
            else:
                desired.pop(k)
        else:
            pending = [k, values[k], rec["owned"].get(k), rate, drops, now]
    return pending


def finish_queue_write(rec, values):
    """Resolve an interrupted write using the kernel value on the same device."""
    change = rec.get("writing")
    if not change:
        return
    key, before, target, keep, trial = change
    if key not in values:
        raise OSError("cannot verify pending change to " + key)
    current = values[key]
    if current == target:
        if keep:
            initial = rec["owned"].get(key, [before])[0]
            rec["owned"][key] = [initial, target]
        else:
            rec["owned"].pop(key, None)
        if trial:
            rec["trial"] = trial
            rec["action"] = "testing " + key
    elif current != before:
        rec["owned"].pop(key, None)
        if key not in rec["manual"]:
            rec["manual"].append(key)
        print("Preserving external queue change:", key, file=sys.stderr)
    del rec["writing"]


def queue_value(dev, queue, key):
    if key == "rps":
        return normalized(queue, read(queue))
    if key == "txqueuelen":
        return read(dev / "tx_queue_len")
    return features(dev.name).get(key)


def hardware(profile, cpus, capacity, ram, restoring=False):
    # Restrict adjustments to grectl single-queue GRE devices. Never change WAN NIC flags.
    path = ROOT / "queues.state"
    data = json.loads(path.read_text()) if path.exists() else {}
    active = {}
    now = time.monotonic()
    boot = read(Path("/proc/sys/kernel/random/boot_id"))
    data = current_boot(data, boot)
    for queue in queues():
        dev = queue.parents[2]
        try:
            name = dev.name
            idx = index(queue)
            rec = data.get(name, {})
            if rec.get("index") != idx or rec.get("boot") != boot:
                rec = {"index": idx, "owned": {}, "manual": [], "boot": boot}
            active[name] = rec
            if restoring:
                traffic = {}
            else:
                counters = [
                    int(read(dev / "statistics" / k))
                    for k in ("rx_packets", "rx_dropped", "tx_dropped")
                ]
                tx = int(read(dev / "statistics" / "tx_packets"))
                sizes = [int(read(dev / "statistics" / k)) for k in ("rx_bytes", "tx_bytes")]
                traffic = queue_sample(rec, counters, tx, sizes, now)
            busy = {d for d, sample in traffic.items() if sample.busy}
            # Hold each direction independently for one quiet interval.
            high = set()
            if profile == "throughput":
                high = {"rx", "tx"}
            elif profile == "auto":
                high = busy.union(rec.get("last_pressure", []))
            rec["last_pressure"] = sorted(busy)
            rec["directions"] = sorted(high)
            rec["busy"] = bool(high)
            vals = features(name)
            vals["txqueuelen"] = read(dev / "tx_queue_len")
            vals["rps"] = normalized(queue, read(queue))
            finish_queue_write(rec, vals)
            desired = {}
            if high and ram >= 2048 and capacity >= 2 and not restoring:
                desired = {"gro": "on", "gso": "on", "tso": "on"}
                if len(cpus) > 1:
                    desired["rps"] = normalized(queue, mask(cpus))
                if vals["txqueuelen"] == "1000" or "txqueuelen" in rec["owned"]:
                    desired["txqueuelen"] = "2048" if capacity >= 4 else "1500"
            desired = {k: v for k, v in desired.items() if direction(k) in high}
            pending = None
            if profile == "auto" and not restoring:
                pending = queue_trial(rec, desired, vals, traffic, now)
            else:
                rec.pop("trial", None)
            print(name, "pressure", sorted(busy), "active", sorted(high), "features", vals)
            for k, value in vals.items():
                owned = rec["owned"].get(k)
                if owned and value != owned[1]:
                    rec["manual"].append(k)
                    print("Preserving external queue change:", name, k, file=sys.stderr)
                    del rec["owned"][k]
                    continue
                if k in rec["manual"] or (k not in desired and not owned):
                    continue
                if k == "rps" and not owned and value != "0x0":
                    continue
                target = desired.get(k) if k in desired else owned[0]
                if k == "rps":
                    target = normalized(queue, target)
                if target == value:
                    continue
                if index(queue) != idx or read(dev / "ifalias") != "grectl:" + name:
                    break
                trial = pending if pending and k == pending[0] else None
                rec["writing"] = [k, value, target, k in desired, trial]
                save(path, {**data, **active})
                if k == "rps":
                    queue.write_text(
                        mask(
                            [
                                i
                                for i in range(int(target, 16).bit_length())
                                if int(target, 16) & (1 << i)
                            ]
                        )
                        + "\n"
                        if target != "0x0"
                        else "0\n"
                    )
                elif k == "txqueuelen":
                    subprocess.run(
                        ["ip", "link", "set", "dev", name, k, target], check=True, timeout=4
                    )
                else:
                    subprocess.run(["ethtool", "-K", name, k, target], check=True, timeout=4)
                if index(queue) != idx or read(dev / "ifalias") != "grectl:" + name:
                    raise OSError("GRE device changed during queue write")
                if queue_value(dev, queue, k) != target:
                    raise OSError("kernel did not confirm " + k)
                finish_queue_write(rec, {k: target})
                save(path, {**data, **active})
            rec.pop("rollback", None)
        except (OSError, ValueError, subprocess.SubprocessError) as exc:
            print("Queue tuning skipped", exc, file=sys.stderr)
    # A missing queue can be a transient read error. Keep its journal until
    # the interface disappears or a new ifindex makes ownership obsolete.
    for name, old in data.items():
        if name in active or not re.fullmatch(r"gre1(?:_b|_[2-8])?", name):
            continue
        try:
            if read(DEV / name / "ifindex") != old["index"]:
                continue
        except FileNotFoundError:
            continue
        except OSError:
            pass
        active[name] = old
    save(path, active)
    if restoring:
        unresolved = [n for n, r in active.items() if r["owned"] or r.get("writing")]
        if unresolved:
            raise SystemExit("Queue restore incomplete, retry restore for " + ", ".join(unresolved))
        path.unlink(missing_ok=True)
    return {name: r["directions"] for name, r in active.items() if r.get("directions")}


def current_boot(state, boot):
    return {key: entry for key, entry in state.items() if entry.get("boot") == boot}


def reconcile_writes(state):
    """Resolve interrupted updates before calculating new targets."""
    for key, entry in list(state.items()):
        if "before" not in entry:
            continue
        path = Path(key)
        try:
            if index(path) != entry["index"]:
                del state[key]
                continue
            current = normalized(path, read(path))
        except FileNotFoundError:
            if entry["index"] is not None and not path.parents[2].exists():
                del state[key]
                continue
            raise
        if current == normalized(path, entry["before"]):
            if normalized(path, entry["initial"]) == current:
                del state[key]
                continue
            entry["set"] = entry["before"]
        elif current != normalized(path, entry["set"]):
            print("Preserving external change:", key, file=sys.stderr)
        del entry["before"]


def update(state, key, target, boot):
    path = Path(key)
    current = read(path)
    old = state.get(key)
    idx = index(path)
    if old and old.get("index") != idx:
        del state[key]
        old = None
    if old and normalized(path, current) != normalized(path, old["set"]):
        print("Preserving external change:", key, file=sys.stderr)
        return
    if normalized(path, current) == normalized(path, target):
        return
    if not old and path.name in ("rps_cpus", "xps_cpus") and normalized(path, current) != "0x0":
        print("Preserving existing RPS:", key)
        return
    state[key] = {
        "initial": old["initial"] if old else current,
        "set": target,
        "index": idx,
        "boot": boot,
        "before": current,
    }
    # Keep both the last confirmed value and the target until readback.
    save(STATE, state)
    if index(path) != idx or normalized(path, read(path)) != normalized(path, current):
        raise OSError("setting changed before update")
    path.write_text(target + "\n")
    actual = read(path)
    if index(path) != idx or normalized(path, actual) != normalized(path, target):
        raise OSError("kernel did not confirm requested value")
    del state[key]["before"]
    save(STATE, state)
    print(key, current, "->", actual)


def index(path):
    if path.name in ("rps_cpus", "xps_cpus"):
        return read(path.parents[2] / "ifindex")
    return None


def restore(state, keep=()):
    reconcile_writes(state)
    failed = []
    for key, entry in list(state.items()):
        if key in keep:
            continue
        path = Path(key)
        try:
            if index(path) == entry.get("index"):
                current = normalized(path, read(path))
                if current == normalized(path, entry["set"]):
                    path.write_text(entry["initial"] + "\n")
                    actual = read(path)
                    if normalized(path, actual) != normalized(path, entry["initial"]):
                        raise OSError("kernel did not confirm restore of " + key)
                    print("Restored", key, actual)
                elif current != normalized(path, entry["initial"]):
                    print("Preserving external change:", key)
            del state[key]
        except FileNotFoundError as exc:
            if entry.get("index") is not None and not path.parents[2].exists():
                del state[key]
            else:
                failed.append(str(exc))
        except OSError as exc:
            failed.append(str(exc))
    save(STATE, state)
    if failed:
        raise SystemExit("Restore incomplete: " + str(failed))


def available():
    return "bbr" in read(NET / "tcp_available_congestion_control").split()


def load_bbr():
    if available():
        return True
    try:
        subprocess.run(["modprobe", "tcp_bbr"], timeout=10, check=False)
    except (OSError, subprocess.TimeoutExpired) as exc:
        print(exc, file=sys.stderr)
    return available()


def install_bbr():
    # No package operations during boot, status or restore.
    if load_bbr():
        return True
    release = os.uname().release
    if not re.fullmatch(r"[a-z0-9][a-z0-9.+-]*", release):
        return False
    if (
        subprocess.run(
            ["modinfo", "-k", release, "tcp_bbr"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        ).returncode
        == 0
    ):
        print(
            "Module exists but kernel refused loading. Check privileges and kernel logs.",
            file=sys.stderr,
        )
        return False
    if subprocess.run(["systemd-detect-virt", "--quiet", "--container"]).returncode == 0:
        print("Container kernel modules must be installed by the host.", file=sys.stderr)
        return False
    for prefix in ("linux-modules-extra-", "linux-modules-", "linux-image-"):
        package = prefix + release
        version = subprocess.run(
            ["dpkg-query", "-W", "-f=${Version}", package], capture_output=True, text=True
        )
        if prefix == "linux-image-" and version.returncode:
            continue
        spec = package + ("=" + version.stdout.strip() if not version.returncode else "")
        if subprocess.run(
            ["apt-cache", "show", spec], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL
        ).returncode:
            continue
        print("Checking module package", spec, flush=True)
        with tempfile.TemporaryDirectory() as folder:
            if subprocess.run(["apt-get", "download", spec], cwd=folder).returncode:
                continue
            files = list(Path(folder).glob("*.deb"))
            if len(files) != 1:
                continue
            listing = subprocess.run(
                ["dpkg-deb", "--contents", str(files[0])], capture_output=True, text=True
            )
            pattern = (
                r"\./(?:usr/)?lib/modules/"
                + re.escape(release)
                + r"/kernel/net/ipv4/tcp_bbr\.ko(?:\.(?:xz|zst|gz))?$"
            )
            if listing.returncode or not re.search(pattern, listing.stdout, re.M):
                continue
            if subprocess.run(
                [
                    "apt-get",
                    "install",
                    "--no-remove",
                    "--no-install-recommends",
                    "--reinstall",
                    "-y",
                    str(files[0]),
                ],
                stdin=subprocess.DEVNULL,
            ).returncode:
                continue
            subprocess.run(["depmod", "-a", release], check=False)
            return load_bbr()
    return False


def conntrack_target(state, ram, base=Path("/proc/sys/net/netfilter")):
    # Only grow the stock bucket-sized limit under pressure. Keep an owned
    # increase until restore so a transient lull cannot disrupt live flows.
    path = base / "nf_conntrack_max"
    key = str(path)
    if key in state:
        return {key: state[key]["set"]}
    try:
        current = int(read(path))
        used = int(read(base / "nf_conntrack_count"))
        buckets = int(read(base / "nf_conntrack_buckets"))
    except (OSError, ValueError):
        return {}
    if current <= 0 or current != buckets or used * 100 < current * 80:
        return {}
    # Budget 1 KiB per entry at 2% of effective RAM, one step of at most 25%.
    target = min(current * 5 // 4, ram * 1024 // 50)
    return {key: str(target)} if target > current else {}


def apply(profile, bbr, state, boot, refresh=False):
    reconcile_writes(state)
    report = resources()
    cpus, capacity, ram = report["allowed_cpus"], report["cpu_budget"], report["effective_ram_mib"]
    cap = limits(profile, capacity, ram)
    loads, udp_pressure = feedback() if profile == "auto" else ({}, False)
    active = hardware(profile, steer(cpus, loads), capacity, ram)
    if active and profile == "auto" and cap and ram >= 4096 and capacity >= 4:
        cap = max(cap, min(cap + 8, ram // 256, 40))
    print(
        "profile",
        profile,
        "logical CPUs",
        len(cpus),
        "CPU budget",
        capacity,
        "RAM MiB",
        ram,
        "buffer target MiB",
        cap or "unchanged",
    )
    desired = conntrack_target(state, ram) if profile == "auto" else {}
    if profile == "auto":
        desired.update(udp_limits(state, ram, udp_pressure))
    if capacity >= 2 and ram >= 2048 and (profile == "throughput" or (profile == "auto" and active)):
        senders = None if profile == "throughput" else {n for n, dirs in active.items() if "tx" in dirs}
        desired.update(transmit_targets(state, steer(cpus, loads), senders=senders))
    if refresh:
        if str(CC) in state:
            desired[str(CC)] = state[str(CC)]["set"]
    elif bbr:
        if load_bbr():
            desired[str(CC)] = "bbr"
        else:
            print("WARNING: BBR unavailable. Keeping current TCP default.", file=sys.stderr)
    if cap:
        for name in ("tcp_rmem", "tcp_wmem"):
            path = NET / name
            original = state.get(str(path), {}).get("initial") or read(path)
            fields = original.split()
            if int(fields[2]) < cap * 1024**2:
                desired[str(path)] = " ".join(fields[:2] + [str(cap * 1024**2)])
    restore(state, desired)
    for key, value in desired.items():
        try:
            update(state, key, value, boot)
        except OSError as exc:
            print("WARNING: skipped", key, exc, file=sys.stderr)
    print("Active TCP default:", read(CC))


def main(args):
    if args == ["resources"]:
        print(json.dumps(resource_report()))
        return
    os.umask(0o077)
    ROOT.mkdir(mode=0o700, exist_ok=True)
    with (ROOT / "performance.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        state = json.loads(STATE.read_text()) if STATE.exists() else {}
        if args == ["status"]:
            report = resources()
            cpus, capacity, ram = report["allowed_cpus"], report["cpu_budget"], report["effective_ram_mib"]
            print("CPUs:", len(cpus), "CPU budget:", capacity, "RAM MiB:", ram)
            print("TCP default:", read(CC))
            print("Profile:", PROFILE.read_text().strip() if PROFILE.exists() else "disabled")
            for path in (NET / "tcp_rmem", NET / "tcp_wmem", *queues()):
                print(path, read(path))
            return
        boot = read(Path("/proc/sys/kernel/random/boot_id"))
        state = current_boot(state, boot)
        if args == ["restore"]:
            restore(state)
            hardware("balanced", [], 0, 0, True)
            (ROOT / "udp.state").unlink(missing_ok=True)
            PROFILE.unlink(missing_ok=True)
            STATE.unlink(missing_ok=True)
            return
        if args == ["install-bbr"]:
            if not install_bbr():
                print(
                    "WARNING: no usable BBR for the running kernel. Check host kernel support.",
                    file=sys.stderr,
                )
            return
        refresh = args == ["refresh"]
        if refresh:
            if not PROFILE.exists() or json.loads(PROFILE.read_text())[0] != "auto":
                return
            args = json.loads(PROFILE.read_text())
        if args == ["boot"]:
            if not PROFILE.exists():
                return
            args = json.loads(PROFILE.read_text())
            for _ in range(10):
                if (DEV / "gre1").exists():
                    break
                time.sleep(0.5)
        if (
            len(args) != 2
            or args[0] not in ("auto", "balanced", "throughput")
            or args[1] not in ("on", "off")
        ):
            raise SystemExit("Usage: grectl-tune auto|balanced|throughput on|off OR status|resources|restore")
        apply(args[0], args[1] == "on", state, boot, refresh)
        save(STATE, state)
        save(PROFILE, args)


if __name__ == "__main__":
    main(sys.argv[1:])
