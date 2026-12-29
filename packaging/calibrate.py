#!/usr/bin/python3 -I
"""Short, paired TCP samples. Control stays on the GRE address."""
import ipaddress
import json
import os
from pathlib import Path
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
            n += s.send(BLOCK[:min(len(BLOCK), LIMIT - n)])
        except socket.timeout:
            break
    s.settimeout(3)
    s.shutdown(socket.SHUT_WR)


def receive(s):
    start = clock()
    n = 0
    while n < LIMIT and clock() - start < 1.5:
        s.settimeout(max(0.01, 1.5 - (clock() - start)))
        try:
            data = s.recv(min(65536, LIMIT - n))
        except socket.timeout:
            break
        if not data:
            break
        n += len(data)
    s.settimeout(3)
    return round(n * 8e-6 / max(0.001, clock() - start), 4)


def algorithm(sock, cc):
    if cc:
        sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_CONGESTION, cc.encode())


def trials(i):
    yield True, "direct", ""
    yield False, "gre", ""
    if i == 0:
        yield False, "bbr", "bbr"
        yield False, "cubic", "cubic"


def respond(paths):
    with listener(paths[0]["inner"], PORT) as sock:
        with accept(sock, paths[0]["peer"], 16) as ctl:
            if exact(ctl, 5) != b"GRE07":
                return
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
                except OSError:
                    pass
                up, = struct.unpack("!d", exact(ctl, 8))
                if 0 < up < 1e5 and down > 0:
                    row[key] = [down, up]
            rates.append(row)
    return rates


def main(config, root, manual=False):
    c = tomllib.loads(config.read_text())
    paths = [c] + ([c["backup"]] if c.get("backup") else []) + c.get("backups", [])
    out = root / (c["name"] + ".capacity")
    if c.get("service_checks") is False or config.with_suffix(".no-calibration").exists():
        return
    if not c.get("forward"):
        respond(paths)
        return
    if not manual:
        health = json.loads(out.with_suffix(".health").read_text())
        if health.get("state") != "healthy" or time.time() - health["checked"] > 30:
            return
        if out.exists():
            age = time.time() - out.stat().st_mtime
            distress = any(health.get("adaptive", {}).get("congested", [])) or health.get("warnings")
            if 0 <= age < (1800 if distress else 21600):
                return
        last = out.with_suffix(".attempt")
        if last.exists() and 0 <= time.time()-last.stat().st_mtime < 300:
            return
        last.touch()
        time.sleep(3)
    rows = measure(paths)
    if any("gre" in r for r in rows):
        tmp = out.with_suffix(".capacity.tmp")
        tmp.write_text(json.dumps(dict(time=int(time.time()), paths=rows)))
        tmp.replace(out)
    print(json.dumps(rows))


if __name__ == "__main__":
    os.umask(0o077)
    try:
        if len(sys.argv) == 3:
            main(Path(sys.argv[1]), Path(sys.argv[2]), True)
        else:
            main(Path("/etc/grectl/gre1.toml"), Path("/var/lib/grectl"))
    except OSError as exc:
        print("Calibration unavailable:", exc, file=sys.stderr)
        if len(sys.argv) == 3:
            sys.exit(1)
