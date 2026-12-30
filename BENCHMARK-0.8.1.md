# FOU throughput investigation

On the same two hosts as the [0.8.0 comparison](BENCHMARK-0.8.0.md), controlling bursts on the two FOU transmit queues brought back completed TCP uploads. Native GRE remained faster. These results apply to the tested route and time.

## What failed

The earlier upload benchmark required a byte count from the far end after TCP shutdown. All 27 upload streams lacked a final count. That left their rate unknown. To separate missing reports from missing data, each receiver first measured incoming bytes locally for six seconds. The unpaced BBR upload delivered 0.409 Mbit/s with 122 retransmissions recorded at the sender. Download delivered 0.425 Mbit/s. Changing to CUBIC, lowering the requested MSS to 1150 or 500, and disabling segmentation offload did not resolve the slowdown. Independently paced inner UDP traffic with 1436-byte payloads delivered over 6.7 Mbit/s in both directions. These observations do not locate the loss or establish provider policy.

## Rate sweep

Temporary keyed IPv4 GRE over UDP on port 4754, inner MTU 1464, one BBR connection per direction. Six-second slots included setup and counted bytes received before the deadline. Receiver sockets closed at the deadline, so late sender writes could see a reset. All rows here used normal tunnel offloads. A Linux token bucket on each test tunnel used a 1514-byte burst and 100 ms queue latency parameter.

| Ceiling per direction (Mbit/s) | Upload to service | Download from service |
|---|---:|---:|
| Unpaced | 0.409 | 0.425 |
| 6 | 5.518 | 5.509 |
| 20 | 17.674 | 17.424 |
| 40 | 32.931 | 31.777 |
| 80 | 58.938 | 59.293 |
| 150 | 0.565 | 0.704 |
| 300 | 0.361 | 0.484 |
| 600 | 0.397 | 0.454 |
| 1000 | 0.463 | 0.448 |

The rate sweep showed a sharp slowdown above 80 in this run. We chose 40 for a conservative confirmation with the earlier transfer protocol. This is a shared transmit ceiling across all streams on each FOU interface. The option is off by default because healthy paths can perform better without a ceiling.

## Confirmation with 40 Mbit/s pacing

The final pass repeated the original shutdown and acknowledgment behavior. One 21-second transfer per direction and stream count, with three seconds between scheduled transfers. All nine uploads returned final byte counts, and all nine downloads returned data. No missing results were replaced with zero.

| TCP streams | Download Mbit/s | Upload Mbit/s |
|---|---:|---:|
| 1 | 34.828 | 36.675 |
| 8 | 37.524 | 40.520 |

These are payload bytes received through EOF divided by the nominal send window. Queued bytes can finish after the 21-second deadline, so 40.520 does not establish sustained throughput above 40. The earlier unpaced download medians were 0.65 and 5.54 Mbit/s respectively. The earlier upload medians were unavailable.

The diagnostic session lasted less than ten minutes. Temporary links and traffic control were created directly with Linux commands on both hosts. The package reproduces the tested queue settings at link creation. The packaged installer and restart behavior were tested separately in isolated Linux namespaces. No permanent installation or changes to the physical NIC were made on the WAN hosts.
