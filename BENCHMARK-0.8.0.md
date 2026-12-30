# GRE and GRE over FOU on one server pair

**Native GRE was the better choice for this route during the test.** Small echo responses alone would have given a misleading picture. These measurements do not identify the cause of the transfer failures or predict performance on other routes.

## TCP transfer results

Download means service host to ingress. Upload means ingress to service host. Values are decimal Mbit/s for the entire group of TCP connections. The median requires at least two rounds with all receiver counts available. A dash means no usable median.

| Path | Direction | Streams | Round 1 | Round 2 | Round 3 | Median | Missing receiver counts |
|---|---|---:|---:|---:|---:|---:|---:|
| GRE | Download | 1 | 206.37 | 233.26 | 143.31 | 206.37 | 0/3 |
| FOU | Download | 1 | 0.65 | 0.65 | 0.65 | 0.65 | 0/3 |
| GRE | Upload | 1 | 216.23 | 229.91 | 209.51 | 216.23 | 0/3 |
| FOU | Upload | 1 | incomplete | incomplete | incomplete | - | 3/3 |
| GRE | Download | 8 | 1026.26 | 1125.65 | 1328.87 | 1125.65 | 0/24 |
| FOU | Download | 8 | 5.54 | 5.54 | 5.07 | 5.54 | 0/24 |
| GRE | Upload | 8 | 1445.69 | 1647.41 | 1511.42 | 1511.42 | 0/24 |
| FOU | Upload | 8 | incomplete | incomplete | incomplete | - | 24/24 |

Each rate uses bytes counted at the receiver divided by the scheduled 21 seconds, including startup. Download counts can include an early close. Upload needs a final byte count from the far end. A timeout or missing count leaves the rate unknown even if some data arrived. No missing result is treated as zero throughput.

## Echo probes during the same window

| Path | Probe | Successful | Median ms | p95 ms | Mean absolute change ms |
|---|---|---:|---:|---:|---:|
| GRE | UDP echo | 299/299 | 99.43 | 103.73 | 4.21 |
| FOU | UDP echo | 299/299 | 91.01 | 94.35 | 0.44 |
| GRE | TCP connect + echo | 299/299 | 199.04 | 207.16 | 8.20 |
| FOU | TCP connect + echo | 299/299 | 181.98 | 187.85 | 0.69 |

Each path received a 96-byte UDP echo probe and a separate TCP connect with a one-byte echo every two seconds through second 596. Times include local socket setup. The p95 uses nearest rank. Mean absolute change compares adjacent successful probes. Unanswered probes are application failures and do not directly measure packet loss.

## Method and limits

- One 600-second IPv4 WAN run on 2026-12-30 from 07:30:25 to 07:40:25 UTC. The traffic endpoints were the two servers themselves. This isolates tunnel performance from public port forwarding and application processing.
- Two temporary interfaces per server, matching the auto layout. Native GRE used MTU 1476. GRE in UDP used port 4754, key 4754 and MTU 1464. Standalone unkeyed FOU and IPv6 transport were tested separately in Linux namespaces.
- TCP BBR on benchmark sockets. System congestion control was left unchanged. Only one bulk group ran at a time. Starting at second 5, each 49-second slot scheduled two 21-second transfers 24 seconds apart. Each pair of slots tested both paths. Order was GRE/FOU, FOU/GRE, FOU/GRE, GRE/FOU, GRE/FOU, FOU/GRE. Odd pairs used one stream with download first. Even pairs used eight streams with upload first.
- The client allowed 1.7 seconds per connect operation and 2.5 seconds per bulk socket operation. The service used three seconds per operation. Individual streams could finish early. No tuning or retest based on interim results.
- The Rust executable tested from 6b91777 matches the executable packaged from 0757b8f byte for byte. SHA-256 `efb40b56b7fee75cc38a56b7b8882095b90397a585de8c3a80d1aab9370a231b`. The subsequent changes covered the backup editor and installer tests.
