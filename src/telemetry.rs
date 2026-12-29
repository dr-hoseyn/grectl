use crate::{
    command::run,
    config::Config,
    health::{now, Health},
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    time::{Duration, Instant},
};

#[derive(Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Service {
    pub checked: u64,
    pub port: Option<u16>,
    pub ok: Option<bool>,
    pub connect_ms: Option<f64>,
    pub udp_reply_packets: Option<u64>,
    pub paused: bool,
}
#[derive(Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub conntrack: Option<u64>,
    pub conntrack_limit: Option<u64>,
    pub conntrack_pct: Option<f64>,
    pub rss_kib: Option<u64>,
    pub cycle_ms: f64,
    pub audit_ms: f64,
    pub cpu_pct: Option<f64>,
    pub alerts: Vec<String>,
}
pub fn number(p: &str) -> Option<u64> {
    fs::read_to_string(p).ok()?.trim().parse().ok()
}
pub fn mtu(c: &Config) -> Option<u64> {
    number(&format!("/sys/class/net/{}/mtu", c.name))
}
fn cpu() -> Option<(u64, u64)> {
    let s = fs::read_to_string("/proc/stat").ok()?;
    let v = s
        .lines()
        .next()?
        .split_whitespace()
        .skip(1)
        .take(8)
        .map(|x| x.parse::<u64>())
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    Some((v.iter().sum(), v.get(3)? + v.get(4)?))
}
#[derive(Default)]
pub struct Sampler {
    last: Option<(u64, u64)>,
    cursor: usize,
}
impl Sampler {
    pub fn capture(&mut self, c: &Config, h: &mut Health) {
        let p = &mut h.profile;
        let current = cpu();
        p.cpu_pct = current.zip(self.last).and_then(|((total, idle), (a, b))| {
            let diff = total.saturating_sub(a);
            (diff > 0)
                .then(|| 100. * diff.saturating_sub(idle.saturating_sub(b)) as f64 / diff as f64)
        });
        self.last = current;
        p.rss_kib = fs::read_to_string("/proc/self/status").ok().and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmRSS:"))?
                .split_whitespace()
                .nth(1)?
                .parse()
                .ok()
        });
        p.conntrack = number("/proc/sys/net/netfilter/nf_conntrack_count");
        p.conntrack_limit = number("/proc/sys/net/netfilter/nf_conntrack_max");
        p.conntrack_pct = p
            .conntrack
            .zip(p.conntrack_limit)
            .and_then(|(a, b)| (b > 0).then(|| 100. * a as f64 / b as f64));
        p.alerts.clear();
        if p.conntrack_pct.is_some_and(|x| x >= 80.) {
            p.alerts.push("conntrack_pressure".into())
        }
        if p.cpu_pct.is_some_and(|x| x >= 90.) {
            p.alerts.push("host_cpu_busy".into())
        }
        h.mtu = [mtu(c), c.secondary().as_ref().and_then(mtu)];
        if c.forward.is_empty() || h.checked.saturating_sub(h.service.checked) < 15 {
            return;
        }
        let svc = &mut h.service;
        svc.paused = p.conntrack_pct.is_some_and(|x| x >= 90.);
        svc.checked = now();
        svc.udp_reply_packets = udp_replies(c);
        if svc.paused || h.latency_ms.is_none() || c.service_checks == Some(false) {
            svc.ok = None;
            svc.connect_ms = None;
            return;
        }
        // One explicitly configured TCP destination per round, no payload.
        let Ok(maps) = c.mappings() else { return };
        let choices: Vec<_> = maps.iter().filter(|m| m.proto == "tcp").collect();
        let total: usize = choices
            .iter()
            .map(|m| usize::from(m.end - m.start) + 1)
            .sum();
        if total == 0 {
            return;
        }
        let mut slot = self.cursor % total;
        self.cursor = self.cursor.wrapping_add(1);
        for m in choices {
            let width = usize::from(m.end - m.start) + 1;
            if slot >= width {
                slot -= width;
                continue;
            }
            let port = m.dest + slot as u16;
            let secondary = c.secondary();
            let selected = if h.using_backup {
                secondary.as_ref().unwrap_or(c)
            } else {
                c
            };
            if crate::network::check_peer(selected).is_err() {
                svc.ok = None;
                svc.port = None;
                svc.connect_ms = None;
                p.alerts.push("service_route_conflict".into());
                return;
            }
            let addr = SocketAddr::new(selected.peer.into(), port);
            let start = Instant::now();
            let ok = TcpStream::connect_timeout(&addr, Duration::from_millis(650)).is_ok();
            svc.port = Some(port);
            svc.ok = Some(ok);
            svc.connect_ms = ok.then(|| start.elapsed().as_secs_f64() * 1000.);
            break;
        }
    }
}
fn udp_replies(c: &Config) -> Option<u64> {
    let raw = run(
        "nft",
        &[
            "-j",
            "list",
            "chain",
            "ip",
            &crate::firewall::table(c),
            "guard",
        ],
        None,
    )
    .ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let mut total = None;
    for entry in v["nftables"].as_array()? {
        let r = &entry["rule"];
        if r["comment"] == "grectl-udp-reply" {
            for e in r["expr"].as_array()? {
                if let Some(n) = e["counter"]["packets"].as_u64() {
                    total = Some(total.unwrap_or(0u64).saturating_add(n))
                }
            }
        }
    }
    total
}
fn counters(c: &Config) -> [u64; 4] {
    ["rx_bytes", "tx_bytes", "rx_dropped", "tx_dropped"].map(|key| {
        number(&format!("/sys/class/net/{}/statistics/{key}", c.name)).unwrap_or_default()
    })
}
pub fn dashboard(c: &Config, report: &Path, once: bool) -> Result<()> {
    let mut prev = [[0; 4]; 2];
    let mut last = Instant::now();
    let mut first = true;
    loop {
        let h: Health = serde_json::from_slice(&fs::read(report).context("start grectl first")?)?;
        let elapsed = last.elapsed().as_secs_f64().max(0.001);
        last = Instant::now();
        if !once {
            print!("\x1b[2J\x1b[H")
        }
        println!(
            "GRECTL    {}    {}    report age {}s   next interval {}s",
            c.name,
            h.state,
            now().saturating_sub(h.checked),
            h.cadence_seconds
        );
        println!("    PATH             RX Mb/s  TX Mb/s   RTT ms  JITTER    LOSS    MTU    DROPS");
        for (i, p) in std::iter::once(c).chain(c.secondary().as_ref()).enumerate() {
            let v = counters(p);
            let rate = |j: usize| {
                if first {
                    0.
                } else {
                    v[j].saturating_sub(prev[i][j]) as f64 * 8. / elapsed / 1e6
                }
            };
            let q = &h.quality[i];
            println!(
                " {}  {:15} {:7.2} {:8.2} {:8} {:6.1} {:6.1}% {:6} {:8}",
                if i == usize::from(h.using_backup) {
                    "*"
                } else {
                    " "
                },
                p.name,
                rate(0),
                rate(1),
                q.rtt_ms.map_or("-".into(), |x| format!("{x:.1}")),
                q.jitter_ms,
                q.loss_pct,
                h.mtu[i].unwrap_or_default(),
                v[2] + v[3]
            );
            prev[i] = v
        }
        println!(
            "Switches {}   last {}   recoveries {}",
            h.switches, h.switch_reason, h.recoveries
        );
        println!(
            "TCP {:?} reachable {:?}   UDP reply packets {:?}",
            h.service.port, h.service.ok, h.service.udp_reply_packets
        );
        println!(
            "Conntrack {:?}/{:?}   host CPU {:.1?}%   daemon RSS {:?} KiB",
            h.profile.conntrack, h.profile.conntrack_limit, h.profile.cpu_pct, h.profile.rss_kib
        );
        println!(
            "Cycle {:.1} ms   last audit {:.1} ms   alerts {:?}",
            h.profile.cycle_ms, h.profile.audit_ms, h.profile.alerts
        );
        for err in [&h.error, &h.backup_error].into_iter().flatten() {
            println!("{err:?}")
        }
        io::stdout().flush()?;
        if once {
            return Ok(());
        }
        first = false;
        std::thread::sleep(Duration::from_secs(1))
    }
}
