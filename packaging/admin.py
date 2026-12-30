#!/usr/bin/python3 -I
"""Packaged gre1 management. Never evaluate user text as shell commands."""

import json
import os
import sys
import tempfile
import subprocess
import time
import hashlib
import urllib.request
import re
import fcntl

try:
    import tomllib
except ImportError:
    import tomli as tomllib
from pathlib import Path

os.umask(0o077)
os.environ["PATH"] = "/usr/sbin:/usr/bin:/sbin:/bin"
cfg = Path("/etc/grectl/gre1.toml")
root = Path("/var/lib/grectl")
saved = root / "gre1.good"
unit = "grectl@gre1.service"


def call(*args, check=True, output=False):
    return subprocess.run(args, check=check, stdout=subprocess.PIPE if output else None, text=True)


def get(*args):
    return call(*args, output=True).stdout


def health():
    return json.loads((root / "gre1.health").read_text())


def atomic(path, data):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as t:
        t.write(data)
        t.flush()
        os.fsync(t.fileno())
    os.replace(t.name, path)


def preflight(path):
    conf = tomllib.loads(Path(path).read_text())
    for i, p in enumerate(
        [conf] + ([conf["backup"]] if "backup" in conf else []) + conf.get("backups", [])
    ):
        dev = "grepf" + str(os.getpid())
        name = "gre1" if i == 0 else "gre1_b" if i == 1 else f"gre1_{i}"
        peer = p["peer"]
        call("ip", "route", "get", p["remote"], "from", p["local"])
        existing = call("ip", "link", "show", name, output=True, check=False).returncode == 0
        if not existing:
            if get("ip", "-4", "-o", "addr", "show", "to", p["inner"] + "/32").strip():
                raise ValueError("Inner address occupied")
            kind = "ip6gre" if ":" in p["remote"] else "gre"
            args = ["ip", "link", "add", dev, "type", kind, "local", p["local"], "remote", p["remote"]]
            if p.get("key",conf.get("key")) is not None:
                args.extend(["key",str(p.get("key",conf.get("key")))])
            if "fou_port" in p:
                port = str(p["fou_port"])
                args.extend(["encap","fou","encap-sport",port,"encap-dport",port,"encap-csum"])
            call(*args)
        receiver = None
        try:
            if not existing:
                if "fou_port" in p:
                    prefix = ["ip", "-6" if kind=="ip6gre" else "-4", "fou"]
                    params = ["port",port,"local",p["local"],"peer",p["remote"],"peer_port",port]
                    call(*prefix,"add",*params,"ipproto","47")
                    receiver = prefix+["del"]+params
                call("ip", "addr", "add", p["inner"] + "/32", "dev", dev)
                call("ip", "link", "set", dev, "up")
                call("ip", "route", "add", peer + "/32", "dev", dev)
            ok = (
                call(
                    "ping",
                    "-n",
                    "-I",
                    name if existing else dev,
                    "-c",
                    "2",
                    "-W",
                    "1",
                    peer,
                    check=False,
                ).returncode
                == 0
            )
            print(
                name,
                "GRE peer replied"
                if ok
                else "No reply yet. Check peer, ICMP, routing and " + ("FOU UDP " + str(p["fou_port"]) if "fou_port" in p else "GRE protocol 47"),
            )
        finally:
            if not existing:
                try:
                    call("ip", "link", "del", dev)
                finally:
                    if receiver:
                        call(*receiver)


def connection_algorithms(config, lines):
    """Count algorithms only for local, established service-side GRE sockets."""
    from collections import Counter
    if config.get("forward"):
        return {}
    paths = [config] + ([config["backup"]] if config.get("backup") else []) + config.get("backups", [])
    peers = {path["peer"]:i for i,path in enumerate(paths)}
    local = {path["inner"] for path in paths}
    result = {i:Counter() for i in range(len(paths))}
    pending = None
    for line in lines:
        fields = line.split()
        if not fields:
            continue
        if fields[0] == "ESTAB":
            fields = fields[1:]
        if len(fields) >= 4 and fields[0].isdecimal() and fields[1].isdecimal():
            src = fields[2].rsplit(":",1)[0].split("%")[0]
            dst = fields[3].rsplit(":",1)[0].split("%")[0]
            pending = peers.get(dst) if src in local else None
            if pending is None:
                continue
            result[pending]["unidentified"] += 1
            fields = fields[4:]
        if pending is not None and fields:
            if re.fullmatch(r"[a-zA-Z0-9_-]{1,16}",fields[0]) and fields[0] != "unidentified":
                result[pending]["unidentified"] -= 1
                result[pending][fields[0]] += 1
            pending = None
    return {i:dict(+stats) for i,stats in result.items()}


def report_algorithms(config):
    if config.get("forward"):
        print("TCP sender algorithms are selected at the service and client. Run doctor on the service host.")
        return
    try:
        # Filter in the kernel and consume output incrementally on busy systems.
        peers = [config] + ([config["backup"]] if config.get("backup") else []) + config.get("backups", [])
        addresses = " or ".join("dst " + p["peer"] for p in peers)
        with subprocess.Popen(
            ["timeout", "5", "ss", "-4", "-Htin", "state", "established", f"( {addresses} )"],
            stdout=subprocess.PIPE, text=True, env={**os.environ,"LC_ALL":"C"}
        ) as process:
            counts = connection_algorithms(config, process.stdout)
        if process.returncode:
            print("Local TCP connection sample unavailable")
            return
        for index, counts_for_path in counts.items():
            summary = ", ".join(f"{key}={value}" for key,value in sorted(counts_for_path.items()))
            print(f"Path {index} local TCP senders: {summary or 'no established sockets'}")
        default = Path("/proc/sys/net/ipv4/tcp_congestion_control").read_text().strip()
        print("New local TCP default:", default)
        if any(key not in (default, "unidentified") for row in counts.values() for key in row):
            print("Some sockets use a different algorithm. Check listener startup time and application overrides.")
    except OSError:
        print("Local TCP connection sample unavailable")


def doctor():
    call("grectl", "resources", check=False)
    call("grectl", "config", "validate")
    report_algorithms(tomllib.loads(cfg.read_text()))
    call("grectl", "diagnose", check=False)
    h = health()
    for alert in h.get("warnings", []) + h.get("profile", {}).get("alerts", []):
        print("Warning", alert)
    s = json.loads(get("grectl", "status"))
    for n, path in enumerate(s["paths"]):
        if not path:
            print("Unavailable path or missing route", n)
            continue
        dev = path["device"]
        print("Underlay", dev)
        call("ip", "-s", "link", "show", dev, check=False)
        call("ethtool", "-k", dev, check=False)
        call("tc", "-s", "qdisc", "show", "dev", dev, check=False)
        link = json.loads(get("ip", "-s", "-j", "link", "show", dev))[0]
        if any(
            link.get("stats64", {}).get(d, {}).get(k, 0)
            for d in ("rx", "tx")
            for k in ("errors", "dropped")
        ):
            print("Check physical or virtual NIC drop/error counters", dev)
        try:
            speed = int((Path("/sys/class/net") / dev / "speed").read_text())
            if speed > 0:
                print("Reported link speed Mb/s", speed)
        except (ValueError, OSError):
            pass
        if path["ip_forward"] == "0" and "[[forward]]" in cfg.read_text():
            print("IPv4 forwarding disabled")
    state = json.loads((root / "gre1.json").read_text())
    if state.get("rules"):
        live = call("nft", "-s", "list", "table", "ip", "grectl_gre1", output=True, check=False)
        print(
            "Managed firewall matches",
            live.returncode == 0 and live.stdout.strip() == state["rules"].strip(),
        )
    print("Inspect other input and forward chains if protocol 47 or forwarded traffic fails")
    print(
        "\n".join(
            l
            for l in get("nft", "list", "ruleset").splitlines()
            if any(k in l for k in ("hook input", "hook forward", "drop", "reject"))
        )
    )
    call("grectl", "profile", check=False)
    call("journalctl", "-u", unit, "-n", "15", "--no-pager", check=False)


def change(new, expected=None):
    with open("/run/grectl-install.lock", "a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        old = cfg.read_bytes()
        if expected is not None and expected != old:
            raise ValueError("Configuration changed during edit")
        apply_candidate(old, new)


def apply_candidate(old, new):
    if old == new:
        return
    with tempfile.TemporaryDirectory(dir=root) as d:
        candidate = Path(d) / "candidate"
        candidate.write_bytes(new)
        call("grectl", "-c", str(candidate), "config", "validate")
        if not (root / "gre1.setup").exists():
            raise ValueError("Requires packaged setup")
        healthy = good(health())
        if not healthy and (not saved.exists() or new != saved.read_bytes()):
            raise ValueError("Current tunnel must be healthy before edits")
        if healthy:
            atomic(saved, old)
        before = tomllib.loads(old.decode())
        after = tomllib.loads(new.decode())
        topology = any(before.get(k) != after.get(k) for k in ("backup", "backups"))
        if topology:
            print("Both hosts must be configured. This recreates managed links.")
            if input("Type APPLY to continue: ") != "APPLY":
                return
        if cfg.read_bytes() != old:
            raise ValueError("Preserving concurrent changes")
        try:
            if topology:
                call("systemctl", "stop", unit)
                call("grectl", "tunnel", "delete", "--confirm")
            atomic(cfg, new)
            if topology:
                call("grectl", "apply")
            call("systemctl", "restart" if topology else "reload", unit)
            start = int(time.time())
            for _ in range(25):
                time.sleep(1)
                h = health()
                service_required = after.get("service_checks", True) and any(
                    x["protocol"] in ("tcp", "both") for x in after.get("forward", [])
                )
                if (
                    good(h)
                    and h["checked"] > start
                    and matches(after)
                    and (
                        not service_required
                        or (h["service"]["checked"] >= start and h["service"]["ok"] is True)
                    )
                    and not h.get("backup_error")
                ):
                    print("Applied")
                    return
            raise ValueError("Candidate failed health check")
        except (Exception, KeyboardInterrupt):
            if cfg.read_bytes() == new:
                if topology:
                    call("systemctl", "stop", unit)
                    call("grectl", "tunnel", "delete", "--confirm", check=False)
                atomic(cfg, old)
            if cfg.read_bytes() != old:
                raise ValueError("External configuration preserved, check service")
            call("systemctl", "restart", unit)
            print("Previous configuration restored. Check grectl health.")
            raise


def matches(after):
    state = json.loads((root / "gre1.json").read_text())["cfg"]
    for k in ("backup", "backups", "forward"):
        values = after.get(k, [] if k != "backup" else None)
        if k == "forward":
            values = [{"targets": None, **v} for v in values]
        if state.get(k) != values:
            return False
    return True


def good(h):
    return h["state"] == "healthy" and 0 <= time.time() - h["checked"] < 70 and not h.get("error")


def manage(choice):
    original = cfg.read_bytes()
    s = tomllib.loads(original.decode())
    for k in ("forward", "backups", "backup"):
        s.setdefault(k, None if k == "backup" else [])
    print(cfg.read_text())
    if choice == "2":
        if not s["forward"]:
            raise ValueError("Manage ports on ingress")
        rules = input("Replacement list (tcp:443:8443,both:8000-8100): ")
        if not rules:
            return
        s["forward"] = []
        for item in rules.split(","):
            m = re.fullmatch(r"(tcp|udp|both):([0-9-]+)(?::([0-9-]+))?", item.strip())
            if not m:
                raise ValueError("Invalid rule")
            proto, src, dst = m.groups()
            if proto != "udp":
                for line in get("ss", "-Hltnp").splitlines():
                    if "sshd" in line:
                        port = int(line.split()[3].split(":")[-1])
                        bounds = list(map(int, src.split("-")))
                        if bounds[0] <= port <= bounds[-1]:
                            raise ValueError("SSH listener")
            s["forward"].append(dict(protocol=proto, ports=[src], targets=[dst or src]))
    else:
        peers = input("Replacement peer IPs separated by commas, or NONE: ")
        if not peers:
            return
        local = input("Matching local IPs (empty for automatic): ") if peers != "NONE" else ""
        args = [
            "grectl-setup",
            "iran" if s["forward"] else "foreign",
            "--print",
            "--local",
            s["local"],
            "--peer",
            s["remote"],
        ]
        first = s["backup"] or {}
        paired = (
            not s.get("fou_port")
            and first.get("fou_port")
            and all(first[k] == s[k] for k in ("local", "remote"))
        )
        mode = "auto" if paired else "fou" if s.get("fou_port") else "gre"
        args += ["--mode", mode]
        if s.get("ingress_ipv4"):
            args += ["--ingress-ipv4", s["ingress_ipv4"]]
        extra = s["backups"] if paired else [first, *s["backups"]]
        port = next(
            (x["fou_port"] for x in (s, first, *extra) if x.get("fou_port")), None
        )
        if port:
            args += ["--fou-port", str(port)]
            rates = {(x.get("fou_rate_mbps"),x.get("fou_max_mbps")) for x in (s, first, *extra) if x.get("fou_port")}
            if len(rates) > 1:
                raise ValueError("Edit different FOU pacing rates in the configuration file")
            rate, ceiling = rates.pop()
            if ceiling and (mode != "gre" or peers != "NONE"):
                args += ["--fou-max-mbps", str(ceiling)]
            if rate and (mode != "gre" or peers != "NONE"):
                args += ["--fou-rate-mbps", str(rate)]
        if peers != "NONE" and extra and extra[0]:
            kinds = {"fou" if x.get("fou_port") else "gre" for x in extra}
            if len(kinds) != 1:
                raise ValueError(
                    "Edit mixed backup transports in the configuration file"
                )
            args += ["--backup-mode", kinds.pop()]
        if s["forward"]:
            args += ["--ports", "tcp:47153", "--ssh-port", "22"]
        if peers != "NONE":
            args += ["--backup", peers, "--backup-local", local]
        with tempfile.TemporaryDirectory(dir=root) as d:
            f = Path(d) / "temp"
            f.write_text(get(*args))
            b = tomllib.loads(f.read_text())
            b.setdefault("backup", None)
            b.setdefault("backups", [])
        for k in ("backup", "backups"):
            s[k] = b[k]
    new = get_json_config(s)
    print(new.decode())
    if input("Type YES to apply: ") == "YES":
        change(new, original)


def get_json_config(s):
    def lines(obj):
        return "".join(k + " = " + json.dumps(v) + "\n" for k, v in obj.items() if v is not None)

    data = lines({k: v for k, v in s.items() if k not in ("forward", "backup", "backups")})
    if s["backup"]:
        data += "[backup]\n" + lines(s["backup"])
    for k in ("backups", "forward"):
        for item in s[k]:
            data += "[[" + k + "]]\n" + lines(item)
    return data.encode()


def release_info(endpoint):
    with urllib.request.urlopen(
        "https://api.github.com/repos/dr-hoseyn/grectl/releases/" + endpoint, timeout=20
    ) as r:
        return json.load(r)


def download(info, directory):
    tag = info["tag_name"]
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag):
        raise ValueError("Invalid version")
    name = "grectl_" + tag[1:] + "_amd64.deb"
    asset = next(x for x in info["assets"] if x["name"] == name)
    with urllib.request.urlopen(
        "https://github.com/dr-hoseyn/grectl/releases/download/" + tag + "/" + name, timeout=60
    ) as r:
        data = r.read(32 * 1024 * 1024)
    if "sha256:" + hashlib.sha256(data).hexdigest() != asset.get("digest"):
        raise ValueError("Release digest mismatch")
    f = directory / name
    atomic(f, data)
    return f


def verify_service(version, prior):
    if get("grectl", "--version").strip() != version:
        raise ValueError("Unexpected installed version")
    started = int(time.time())
    call("systemctl", "daemon-reload")
    call("systemctl", "restart", unit)
    call("systemctl", "try-restart", "grectl-refresh.timer")
    for _ in range(35):
        time.sleep(1)
        try:
            h = health()
            if h.get("started", 0) < started or h.get("checked", 0) < started or not good(h):
                continue
            if h.get("backup_error") and not prior.get("backup_error"):
                continue
            if prior["service"]["ok"] is True and h["service"]["ok"] is not True:
                continue
            call("systemctl", "is-active", "--quiet", unit)
            return
        except (ValueError, OSError):
            continue
    raise RuntimeError("New service failed health checks")


def transaction(candidate, previous):
    if not (root / "gre1.setup").exists() or not good(health()):
        raise ValueError("A healthy packaged installation is required")
    old = get("grectl", "--version").strip()
    for deb in (previous, candidate):
        if get("dpkg-deb", "-f", str(deb), "Package").strip() != "grectl":
            raise ValueError("Unexpected package")
    if get("dpkg-deb", "-f", str(previous), "Version").strip() != old:
        raise ValueError("No matching rollback package")
    version = get("dpkg-deb", "-f", str(candidate), "Version").strip()
    call("dpkg", "--compare-versions", version, "gt", old)
    prior = health()
    if not good(prior):
        raise ValueError("Tunnel health changed during upgrade preparation")
    backup = root / "upgrade"
    backup.mkdir(mode=0o700, exist_ok=True)
    data = cfg.read_bytes()
    atomic(backup / "gre1.toml", data)
    rollback = backup / "previous.deb"
    atomic(rollback, previous.read_bytes())
    call("grectl", "config", "validate")
    try:
        call("apt-get", "install", "-y", "--no-remove", str(candidate))
        verify_service(version, prior)
    except (Exception, KeyboardInterrupt):
        print("Upgrade failed. Restoring", old, file=sys.stderr)
        if cfg.read_bytes() != data:
            raise RuntimeError("Concurrent configuration edit preserved. Inspect upgrade backup")
        call("apt-get", "install", "-y", "--allow-downgrades", "--no-remove", str(rollback))
        verify_service(old, prior)
        raise


def update(confirm=True, local=None):
    if local is None:
        info = release_info("latest")
        current = get("grectl", "--version").strip()
        if call(
            "dpkg", "--compare-versions", info["tag_name"][1:], "gt", current, check=False
        ).returncode:
            print("Already current")
            return
        if confirm and input("Install " + info["tag_name"] + "? Type YES: ") != "YES":
            return
    with tempfile.TemporaryDirectory() as d:
        if local is None:
            candidate = download(info, Path(d))
            previous = download(release_info("tags/v" + current), Path(d))
        else:
            candidate, previous = map(lambda f: Path(f).resolve(), local)
        with open("/run/grectl-install.lock", "a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            transaction(candidate, previous)


def menu():
    while True:
        call("grectl", "dashboard", "--once", check=False)
        print(
            "1 Live dashboard   2 Ports   3 Backup paths   4 Diagnostics\n5 Performance   6 Restart   7 Update   8 Uninstall   9 Restore   0 Exit"
        )
        try:
            op = input("> ").strip()
            if op == "0":
                return
            if op == "1":
                call("grectl", "dashboard")
            elif op in ("2", "3"):
                manage(op)
            elif op == "4":
                doctor()
            elif op == "5":
                call("grectl-setup", "tune", "--profile", input("auto/balanced/throughput: "))
            elif op == "6":
                call("systemctl", "restart", unit)
            elif op == "7":
                update()
            elif op == "8" and input("Type REMOVE: ") == "REMOVE":
                call("grectl-setup", "remove")
                call("apt-get", "remove", "grectl")
                return
            elif op == "9":
                change(saved.read_bytes())
        except EOFError:
            return
        except (Exception, KeyboardInterrupt) as e:
            print("Action stopped", e)


if __name__ == "__main__":
    if os.geteuid() != 0:
        sys.exit("Use sudo")
    if sys.argv[1] == "preflight":
        preflight(sys.argv[2])
    elif sys.argv[1] == "modules":
        c = tomllib.loads(Path(sys.argv[2]).read_text())
        paths = [c] + ([c["backup"]] if c.get("backup") else []) + c.get("backups",[])
        fou = [p for p in paths if p.get("fou_port")]
        if fou:
            if any(p.get("fou_rate_mbps") or p.get("fou_max_mbps") for p in fou):
                call("modprobe", "sch_tbf", check=False)
            call("modprobe","fou")
            if any(":" in p["remote"] for p in fou):
                call("modprobe","fou6")
    elif sys.argv[1] == "update":
        update(False)
    elif sys.argv[1] == "update-local":
        update(False, sys.argv[2:])
    elif sys.argv[1] == "doctor":
        doctor()
    else:
        menu()
