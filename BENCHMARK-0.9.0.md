# Adaptive FOU on a two-host route

One IPv4 WAN session on 2026-12-30. Both hosts ran the executable extracted from the Debian package built at 59a072b. The executable SHA-256 was verified on each host. Only temporary links were created. Default host congestion control and forwarding settings were left intact.

## Receiver-side TCP throughput

Each row is one timed pass in each direction. Rates are decimal Mbit/s for the entire group. The ingress receiver measured download and the service receiver measured upload.

| Transport and queue | TCP streams | Seconds per direction | Download | Upload |
|---|---:|---:|---:|---:|
| Native GRE | 1 | 12 | 191.016 | 202.553 |
| FOU with FQ | 1 | 10 | 0.469 | 0.444 |
| FOU with FQ-CoDel | 1 | 10 | 0.546 | 0.448 |
| FOU with TBF at 40 Mbit/s | 1 | 10 | 33.540 | 34.811 |
| FOU with adaptive TBF | 1 | 65 | 47.238 | 59.796 |
| FOU with adaptive TBF | 8 | 50 | 81.387 | 106.655 |

## Interpretation

Native GRE led the single-stream comparison. For FOU, controlling the transmit rate helped considerably more than switching between the two unshaped fair queues. With one TCP connection the adaptive run averaged 1.41 times the fixed-40 download and 1.72 times the fixed-40 upload. These runs differ in duration. Startup, changing conditions and trial order limit the comparison. The result cannot be generalized to other routes or to sustained performance.

The two adaptive transmitters started at 40 Mbit/s. During the first upload the ingress confirmed successive limits of 50, 63, 79 and 99 Mbit/s. During the first download the service host confirmed 50, 63 and 79. These are queue settings. The receiver can observe a lower rate because of overhead, retransmissions, application demand and changing network conditions. The controller does not directly observe end-to-end goodput for forwarded TCP flows.

## Method

The sequence above ran upload first, then download, with five seconds between scheduled windows. Single-stream windows used one TCP BBR socket per direction. The final row used eight simultaneous BBR sockets sharing the existing adaptive queue and its learned state. It was a single FOU path. The earlier unshaped and fixed queues were configured with Linux traffic control. The adaptive interface was recreated and the two grectl daemons managed the queues themselves with the standard four-second base interval and a 1000 Mbit/s ceiling.

FOU used UDP 4754, a GRE key and inner MTU 1464. Native GRE used MTU 1476. Each receiver counted payload received by the scheduled deadline, including connection startup in the denominator. The receiver closed at the end of its slot, which could produce a broken pipe or reset on a still-writing sender. No sender-side estimate or post-deadline drain was counted. The trial did not measure public service forwarding, independent WAN capacity or long-term stability.
