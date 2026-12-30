#!/usr/bin/python3 -I
"""Short, paired TCP samples. Control stays on the GRE address."""
import hashlib
import ipaddress
import json
import os
from pathlib import Path
import re
import subprocess
import socket
import struct
import sys
import time

try:
    import tomllib
except ImportError:
    import tomli as tomllib

PORT = 49472
LIMIT = 4 * 1024 * 1024
BLOCK = os.urandom(65536)
clock = time.monotonic


def exact(s, n):
    data = b""
    while len(data) < n:
        part = s.recv(n - len(data))
        if not part:
            break
        data += part
    if len(data) != n:
        raise OSError("short read")
    return data


def listener(addr, port):
    s = socket.socket(socket.AF_INET6 if ":" in addr else socket.AF_INET)
    try:
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        s.bind((addr, port))
        s.listen(2)
        return s
    except Exception:
        s.close()
        raise


def accept(s, peer, seconds):
    end = clock() + seconds
    while clock() < end:
        s.settimeout(max(0.01, end - clock()))
        conn, addr = s.accept()
        if ipaddress.ip_address(addr[0]) == ipaddress.ip_address(peer):
            conn.settimeout(3)
            return conn
        conn.close()
    raise OSError("peer unavailable")


def send(s):
    s.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, 262144)
    end = clock() + 1.25
    n = 0
    while clock() < end and n < LIMIT:
        s.settimeout(max(0.01, end - clock()))
        try:
            written = s.send(BLOCK[:min(len(BLOCK), LIMIT - n)])
            if not written:
                raise OSError("Calibration socket stopped accepting data")
            n += written
        except socket.timeout:
            break
    s.settimeout(3)
    s.shutdown(socket.SHUT_WR)


def receive(s):
    # The upload starts immediately after a token. The reverse transfer
    # can wait for the other end to drain the upload and turn around.
    # Measure bytes *after* the first read, using the same clock at both ends.
    deadline = clock() + 1.5
    buf = bytearray(65536)
    total = first_size = 0
    first_at = last_at = None
    try:
        while total < LIMIT:
            remaining = deadline - clock()
            if remaining <= 0:
                return 0.
            s.settimeout(remaining)
            n = s.recv_into(buf, min(len(buf), LIMIT - total))
            if not n:
                break
            total += n
            last_at = clock()
            if first_at is None:
                first_at, first_size = last_at, n
    except socket.timeout:
        return 0.
    finally:
        s.settimeout(3)
    if first_at is None or total <= first_size or last_at > deadline:
        return 0.
    elapsed = last_at - first_at
    # A time-limited sender may finish below the cap. A tiny burst followed
    # by EOF is insufficient evidence, even if the buffered read was fast.
    if total < LIMIT and (elapsed < 0.25 or total - first_size < 16384):
        return 0.
    return round((total - first_size) * 8e-6 / max(0.001, elapsed), 4)


def algorithm(sock, cc):
    if cc:
        sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_CONGESTION, cc.encode())


def trials(i):
    yield True, "direct", ""
    yield False, "gre", ""
    if i == 0:
        yield False, "bbr", "bbr"
        yield False, "cubic", "cubic"


def service_stamp(paths):
    # A change marker, not a credential. Never send raw boot IDs.
    state = identity(paths[0]["name"], len(paths))
    state["endpoints"] = [[str(ipaddress.ip_address(p[k])) for k in
                           ("local", "remote", "inner", "peer")] for p in paths]
    return hashlib.sha256(json.dumps(state, sort_keys=True).encode()).digest()[:16]


def read_stamp(ctl, legacy=False):
    first = ctl.recv(1)
    if not first and legacy:
        return None
    if first != b"I" or exact(ctl, 3) != b"D01":
        raise OSError("Invalid calibration marker")
    return exact(ctl, 16).hex()


def respond(paths):
    with listener(paths[0]["inner"], PORT) as sock:
        with accept(sock, paths[0]["peer"], 16) as ctl:
            request = exact(ctl, 5)
            if request == b"GREID":
                ctl.sendall(b"ID01" + service_stamp(paths))
                return
            if request != b"GRE07":
                return
            before = service_stamp(paths)
            token = os.urandom(16)
            ctl.sendall(token)
            ctl.settimeout(10)
            # One request per path and transport, selected only from local config.
            for i, p in enumerate(paths):
                for direct, key, cc in trials(i):
                    if exact(ctl, 2) != bytes([i, direct]):
                        return
                    local = p["local"] if direct else paths[0]["inner"]
                    peer = p["remote"] if direct else p["peer"]
                    try:
                        sock2 = listener(local, PORT + 1)
                        try:
                            algorithm(sock2, cc)
                        except OSError:
                            sock2.close()
                            raise
                    except OSError:
                        ctl.sendall(b"N")
                        continue
                    with sock2:
                        ctl.sendall(b"Y")
                        rate = 0.
                        try:
                            with accept(sock2, peer, 2) as data:
                                if exact(data, 16) != token:
                                    return
                                rate = receive(data)
                                send(data)
                        except OSError:
                            pass
                        ctl.sendall(struct.pack("!d", rate))
            # Older clients finish after the final rate. Older responders send EOF.
            if service_stamp(paths) != before:
                ctl.sendall(b"FAIL")
                return
            try:
                ctl.sendall(b"ID01" + before)
            except (BrokenPipeError, ConnectionResetError):
                return


def upload_retransmits(data):
    # Linux TCP_INFO. Older kernels may return a shorter structure.
    try:
        info = data.getsockopt(socket.IPPROTO_TCP, socket.TCP_INFO, 160)
        if len(info) >= 160:
            retrans = struct.unpack_from("=I", info, 100)[0]
            segments = struct.unpack_from("=I", info, 156)[0]
            if segments >= 32:
                return min(100., 100. * retrans / segments)
    except (OSError, AttributeError):
        pass
    return None


def measure(paths):
    rates = []
    with socket.create_connection((paths[0]["peer"], PORT), 2,
                                  (paths[0]["inner"], 0)) as ctl:
        ctl.sendall(b"GRE07")
        token = exact(ctl, 16)
        ctl.settimeout(10)
        for i, p in enumerate(paths):
            row = {k: p[k] for k in ("remote", "local", "peer", "inner")}
            for direct, key, cc in trials(i):
                ctl.sendall(bytes([i, direct]))
                if exact(ctl, 1) != b"Y":
                    continue
                addr = p["remote" if direct else "peer"]
                src = p["local" if direct else "inner"]
                down = 0.
                try:
                    with socket.create_connection((addr, PORT + 1), 1.8, (src, 0)) as data:
                        algorithm(data, cc)
                        data.sendall(token)
                        send(data)
                        down = receive(data)
                        if key == "gre":
                            retry = upload_retransmits(data)
                            if retry is not None:
                                row["upload_retrans_pct"] = retry
                except OSError:
                    pass
                up, = struct.unpack("!d", exact(ctl, 8))
                if 0 < up < 1e5 and 0 < down < 1e5:
                    row[key] = [down, up]
            rates.append(row)
        stamp = read_stamp(ctl, legacy=True)
    return rates, stamp


def check_peer(path, out, snapshot):
    with socket.create_connection((path["peer"], PORT), 2, (path["inner"], 0)) as ctl:
        ctl.sendall(b"GREID")
        stamp = read_stamp(ctl)
    if stamp != snapshot["peer_stamp"] and json.loads(out.read_text()) == snapshot:
        out.unlink()
        print("Service GRE changed, discarded cached capacity")
        return True
    return False


def ready(health, now):
    return (health.get("state") == "healthy"
            and 0 <= now - health.get("checked", 0) <= 30
            and not health.get("service", {}).get("paused", False)
            and (health.get("profile", {}).get("conntrack_pct") or 0) < 90)


def identity(name, count):
    boot = Path("/proc/sys/kernel/random/boot_id").read_text().strip()
    if not boot:
        raise ValueError("Missing boot identity")
    links = []
    for i in range(count):
        suffix = "" if i == 0 else "_b" if i == 1 else f"_{i}"
        dev = Path("/sys/class/net") / (name + suffix)
        idx = socket.if_nametoindex(dev.name)
        mtu = int((dev / "mtu").read_text())
        if idx != socket.if_nametoindex(dev.name) or mtu <= 0:
            raise ValueError("Interface changed during calibration")
        links.append(dict(ifindex=idx, mtu=mtu))
    return dict(boot=boot, links=links)


def valid_gre(row):
    pair = row.get("gre")
    return (isinstance(pair, list) and len(pair) == 2
            and all(type(v) in (float, int) and 0 < v < 1e5 for v in pair))


def fresh_survey(out, paths, health, now):
    try:
        prior = json.loads(out.read_text())
        if not isinstance(prior, dict) or not isinstance(prior["paths"], list):
            return False
        if prior.get("identity") != identity(paths[0]["name"], len(paths)):
            return False
        if len(paths) != len(prior["paths"]):
            return False
        age = now - prior["time"]
        for p, r in zip(paths, prior["paths"]):
            if not isinstance(r, dict):
                return False
            if any(ipaddress.ip_address(p[k]) != ipaddress.ip_address(r[k])
                   for k in ("local", "remote", "inner", "peer")):
                return False
        distress = any(health.get("adaptive", {}).get("congested", [])) or health.get("warnings")
        incomplete = not all(valid_gre(r) for r in prior["paths"])
        return 0 <= age < (1800 if distress or incomplete else 21600)
    except (OSError, KeyError, TypeError, ValueError):
        return False


def main(config, root, manual=False):
    raw = config.read_text()
    c = tomllib.loads(raw)
    if c.get("service_checks") is False or config.with_suffix(".no-calibration").exists():
        return
    name = c["name"]
    if not re.fullmatch(r"gre[A-Za-z0-9_]{1,12}", name) or name == "gre0":
        raise ValueError("Invalid tunnel name")
    paths = [c] + ([c["backup"]] if c.get("backup") else []) + c.get("backups", [])
    if len(paths) > 9:
        raise ValueError("Too many paths")
    for p in paths:
        for field in ("local", "remote", "inner", "peer"):
            addr = ipaddress.ip_address(p[field])
            if not isinstance(p[field], str) or addr.is_unspecified or addr.is_multicast or addr.is_loopback:
                raise ValueError("Invalid path address")
    out = root / (name + ".capacity")
    checking = None
    if not manual:
        if name != "gre1":
            return
        health = json.loads(out.with_suffix(".health").read_text())
        if not ready(health, time.time()):
            return
        if c.get("forward"):
            now = time.time()
            if fresh_survey(out, paths, health, now):
                checking = json.loads(out.read_text())
                if not checking.get("peer_stamp") or now - checking["time"] < 300:
                    return
            last = out.with_suffix(".peer-check" if checking else ".attempt")
            if last.exists() and 0 <= now - last.stat().st_mtime < 300:
                return
            last.touch()
            time.sleep(3)
        subprocess.run(["/usr/bin/grectl", "-c", str(config), "config", "validate"],
                       stdout=subprocess.DEVNULL, check=True, timeout=4)
        if config.read_text() != raw:
            return
    if not c.get("forward"):
        try:
            respond(paths)
        except socket.timeout:
            if manual:
                raise
        return
    if checking:
        check_peer(c, out, checking)
        return
    before = identity(name, len(paths))
    rows, stamp = measure(paths)
    if before != identity(name, len(paths)) or config.read_text() != raw:
        raise ValueError("Tunnel changed during calibration, discarded samples")
    if len(rows) == len(paths) and any(valid_gre(r) for r in rows):
        tmp = out.with_suffix(".capacity.tmp")
        tmp.write_text(json.dumps(dict(time=int(time.time()), paths=rows, identity=before, peer_stamp=stamp)))
        tmp.replace(out)
    if manual:
        print(json.dumps(rows))


if __name__ == "__main__":
    os.umask(0o077)
    try:
        if len(sys.argv) == 3:
            main(Path(sys.argv[1]), Path(sys.argv[2]), True)
        else:
            main(Path("/etc/grectl/gre1.toml"), Path("/var/lib/grectl"))
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as exc:
        print("Calibration unavailable:", exc, file=sys.stderr)
        if len(sys.argv) == 3:
            sys.exit(1)
