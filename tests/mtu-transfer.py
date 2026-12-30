"""Check both TCP endpoints across ingress DNAT after a learned MTU change."""
import socket
import sys
from pathlib import Path

role, expected, ready = sys.argv[1:]
mtu = int(expected)
payload = bytes(range(256)) * 32768


def transfer(conn, send_first):
    with conn:
        conn.settimeout(8)
        mss = conn.getsockopt(socket.IPPROTO_TCP, socket.TCP_MAXSEG)
        print("MTU_TRANSFER", role, mtu, mss, len(payload), flush=True)
        assert mtu - 80 <= mss <= mtu - 40, (role, mtu, mss)
        if send_first:
            conn.sendall(payload)
        buf = bytearray()
        while len(buf) < len(payload):
            packet = conn.recv(65536)
            assert packet, "short transfer"
            buf.extend(packet)
        assert buf == payload
        if not send_first:
            conn.sendall(buf)


if role == "server":
    with socket.socket() as listener:
        listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        listener.settimeout(10)
        listener.bind(("10.77.0.2", 8443))
        listener.listen()
        Path(ready).touch()
        stream, addr = listener.accept()
        assert addr[0] == "10.77.0.1"
        transfer(stream, False)
else:
    transfer(socket.create_connection(("192.0.2.1", 443), timeout=5), True)
