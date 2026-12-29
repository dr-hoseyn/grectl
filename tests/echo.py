import socket
import sys
import threading
import time

# Use a fresh connection per sample, including after rule reloads.
def serve(port, kind):
    with socket.socket(socket.AF_INET, kind) as s:
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        s.bind(("10.77.0.2", port))
        if kind == socket.SOCK_STREAM:
            s.listen()
        while True:
            if kind == socket.SOCK_STREAM:
                conn, addr = s.accept()
                with conn:
                    try:
                        conn.sendall(f"{addr[0]}:{port}".encode())
                    except ConnectionError:
                        pass
            else:
                _, addr = s.recvfrom(1024)
                s.sendto(f"{addr[0]}:{port}".encode(), addr)

if sys.argv[1] == "server":
    for port in (8443, 8080, 20000, 20001, 20002, 8444):
        for kind in (socket.SOCK_STREAM, socket.SOCK_DGRAM):
            threading.Thread(target=serve, args=(port, kind), daemon=True).start()
    while True:
        time.sleep(60)
else:
    for source, dest in [(443, int(sys.argv[1])), (8080, 8080),
                         (10000, 20000), (10001, 20001), (10002, 20002)]:
        for kind in (socket.SOCK_STREAM, socket.SOCK_DGRAM):
            with socket.socket(socket.AF_INET, kind) as s:
                s.settimeout(3)
                try:
                    s.connect(("192.0.2.1", source))
                    if kind == socket.SOCK_DGRAM:
                        s.send(b"probe")
                    result = s.recv(64).decode()
                except (ConnectionRefusedError, TimeoutError):
                    if source == 443 and kind == socket.SOCK_DGRAM:
                        continue
                    raise
                print(kind, source, result, flush=True)
                assert source != 443 or kind == socket.SOCK_STREAM
                expected = sys.argv[2] if len(sys.argv) > 2 else "10.77.0.1"
                assert result == f"{expected}:{dest}"
