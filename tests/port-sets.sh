#!/usr/bin/env bash
# Sourced by netns.sh inside a disposable two-host test lab.
set -euo pipefail
python3 - "$tmp/a.toml" <<'PY'
import json,sys
ports = [str(n) for n in range(30000,32048,2)]
with open(sys.argv[1],"a") as f:
    print('[[forward]]\nprotocol = "both"\nports =',json.dumps(ports),file=f)
PY
B apply
A apply
A apply | grep false
ip netns exec "$a" nft list chain ip grectl_gre1 guard | grep -c 'counter.* drop' | grep -x 18
ip netns exec "$b" python3 - <<'PY' &
import selectors,socket
events=selectors.DefaultSelector()
for port in [30000,30001,30254,30255,30256,30257,32046,32047]:
    for kind in (socket.SOCK_STREAM,socket.SOCK_DGRAM):
        s=socket.socket(socket.AF_INET,kind)
        s.bind(("10.77.0.2",port))
        if kind==socket.SOCK_STREAM:s.listen()
        events.register(s,selectors.EVENT_READ)
while True:
    for key,_ in events.select():
        sock=key.fileobj
        reply=str(sock.getsockname()[1]).encode()
        if sock.type==socket.SOCK_STREAM:
            c,addr=sock.accept()
            with c:c.sendall(reply)
        else:
            _,addr=sock.recvfrom(1024)
            sock.sendto(reply,addr)
PY
server=$!
sleep 1
kill -0 "$server"
ip netns exec "$u" python3 - <<'PY'
import socket
for port in [30000,30001,30254,30255,30256,30257,32046,32047]:
    for kind in (socket.SOCK_STREAM,socket.SOCK_DGRAM):
        with socket.socket(socket.AF_INET,kind) as s:
            s.settimeout(1)
            try:
                s.connect(("192.0.2.1",port))
                if kind==socket.SOCK_DGRAM:s.send(b"test")
                data=s.recv(64)
            except (ConnectionRefusedError,TimeoutError):
                assert port%2 == 1
                continue
            assert port%2 == 0 and data==str(port).encode()
PY
kill "$server"
wait "$server" || true
A tunnel delete --confirm
B tunnel delete --confirm
echo PORT_SET_PASS
