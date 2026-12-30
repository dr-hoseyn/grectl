use crate::{
    command::run,
    config::Config,
    events::LinkStats,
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
    pub confirmed: bool,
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
fn tcp_checks(
    paths: &[Config],
    errors: &[Option<String>],
    port: u16,
) -> Vec<(Option<bool>, Option<f64>)> {
    std::thread::scope(|scope| {
        let jobs = paths
            .iter()
            .enumerate()
            .map(|(i, path)| {
                let skip = errors.get(i).is_some_and(Option::is_some);
                scope.spawn(move || {
                    if skip || crate::network::check_peer(path).is_err() {
                        return (None, None);
                    }
                    let start = Instant::now();
                    match TcpStream::connect_timeout(
                        &SocketAddr::new(path.peer.into(), port),
                        Duration::from_millis(650),
                    ) {
                        Ok(stream)
                            if stream
                                .local_addr()
                                .is_ok_and(|addr| addr.ip() == path.inner) =>
                        {
                            (Some(true), Some(start.elapsed().as_secs_f64() * 1000.))
                        }
                        Ok(_) => (None, None),
                        Err(_) => (Some(false), None),
                    }
                })
            })
            .collect::<Vec<_>>();
        jobs.into_iter()
            .map(|j| j.join().unwrap_or_default())
            .collect()
    })
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct OutageCheck {
    pub checked: u64,
    pub port: u16,
    pub active: usize,
    pub paths: Vec<Option<bool>>,
    pub confirmed: Vec<usize>,
}
impl OutageCheck {
    pub fn success(&self, i: usize) -> bool {
        self.paths.get(i) == Some(&Some(true))
    }
    fn confirm(&mut self, old: &Self) {
        self.confirmed.clear();
        let i = self.active;
        if old.active != i
            || old.port != self.port
            || !(3..=12).contains(&self.checked.saturating_sub(old.checked))
            || old.paths.get(i) != Some(&Some(false))
            || self.paths.get(i) != Some(&Some(false))
        {
            return;
        }
        self.confirmed = (0..self.paths.len())
            .filter(|&j| self.success(j) && old.success(j))
            .collect();
    }
}

#[derive(Default)]
pub struct Sampler {
    last: Option<(u64, u64)>,
    // Exclusive end offset and last target port for each sorted TCP range.
    targets: Vec<(usize, u16)>,
    cursor: usize,
    repeat: bool,
    meters: [crate::observed::Meter; 9],
    epoch: Option<Instant>,
}
impl Sampler {
    pub fn new(c: &Config) -> Result<Self> {
        let mut sampler = Self::default();
        if c.service_checks != Some(false) {
            let mut end = 0;
            for m in c.mappings()?.into_iter().filter(|m| m.proto == "tcp") {
                let span = m.end - m.start;
                end += usize::from(span) + 1;
                sampler.targets.push((end, m.dest + span));
            }
        }
        Ok(sampler)
    }
    fn target(&self) -> Option<u16> {
        let slot = self.cursor % self.targets.last()?.0;
        let (end, last) = self.targets[self.targets.partition_point(|&(end, _)| end <= slot)];
        Some(last - (end - slot - 1) as u16)
    }
    pub fn refresh_pressure(h: &mut Health) {
        let p = &mut h.profile;
        p.conntrack = number("/proc/sys/net/netfilter/nf_conntrack_count");
        p.conntrack_limit = number("/proc/sys/net/netfilter/nf_conntrack_max");
        p.conntrack_pct = p
            .conntrack
            .zip(p.conntrack_limit)
            .and_then(|(a, b)| (b > 0).then_some(100. * a as f64 / b as f64));
        h.service.paused = p.conntrack_pct.is_some_and(|x| x >= 90.);
    }
    // UDP results are from this cycle. TCP can reuse a previous port number
    // but always requires a fresh handshake as evidence.
    pub fn outage_check(
        &self,
        paths: &[Config],
        h: &mut Health,
        needed: bool,
        udp: Vec<Option<bool>>,
    ) {
        let tcp_prior = h.outage_tcp.take();
        let udp_prior = h.outage_udp.take();
        if !needed
            || h.service.paused
            || paths[0].service_checks == Some(false)
            || paths[0].forward.is_empty()
            || h.path_errors.get(h.active).is_some_and(Option::is_some)
        {
            return;
        }
        let (port, results, prior, output) = if let Some(port) = paths[0].udp_echo_port {
            if udp.len() != paths.len() {
                return;
            }
            (port, udp, udp_prior, &mut h.outage_udp)
        } else {
            let Some(port) = tcp_prior
                .as_ref()
                .map(|p| p.port)
                .or(h.service.port.filter(|_| h.service.ok == Some(true)))
                .or_else(|| self.target())
            else {
                return;
            };
            let results = tcp_checks(paths, &h.path_errors, port)
                .into_iter()
                .map(|x| x.0)
                .collect();
            (port, results, tcp_prior, &mut h.outage_tcp)
        };
        let mut check = OutageCheck {
            active: h.active,
            checked: now(),
            port,
            paths: results,
            confirmed: vec![],
        };
        if let Some(old) = prior {
            check.confirm(&old);
        }
        *output = Some(check);
    }
    pub fn capture(&mut self, paths: &[Config], h: &mut Health) {
        let c = &paths[0];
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

        p.alerts.clear();
        if p.conntrack_pct.is_some_and(|x| x >= 80.) {
            p.alerts.push("conntrack_pressure".into())
        }
        if p.cpu_pct.is_some_and(|x| x >= 90.) {
            p.alerts.push("host_cpu_busy".into())
        }
        let timestamp = self.epoch.get_or_insert_with(Instant::now).elapsed();
        h.adaptive.observed.clear();
        for (i, d) in paths.iter().enumerate() {
            let rates = self.meters[i].sample(timestamp, counters(d));
            h.adaptive.observed.push(rates);
        }
        if h.adaptive
            .observed
            .iter()
            .any(|r| r.drop_delta.is_some_and(|v| v != [0, 0]))
        {
            p.alerts.push("tunnel_drops".into())
        }
        h.mtu = paths.iter().map(mtu).collect();
        if c.forward.is_empty()
            || h.checked.saturating_sub(h.service.checked) < if self.repeat { 3 } else { 15 }
        {
            return;
        }
        let svc = &mut h.service;
        let rechecking = std::mem::take(&mut self.repeat);
        svc.confirmed = false;
        svc.paused = p.conntrack_pct.is_some_and(|x| x >= 90.);
        svc.checked = now();
        h.adaptive.udp_replies = udp_replies(c).unwrap_or_default();
        svc.udp_reply_packets =
            (!h.adaptive.udp_replies.is_empty()).then(|| h.adaptive.udp_replies.iter().sum());
        if svc.paused || h.latency_ms.is_none() || c.service_checks == Some(false) {
            h.service_paths.clear();
            svc.ok = None;
            svc.connect_ms = None;
            return;
        }
        // One explicitly configured TCP destination per round, no payload.
        if let Some(port) = self.target() {
            let tests = tcp_checks(paths, &h.path_errors, port);
            let differential =
                tests[h.active].0 == Some(false) && tests.iter().any(|t| t.0 == Some(true));
            svc.confirmed =
                rechecking && differential && svc.port == Some(port) && svc.ok == Some(false);
            if differential && !rechecking {
                self.repeat = true;
            } else {
                self.cursor = self.cursor.wrapping_add(1);
            }
            h.service_paths = tests.iter().map(|x| x.0).collect();
            svc.port = Some(port);
            (svc.ok, svc.connect_ms) = tests[h.active];
        }
    }
}
#[test]
fn targets_follow_input_ports_wrap_and_translate() {
    let mut c: Config = toml::from_str(include_str!("../examples/iran.toml")).unwrap();
    c.forward[0].targets = Some(vec!["65535".into()]);
    c.forward.reverse();
    let mut sampler = Sampler::new(&c).unwrap();
    for (slot, port) in [65535, 8080, 20000, 20001, 20002, 65535]
        .into_iter()
        .enumerate()
    {
        sampler.cursor = slot;
        assert_eq!(sampler.target(), Some(port));
    }
    c.service_checks = Some(false);
    assert_eq!(Sampler::new(&c).unwrap().target(), None);
    c.service_checks = Some(true);
    for f in &mut c.forward {
        f.protocol = "udp".into();
    }
    assert_eq!(Sampler::new(&c).unwrap().target(), None);
}
#[test]
fn confirmation_requires_matching_fresh_evidence() {
    let old = OutageCheck {
        active: 0,
        port: 8443,
        checked: 20,
        paths: vec![Some(false), Some(true), Some(false)],
        confirmed: vec![],
    };
    let mut new = OutageCheck {
        active: 0,
        port: 8443,
        checked: 23,
        paths: vec![Some(false), Some(true), Some(true)],
        confirmed: vec![],
    };
    new.confirm(&old);
    assert_eq!(new.confirmed, [1]);
    for t in [19, 20, 22, 33] {
        new.checked = t;
        new.confirm(&old);
        assert!(new.confirmed.is_empty());
    }
    new.checked = 25;
    new.port = 8444;
    new.confirm(&old);
    assert!(new.confirmed.is_empty());
    new.port = 8443;
    new.paths[0] = None;
    new.confirm(&old);
    assert!(new.confirmed.is_empty());
}
#[test]
fn udp_outage_only_uses_this_round_and_respects_pause() {
    let mut c: Config = toml::from_str(include_str!("../examples/iran.toml")).unwrap();
    c.udp_echo_port = Some(38081);
    let paths = c.paths();
    let sampler = Sampler::new(&c).unwrap();
    let mut h = Health::default();
    sampler.outage_check(&paths, &mut h, true, vec![Some(true)]);
    h.observe(None, 3);
    assert_eq!(h.state, "udp_reachable");
    assert!(h.outage_tcp.is_none());
    assert_eq!(h.outage_udp.as_ref().unwrap().port, 38081);
    assert!(h.metrics().contains("grectl_udp_reachable_without_echo 1"));
    sampler.outage_check(&paths, &mut h, true, vec![None]);
    h.observe(None, 3);
    assert_eq!(h.state, "suspect");
    h.service.paused = true;
    sampler.outage_check(&paths, &mut h, true, vec![Some(true)]);
    assert!(h.outage().is_none());
    h.service.paused = false;
    sampler.outage_check(&paths, &mut h, false, vec![Some(true)]);
    assert!(h.outage().is_none());
}
#[test]
fn wide_range_uses_one_entry() {
    let mut c: Config = toml::from_str(include_str!("../examples/iran.toml")).unwrap();
    c.forward.truncate(1);
    c.forward[0].ports = vec!["3000-65535".into()];
    c.forward[0].targets = None;
    let mut sampler = Sampler::new(&c).unwrap();
    assert_eq!(sampler.targets.len(), 1);
    sampler.cursor = 62535;
    assert_eq!(sampler.target(), Some(65535));
    sampler.cursor += 1;
    assert_eq!(sampler.target(), Some(3000));
}
fn udp_replies(c: &Config) -> Option<Vec<u64>> {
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
    let mut total = vec![];
    for entry in v["nftables"].as_array()? {
        let r = &entry["rule"];
        if r["comment"] == "grectl-udp-reply" {
            for e in r["expr"].as_array()? {
                if let Some(n) = e["counter"]["packets"].as_u64() {
                    total.push(n)
                }
            }
        }
    }
    Some(total)
}
fn counters(c: &Config) -> Option<LinkStats> {
    crate::events::counters(&c.name).or_else(|| {
        let index = || u32::try_from(number(&format!("/sys/class/net/{}/ifindex", c.name))?).ok();
        let ifindex = index()?;
        let read = |k: &str| number(&format!("/sys/class/net/{}/statistics/{k}", c.name));
        let sample = LinkStats {
            ifindex,
            bytes: [read("rx_bytes")?, read("tx_bytes")?],
            drops: [read("rx_dropped")?, read("tx_dropped")?],
        };
        (ifindex == index()?).then_some(sample)
    })
}
fn count_rows(mut reader: impl io::BufRead, tcp: bool) -> io::Result<usize> {
    let mut row = Vec::with_capacity(256);
    reader.read_until(b'\n', &mut row)?;
    let mut total = 0;
    loop {
        row.clear();
        if reader.read_until(b'\n', &mut row)? == 0 {
            return Ok(total);
        }
        let state = row
            .split(u8::is_ascii_whitespace)
            .filter(|s| !s.is_empty())
            .nth(3);
        if state.is_some_and(|s| !tcp || s == b"01") {
            total += 1;
        }
    }
}

type Counts = [Option<usize>; 2];

fn socket_counts() -> Counts {
    ["tcp", "udp"].map(|proto| {
        let mut n = 0;
        for family in ["", "6"] {
            let path = format!("/proc/net/{proto}{family}");
            let f = match fs::File::open(path) {
                Ok(f) => f,
                Err(e) if !family.is_empty() && e.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => return None,
            };
            n += count_rows(io::BufReader::new(f), proto == "tcp").ok()?;
        }
        Some(n)
    })
}

#[derive(Default)]
struct SocketSampler {
    worker: Option<std::thread::JoinHandle<(Counts, Instant)>>,
    sampled: Option<Instant>,
    counts: Counts,
}

impl SocketSampler {
    fn refresh(&mut self, scan: fn() -> Counts) {
        if self.worker.as_ref().is_some_and(|w| w.is_finished()) {
            let (counts, completed) = self
                .worker
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| ([None; 2], Instant::now()));
            self.counts = counts;
            self.sampled = Some(completed);
        }
        if self.worker.is_none() && self.sampled.is_none_or(|t| t.elapsed().as_secs() >= 15) {
            match std::thread::Builder::new()
                .name("socket-count".into())
                .spawn(move || (scan(), Instant::now()))
            {
                Ok(worker) => self.worker = Some(worker),
                Err(_) => {
                    self.counts = [None; 2];
                    self.sampled = Some(Instant::now());
                }
            }
        }
    }
}

#[test]
fn socket_table_states_and_fragmented_rows() {
    let table = b"sl local remote st\n  0: a b 01 extra\n 1: a b 0A\n 2: a b 08\n\n 3: a b 01";
    for size in [1, 7, 8192] {
        let reader = || io::BufReader::with_capacity(size, &table[..]);
        assert_eq!(count_rows(reader(), true).unwrap(), 2);
        assert_eq!(count_rows(reader(), false).unwrap(), 4);
    }
}

#[test]
fn socket_scan_never_queues_overlapping_jobs() {
    let (release, gate) = std::sync::mpsc::channel();
    let mut sampler = SocketSampler {
        worker: Some(std::thread::spawn(move || {
            gate.recv().unwrap();
            ([Some(10000), Some(2)], Instant::now())
        })),
        ..Default::default()
    };
    let id = sampler.worker.as_ref().unwrap().thread().id();
    sampler.refresh(|| panic!("overlapping scan"));
    assert_eq!(sampler.worker.as_ref().unwrap().thread().id(), id);
    release.send(()).unwrap();
    let start = Instant::now();
    while sampler.worker.is_some() {
        sampler.refresh(|| panic!("cache expired early"));
        assert!(start.elapsed().as_secs() < 5);
        std::thread::yield_now();
    }
    assert_eq!(sampler.counts, [Some(10000), Some(2)]);
}

fn show<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map_or_else(|| "-".into(), |x| x.to_string())
}
fn pair(v: Option<[f64; 2]>) -> String {
    v.map_or_else(|| "-".into(), |[rx, tx]| format!("{rx:.2}/{tx:.2}"))
}
pub fn dashboard(c: &Config, report: &Path, once: bool) -> Result<()> {
    let paths = c.paths();
    let mut prev: Vec<Option<(Instant, LinkStats)>> = vec![None; paths.len()];
    let mut first = true;
    let mut sampler = SocketSampler::default();
    loop {
        let h: Health = serde_json::from_slice(&fs::read(report).context("start grectl first")?)?;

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
        println!(
            "New flow targets (%) {:?}    TCP {}",
            h.adaptive.weights, h.adaptive.cc
        );
        let core_load = h
            .adaptive
            .core_ids
            .iter()
            .zip(&h.adaptive.cores)
            .map(|(id, load)| format!("{id}={load:.0}%"))
            .collect::<Vec<_>>()
            .join(" ");
        println!(
            "Core load {core_load}    Kernel deltas {:?}",
            h.adaptive.kernel
        );
        for (i, w) in h.adaptive.windows.iter().enumerate() {
            println!(
                "Path {i} loss 10s/60s/15m  {:.1}/{:.1}/{:.1}%  UDP echo loss {}  congestion {}",
                w[0].loss,
                w[1].loss,
                w[2].loss,
                show(
                    h.adaptive
                        .udp
                        .get(i)
                        .filter(|v| v.samples > 0)
                        .map(|v| format!("{:.1}%", v.loss))
                ),
                show(h.adaptive.congested.get(i))
            );
        }
        let socket_age = if once {
            sampler.counts = socket_counts();
            "now".to_string()
        } else {
            sampler.refresh(socket_counts);
            sampler.sampled.map_or_else(
                || "pending".to_string(),
                |t| format!("{}s", t.elapsed().as_secs()),
            )
        };
        println!(
            "Host TCP established {}   UDP sockets {}   sample age {}   Short probes Mb/s down/up   age {}",
            show(sampler.counts[0]),
            show(sampler.counts[1]),
            socket_age,
            show(
                (h.adaptive.survey.time > 0)
                    .then(|| format!("{}s", now().saturating_sub(h.adaptive.survey.time)))
            )
        );
        if !h.adaptive.survey.paths.is_empty() {
            println!(
                "Capacity weighting {}",
                if crate::capacity::usable(&h.adaptive) {
                    "available"
                } else {
                    "suspended (incomplete or contradicted samples)"
                }
            );
        }
        for (i, p) in h.adaptive.survey.paths.iter().enumerate() {
            println!(
                "Path {i} direct {}  GRE {}  BBR {}  CUBIC {}",
                pair(p.direct),
                pair(p.gre),
                pair(p.bbr),
                pair(p.cubic)
            );
        }
        if let Ok(data) = fs::read(crate::root().join("queues.state")) {
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&data) {
                for p in &paths {
                    if let Some(action) = v[&p.name]["action"].as_str() {
                        println!("{} last optimization {}", p.name, action)
                    }
                }
            }
        }
        if !c.forward.is_empty() {
            println!(
                "Ingress GRE traffic    RX includes user downloads    TX includes user uploads"
            );
        }
        println!("    PATH             RX Mb/s  TX Mb/s   RTT ms  JITTER    LOSS    MTU    DROPS");
        for (i, p) in paths.iter().enumerate() {
            if let Some(port) = p.fou_port {
                println!("Path {i} GRE over FOU UDP {port}");
                if let Some(v) = h.adaptive.pacing.get(i) {
                    println!("    Pacing {}   TX limit {} Mb/s   confirmed {} Mb/s   backlog {:.1} ms   {}",v.mode,show(v.tx_limit_mbps),show(v.stable_mbps),v.backlog_ms,v.state);
                }
            } else {
                println!("Path {i} native GRE");
            }
            let Some(v) = counters(p) else {
                prev[i] = None;
                println!("   {:15} counters unavailable", p.name);
                continue;
            };
            let sampled = Instant::now();
            let matching = h
                .adaptive
                .observed
                .get(i)
                .filter(|r| r.ifindex == Some(v.ifindex));
            if let Some(s) = matching {
                if let (Some(last), Some(peak)) = (s.latest_mbps, s.peak_mbps) {
                    println!("Path {i} observed RX/TX Mb/s ({:.1}s) {:.2?}   peaks over up to 15m {:.2?} ({} windows)",s.interval_ms as f64/1000.,last,peak,s.windows);
                }
            }
            let rate = |j: usize| {
                prev[i]
                    .and_then(|(prior, old)| {
                        let elapsed = sampled.duration_since(prior).as_secs_f64();
                        if !v.follows(old) || elapsed > 75. {
                            return None;
                        }
                        let delta = v.bytes[j] - old.bytes[j];
                        (elapsed > 0.).then_some(delta as f64 * 8e-6 / elapsed)
                    })
                    .or_else(|| {
                        if first {
                            matching?.latest_mbps.map(|x| x[j])
                        } else {
                            None
                        }
                    })
                    .map_or_else(|| "-".into(), |x| format!("{x:.2}"))
            };
            let Some(q) = h.quality.get(i) else { continue };
            println!(
                " {}  {:15} {:>7} {:>8} {:8} {:6.1} {:6.1}% {:6} {:8}",
                if i == h.active { "*" } else { " " },
                p.name,
                rate(0),
                rate(1),
                q.rtt_ms.map_or("-".into(), |x| format!("{x:.1}")),
                q.jitter_ms,
                q.loss_pct,
                h.mtu.get(i).copied().flatten().unwrap_or_default(),
                v.drops[0].saturating_add(v.drops[1])
            );
            prev[i] = Some((sampled, v))
        }
        println!(
            "Switches {}   last {}   recoveries {}",
            h.switches, h.switch_reason, h.recoveries
        );
        println!(
            "Scheduled TCP {} reachable {}   UDP replies {}  per path {:?}",
            show(h.service.port),
            show(h.service.ok),
            show(h.service.udp_reply_packets),
            h.adaptive.udp_replies
        );
        if let Some(check) = h.outage() {
            println!(
                "Missing echo   fresh {} port {}   paths {:?}   confirmed alternatives {:?}",
                if h.outage_udp.is_some() { "UDP" } else { "TCP" },
                check.port,
                check.paths,
                check.confirmed
            );
        }
        println!(
            "Conntrack {}/{}   host CPU {}   daemon RSS {} KiB",
            show(h.profile.conntrack),
            show(h.profile.conntrack_limit),
            show(h.profile.cpu_pct.map(|v| format!("{v:.1}%"))),
            show(h.profile.rss_kib)
        );
        println!(
            "Cycle {:.1} ms   last audit {:.1} ms   alerts {:?}",
            h.profile.cycle_ms, h.profile.audit_ms, h.profile.alerts
        );
        println!(
            "Warnings {:?}   TCP paths {}   hourly RTT {}   errors {:?}",
            h.warnings,
            h.service_paths
                .iter()
                .copied()
                .map(show)
                .collect::<Vec<_>>()
                .join("/"),
            h.hourly_ms
                .iter()
                .map(|r| show(r.map(|x| format!("{x:.1}"))))
                .collect::<Vec<_>>()
                .join("/"),
            h.path_errors.iter().flatten().collect::<Vec<_>>()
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
