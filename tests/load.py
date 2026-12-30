"""Exercise real conntrack and file descriptors in isolated namespaces only."""

import asyncio
import sys
import resource
from pathlib import Path

COUNT = 10000
resource.setrlimit(
    resource.RLIMIT_NOFILE,
    (
        max(24000, resource.getrlimit(resource.RLIMIT_NOFILE)[0]),
        resource.getrlimit(resource.RLIMIT_NOFILE)[1],
    ),
)


async def echo(reader, writer):
    try:
        while data := await reader.read(16):
            writer.write(data)
            await writer.drain()
    finally:
        writer.close()


async def main():
    if sys.argv[1] == "listen":
        server = await asyncio.start_server(echo, "10.77.0.2", 8443, backlog=1024)
        async with server:
            await server.serve_forever()
    conns = []
    for _ in range(COUNT // 100):
        conns.extend(
            await asyncio.gather(*(asyncio.open_connection("192.0.2.1", 443) for _ in range(100)))
        )
    for _ in range(2):
        for _, w in conns:
            w.write(b"ok")
        assert all(x == b"ok" for x in await asyncio.gather(*(r.readexactly(2) for r, _ in conns)))
        await asyncio.sleep(1)
    if len(sys.argv) > 2:
        marker = Path(sys.argv[2])
        marker.touch()
        for _ in range(300):
            if not marker.exists():
                break
            await asyncio.sleep(.05)
        else:
            raise TimeoutError("dashboard did not finish")
    print("LIVE_TCP_PASS", len(conns))
    for _, w in conns:
        w.close()


asyncio.run(main())
