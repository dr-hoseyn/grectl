"""Private namespace fixture. Probe traffic and forwarded traffic use different ports."""
from pathlib import Path
import socket
import sys

role, value = sys.argv[1:]
if role == "server":
    root = Path(value)
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
        sock.bind(("10.77.0.2", 38081))
        (root / "udp-ready").touch()
        while True:
            data, addr = sock.recvfrom(1024)
            assert addr[0] in ("10.77.0.1", "10.77.1.1")
            assert len(data) == 96 and data.startswith(b"grectl ")
            with (root / "probes").open("a") as log:
                print(addr[0], data.decode(), file=log)
            if addr[0] == "10.77.0.1" and (root / "corrupt").exists():
                data = b"!" + data[1:]
            sock.sendto(data, addr)
elif role == "client":
    for public, dest in [(8080, 8080), (10000, 20000), (10002, 20002)]:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
            sock.settimeout(3)
            sock.connect(("192.0.2.1", public))
            sock.send(b"check")
            result = sock.recv(128).decode()
            assert result == f"{value}:{dest}", result
            print("UDP_FORWARD", public, result)
else:
    raise ValueError(role)
