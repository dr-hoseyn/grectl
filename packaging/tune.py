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


def budget(cpus, ram, membership, base=Path("/sys/fs/cgroup")):
    # Parent limits can be stricter than the immediate service slice.
    capacity = float(len(cpus))
    for entry in membership.splitlines():
        _, names, relative = entry.split(":", 2)
        controllers = names.split(",")
        if not names:
            root = base
        elif "cpu" in controllers or "memory" in controllers:
            root = base / names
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
                    capacity = min(capacity, int(quota) / int(period))
            except (OSError, ValueError):
                pass
            try:
                value = read(path / ("memory.max" if not names else "memory.limit_in_bytes"))
                if value != "max" and int(value) >= 0:
                    ram = min(ram, int(value) // 1048576)
            except (OSError, ValueError):
                pass
    return capacity, ram


def resources():
    cpus = sorted(os.sched_getaffinity(0))
    ram = int(Path("/proc/meminfo").read_text().split("MemTotal:")[1].split()[0]) // 1024
    capacity, ram = budget(cpus, ram, Path("/proc/self/cgroup").read_text())
    return cpus, capacity, ram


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


def transmit_targets(state, cpus, base=DEV):
    targets = {}
    if len(cpus) < 2:
        return targets
    for name in ("gre1", "gre1_b", *(f"gre1_{i}" for i in range(2, 9))):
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


def pressure(prev, current, seconds):
    if seconds <= 0 or seconds > 900 or any(a > b for a, b in zip(prev, current)):
        return False
    packets, drops, tx_drops = (b - a for a, b in zip(prev, current))
    return packets / seconds >= 20000 or drops + tx_drops >= 10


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
    usable = [i for i in cpus if i < len(loads) and loads[i] < 95]
    return usable if len(usable) >= 2 else cpus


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
    try:
        h = json.loads((ROOT / "gre1.health").read_text())
        if not 0 <= time.time() - h["checked"] < 90:
            return [], False
        loads = h.get("adaptive", {}).get("cores", [])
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
    except (OSError, ValueError, TypeError, KeyError):
        return [], False


def queue_trial(rec, desired, values, rate, drops, now):
    """Test one change under sustained demand. Prefer rollback on weak evidence."""
    trial = rec.pop("trial", None)
    if trial:
        key, before, previous, baseline, lost, started = trial
        if key in rec["owned"] and values.get(key) == rec["owned"][key][1]:
            gain = rate >= baseline * 1.05 and drops <= lost
            safer = lost > 0 and drops < lost and rate >= baseline * 0.95
            if key in desired and now - started <= 150 and (gain or safer):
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
        if trial or "rollback" in rec or pending or rate <= 0:
            if k in rec["owned"]:
                desired[k] = values[k]
            else:
                desired.pop(k)
        else:
            pending = [k, values[k], rec["owned"].get(k), rate, drops, now]
    return pending


def hardware(profile, cpus, capacity, ram, restoring=False):
    # Restrict adjustments to grectl single-queue GRE devices. Never change WAN NIC flags.
    path = ROOT / "queues.state"
    data = json.loads(path.read_text()) if path.exists() else {}
    active = {}
    now = time.monotonic()
    boot = read(Path("/proc/sys/kernel/random/boot_id"))
    for queue in queues():
        dev = queue.parents[2]
        try:
            name = dev.name
            idx = index(queue)
            counters = [
                int(read(dev / "statistics" / k))
                for k in ("rx_packets", "rx_dropped", "tx_dropped")
            ]
            rec = data.get(name, {})
            if rec.get("index") != idx or rec.get("boot") != boot:
                rec = {"index": idx, "owned": {}, "manual": [], "boot": boot}
            active[name] = rec
            busy = pressure(rec.get("counts", counters), counters, now - rec.get("at", now))
            elapsed = max(1, now - rec.get("at", now))
            size = sum(int(read(dev / "statistics" / k)) for k in ("rx_bytes", "tx_bytes"))
            rate = max(0, size - rec.get("bytes", size)) / elapsed
            lost = max(0, sum(counters[1:]) - sum(rec.get("counts", counters)[1:])) / elapsed
            rec.update(counts=counters, at=now, bytes=size)
            rec["quiet"] = 0 if busy else rec.get("quiet", 0) + 1
            high = profile == "throughput" or (
                profile == "auto" and rec["quiet"] < 2 and (busy or rec.get("busy", False))
            )
            rec["busy"] = high
            vals = features(name)
            vals["txqueuelen"] = read(dev / "tx_queue_len")
            desired = {}
            if high and ram >= 2048 and capacity >= 2 and not restoring:
                desired = {"gro": "on", "gso": "on", "tso": "on"}
                if len(cpus) > 1:
                    desired["rps"] = normalized(queue, mask(cpus))
                if vals["txqueuelen"] == "1000" or "txqueuelen" in rec["owned"]:
                    desired["txqueuelen"] = "2048" if capacity >= 4 else "1500"
            vals["rps"] = normalized(queue, read(queue))
            pending = None
            if profile == "auto" and not restoring:
                pending = queue_trial(rec, desired, vals, rate, lost, now)
            else:
                rec.pop("trial", None)
            print(name, "pressure", busy, "features", vals)
            for k, value in vals.items():
                owned = rec["owned"].get(k)
                if owned and value != owned[1]:
                    rec["manual"].append(k)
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
                if k in desired:
                    rec["owned"][k] = [owned[0] if owned else value, target]
                else:
                    del rec["owned"][k]
                if pending and k == pending[0]:
                    rec["trial"] = pending
                    rec["action"] = "testing " + k
                save(path, {**data, **active})
            rec.pop("rollback", None)
        except (OSError, ValueError, subprocess.SubprocessError) as exc:
            print("Queue tuning skipped", exc, file=sys.stderr)
    save(path, active)
    if restoring and not any(r["owned"] for r in active.values()):
        path.unlink(missing_ok=True)
    return any(r.get("busy") for r in active.values())


def update(state, key, target):
    path = Path(key)
    current = read(path)
    old = state.get(key)
    if old and normalized(path, current) != normalized(path, old["set"]):
        if not (
            path.name == "rps_cpus"
            and normalized(path, current) == "0x0"
            and old.get("index") != index(path)
        ):
            print("Preserving external change:", key)
            return
        old = None
    if normalized(path, current) == normalized(path, target):
        return
    if not old and path.name in ("rps_cpus", "xps_cpus") and normalized(path, current) != "0x0":
        print("Preserving existing RPS:", key)
        return
    state[key] = {
        "initial": old["initial"] if old else current,
        "set": target,
        "index": index(path),
    }
    save(STATE, state)
    try:
        path.write_text(target + "\n")
        if normalized(path, read(path)) != normalized(path, target):
            raise OSError("kernel did not accept requested value")
    except OSError:
        if old:
            state[key] = old
        else:
            del state[key]
        save(STATE, state)
        raise
    print(key, current, "->", read(path))


def index(path):
    if path.name in ("rps_cpus", "xps_cpus"):
        return read(path.parents[2] / "ifindex")
    return None


def restore(state, keep=()):
    failed = []
    for key, entry in list(state.items()):
        if key in keep:
            continue
        path = Path(key)
        try:
            if path.exists() and index(path) == entry.get("index"):
                if normalized(path, read(path)) == normalized(path, entry["set"]):
                    path.write_text(entry["initial"] + "\n")
                    print("Restored", key, read(path))
                else:
                    print("Preserving external change:", key)
            del state[key]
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


def apply(profile, bbr, state, refresh=False):
    cpus, capacity, ram = resources()
    cap = limits(profile, capacity, ram)
    loads, udp_pressure = feedback() if profile == "auto" else ([], False)
    busy = hardware(profile, steer(cpus, loads), capacity, ram)
    if busy and profile == "auto" and cap and ram >= 4096 and capacity >= 4:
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
    if capacity >= 2 and ram >= 2048 and (profile == "throughput" or (profile == "auto" and busy)):
        desired.update(transmit_targets(state, steer(cpus, loads)))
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
            update(state, key, value)
        except OSError as exc:
            print("WARNING: skipped", key, exc, file=sys.stderr)
    print("Active TCP default:", read(CC))


def main(args):
    os.umask(0o077)
    ROOT.mkdir(mode=0o700, exist_ok=True)
    with (ROOT / "performance.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        state = json.loads(STATE.read_text()) if STATE.exists() else {}
        if args == ["status"]:
            cpus, capacity, ram = resources()
            print("CPUs:", len(cpus), "CPU budget:", capacity, "RAM MiB:", ram)
            print("TCP default:", read(CC))
            print("Profile:", PROFILE.read_text().strip() if PROFILE.exists() else "disabled")
            for path in (NET / "tcp_rmem", NET / "tcp_wmem", *queues()):
                print(path, read(path))
            return
        boot = read(Path("/proc/sys/kernel/random/boot_id"))
        if any(e.get("boot") != boot for e in state.values()):
            state = {}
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
            raise SystemExit("Usage: grectl-tune auto|balanced|throughput on|off OR status|restore")
        apply(args[0], args[1] == "on", state, refresh)
        for entry in state.values():
            entry["boot"] = boot
        save(STATE, state)
        save(PROFILE, args)


if __name__ == "__main__":
    main(sys.argv[1:])
