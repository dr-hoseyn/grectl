use crate::{
    config::Config,
    health::{now, Health},
    network::check_peer,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    net::UdpSocket,
    time::{Duration, Instant},
};
#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Stats {
    pub samples: usize,
    pub loss: f64,
    pub ms: Option<f64>,
}
#[derive(Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    pub weights: Vec<u8>,
    pub pacing: Vec<crate::pacing::Status>,
    pub survey: crate::capacity::Survey,
    pub observed: Vec<crate::observed::Rates>,
    pub udp_replies: Vec<u64>,
    pub windows: Vec<[Stats; 3]>,
    pub udp: Vec<Stats>,
    pub core_ids: Vec<usize>,
    pub cores: Vec<f64>,
    pub kernel: BTreeMap<String, u64>,
    pub congested: Vec<bool>,
    pub cc: String,
}
#[derive(Default)]
pub struct Engine {
    data: VecDeque<(u64, Vec<Option<f64>>)>,
    udp: [VecDeque<(u64, Option<f64>)>; 9],
    cores: CpuTimes,
    kernel: BTreeMap<String, u64>,
    saved: u64,
    changed: u64,
    proposal: Option<(usize, u8)>,
    votes: u8,
    misses: [u32; 9],
}
fn summarize(data: &VecDeque<(u64, Vec<Option<f64>>)>, i: usize, from: u64) -> Stats {
    stats(
        data.iter()
            .rev()
            .take_while(|(t, _)| *t >= from)
            .map(|(_, v)| v.get(i).copied().flatten()),
    )
}
fn stats(values: impl Iterator<Item = Option<f64>>) -> Stats {
    let mut count = 0;
    let mut ok = 0;
    let mut sum = 0.;
    for v in values {
        count += 1;
        if let Some(ms) = v {
            ok += 1;
            sum += ms;
        }
    }
    Stats {
        samples: count,
        loss: 100. * (count - ok) as f64 / count.max(1) as f64,
        ms: if ok > 0 { Some(sum / ok as f64) } else { None },
    }
}
fn ready_to_share(a: &Report, j: usize) -> bool {
    a.congested.get(j) != Some(&true)
        && a.pacing.get(j).is_some_and(|p| {
            p.tx_limit_mbps.is_some()
                && !matches!(p.state.as_str(), "backoff" | "cooldown" | "pressure")
        })
        && a.survey
            .paths
            .get(j)
            .is_none_or(|s| s.upload_retrans_pct.unwrap_or(0.) < 10.)
}
pub fn weights(n: usize, i: usize, share: Option<(usize, u8)>) -> Vec<u8> {
    let mut v = vec![0; n];
    v[i] = 100;
    if let Some((j, p)) = share {
        v[j] = p;
        v[i] = 100 - p;
    }
    v
}
type CpuTimes = BTreeMap<usize, (u64, u64)>;
fn cpu_times(raw: &str) -> CpuTimes {
    raw.lines()
        .take_while(|line| line.starts_with("cpu"))
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let id = fields.next()?.strip_prefix("cpu")?.parse().ok()?;
            let mut total = 0u64;
            let mut idle = 0u64;
            let mut count = 0;
            for (i, field) in fields.take(8).enumerate() {
                let ticks = field.parse::<u64>().ok()?;
                total = total.checked_add(ticks)?;
                if i == 3 || i == 4 {
                    idle = idle.checked_add(ticks)?;
                }
                count += 1;
            }
            (count >= 5).then_some((id, (total, idle)))
        })
        .collect()
}
fn cpu_loads(prev: &CpuTimes, curr: &CpuTimes) -> (Vec<usize>, Vec<f64>) {
    curr.iter()
        .filter_map(|(&id, &(total, idle))| {
            let &(old, rest) = prev.get(&id)?;
            let ticks = total.checked_sub(old)?;
            let busy = ticks.checked_sub(idle.checked_sub(rest)?)?;
            if ticks == 0 {
                return None;
            }
            Some((id, 100. * busy as f64 / ticks as f64))
        })
        .unzip()
}
fn kernel() -> BTreeMap<String, u64> {
    let raw = fs::read_to_string("/proc/net/snmp").unwrap_or_default();
    let mut out = BTreeMap::new();
    let mut lines = raw.lines();
    while let (Some(names), Some(values)) = (lines.next(), lines.next()) {
        let section = names.split(':').next().unwrap_or("");
        if values.split(':').next() != Some(section) {
            continue;
        }
        for (k, v) in names.split_whitespace().zip(values.split_whitespace()) {
            if matches!(
                (section, k),
                ("Udp", "RcvbufErrors" | "SndbufErrors" | "InErrors")
                    | ("Ip", "ReasmFails" | "FragFails" | "FragCreates")
                    | ("Tcp", "RetransSegs" | "OutSegs")
            ) {
                if let Ok(value) = v.parse() {
                    out.insert(k.into(), value);
                }
            }
        }
    }
    out
}
fn echo(c: &Config, port: u16) -> Option<Result<f64, ()>> {
    check_peer(c).ok()?;
    let s = UdpSocket::bind((c.inner, 0)).ok()?;
    s.set_read_timeout(Some(Duration::from_millis(650))).ok()?;
    s.connect((c.peer, port)).ok()?;
    let tag = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let data = format!("grectl {:084}{:05}", tag, s.local_addr().ok()?.port());
    let start = Instant::now();
    if s.send(data.as_bytes()).ok()? != data.len() {
        return None;
    }
    let mut buf = [0; 128];
    match s.recv(&mut buf) {
        Ok(n) if &buf[..n] == data.as_bytes() => Some(Ok(start.elapsed().as_secs_f64() * 1000.)),
        Ok(_) => Some(Err(())),
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::WouldBlock
                    | std::io::ErrorKind::TimedOut
                    | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            Some(Err(()))
        }
        Err(_) => None,
    }
}
fn history(c: &Config) -> std::path::PathBuf {
    crate::file(c, "history")
}
pub fn read_history(c: &Config) -> anyhow::Result<Value> {
    let mut rows = vec![];
    let dir = history(c);
    if dir.exists() {
        for f in fs::read_dir(dir)? {
            let f = f?;
            if !f.file_type()?.is_file() || f.path().extension().is_none_or(|x| x != "json") {
                continue;
            }
            let v: Value = serde_json::from_slice(&fs::read(f.path())?)?;
            if let Some(items) = v.as_array() {
                rows.extend(
                    items
                        .iter()
                        .filter(|v| v["time"].as_u64().unwrap_or(0) > now().saturating_sub(604800))
                        .cloned(),
                );
            }
        }
    }
    rows.sort_by_key(|v| v["time"].as_u64());
    Ok(json!(rows))
}
fn record(c: &Config, h: &Health, t: u64) -> anyhow::Result<()> {
    let dir = history(c);
    fs::create_dir_all(&dir)?;
    let hour = t / 3600;
    let file = dir.join(format!("{}.json", hour % 168));
    let mut rows: Vec<Value> = fs::read(&file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    rows.retain(|v| {
        v["time"]
            .as_u64()
            .is_some_and(|s| s / 3600 == hour && s / 60 != t / 60)
    });
    rows.push(json!({"time":t,"paths":h.adaptive.windows.iter().map(|w|&w[1]).collect::<Vec<_>>(),"udp":h.adaptive.udp,"capacity":h.adaptive.survey,"observed":h.adaptive.observed,"active":h.active,"weights":h.adaptive.weights,"state":h.state}));
    crate::network::save(&file, &rows)
}
impl Engine {
    // One opt-in probe per eligible path feeds both quality and failover.
    // Unknowns (e.g. no route) are excluded from the datagram loss denominator.
    pub fn sample_udp(&mut self, paths: &[Config], h: &Health) -> Vec<Option<bool>> {
        let c = &paths[0];
        let Some(port) = c.udp_echo_port.filter(|_| {
            !c.forward.is_empty() && !h.service.paused && c.service_checks != Some(false)
        }) else {
            return vec![];
        };
        let samples = std::thread::scope(|s| {
            paths
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let blocked = h.path_errors.get(i).is_some_and(Option::is_some);
                    s.spawn(move || if blocked { None } else { echo(p, port) })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|j| j.join().ok().flatten())
                .collect::<Vec<_>>()
        });
        let t = now();
        samples
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                s.map(|r| {
                    self.udp[i].push_back((t, r.ok()));
                    r.is_ok()
                })
            })
            .collect()
    }
    pub fn step(
        &mut self,
        paths: &[Config],
        h: &mut Health,
        r: &[Option<f64>],
        share: Option<(usize, u8)>,
    ) -> Option<(usize, u8)> {
        let t = now();
        let c = &paths[0];
        self.data.push_back((t, r.to_vec()));
        while self
            .data
            .front()
            .is_some_and(|v| v.0 < t.saturating_sub(900))
            || self.data.len() > 901
        {
            self.data.pop_front();
        }
        for q in &mut self.udp[..paths.len()] {
            while q.front().is_some_and(|v| v.0 < t.saturating_sub(60)) || q.len() > 61 {
                q.pop_front();
            }
        }
        let a = &mut h.adaptive;
        a.weights = weights(r.len(), h.active, share);
        a.windows = (0..r.len())
            .map(|i| [10, 60, 900].map(|d| summarize(&self.data, i, t.saturating_sub(d))))
            .collect();
        a.udp = (0..r.len())
            .map(|i| stats(self.udp[i].iter().map(|(_, v)| *v)))
            .collect();
        a.congested = a
            .windows
            .iter()
            .map(|w| {
                w[0].samples >= 2
                    && w[2].samples >= 8
                    && (w[0].loss >= 25.
                        || w[0].ms.unwrap_or_default() > w[2].ms.unwrap_or_default() * 1.35 + 10.)
            })
            .collect();
        let curr = cpu_times(&fs::read_to_string("/proc/stat").unwrap_or_default());
        (a.core_ids, a.cores) = cpu_loads(&self.cores, &curr);
        self.cores = curr;
        if a.cores.iter().any(|v| *v > 95.) {
            h.profile.alerts.push("cpu_core_busy".into());
        }
        let counters = kernel();
        a.kernel.clear();
        for (key, n) in &counters {
            let delta = n.saturating_sub(*self.kernel.get(key).unwrap_or(n));
            if delta > 0 && !matches!(key.as_str(), "RetransSegs" | "OutSegs") {
                h.profile.alerts.push(key.clone())
            }
            a.kernel.insert(key.clone(), delta);
        }
        self.kernel = counters;
        a.cc = fs::read_to_string("/proc/sys/net/ipv4/tcp_congestion_control")
            .unwrap_or_default()
            .trim()
            .into();
        if a.congested[h.active] && a.kernel.get("RetransSegs").copied().unwrap_or_default() > 0 {
            h.profile.alerts.push(format!("congestion_review_{}", a.cc));
        }
        if t / 60 != self.saved {
            self.saved = t / 60;
            if let Err(e) = record(c, h, t) {
                crate::event("history_error", &e.to_string())
            }
        }
        if !c.balance || c.forward.is_empty() || r.len() < 2 {
            return None;
        }
        for (miss, sample) in self.misses.iter_mut().zip(r) {
            *miss = if sample.is_some() {
                0
            } else {
                miss.saturating_add(1)
            };
        }
        let i = h.active;
        let score = |j: usize| {
            let w = &h.adaptive.windows[j];
            let u = &h.adaptive.udp[j];
            let loss = if w[1].samples >= 5 { w[1].loss } else { 0. };
            w[1].ms.unwrap_or(999.)
                + loss * 2.
                + w[2].ms.unwrap_or(999.) * 0.1
                + if h.adaptive.congested[j] { 60. } else { 0. }
                + if u.samples >= 4 {
                    u.loss * 3. + u.ms.unwrap_or(999.) * 0.2
                } else {
                    0.
                }
        };
        // Avoid adding a second FOU path under CPU pressure or while a
        // controller is backing off. Explicit native balancing stays unchanged.
        let valid = |j: usize| {
            let fou_ready = paths[j].fou_max_mbps.is_none()
                || (ready_to_share(&h.adaptive, j)
                    && h.adaptive.cores.iter().filter(|v| **v < 95.).count() >= 2);
            fou_ready
                && r[j].is_some()
                && h.quality[j].samples >= 4
                && h.service_paths.get(j) != Some(&Some(false))
                && h.adaptive.windows[j][1].loss < 30.
                && !(h.adaptive.udp[j].samples >= 5 && h.adaptive.udp[j].loss >= 40.)
        };
        let best = (0..r.len())
            .filter(|&j| j != i && valid(j))
            .min_by(|&x, &y| {
                crate::capacity::cost(h, x, score(x)).total_cmp(&crate::capacity::cost(
                    h,
                    y,
                    score(y),
                ))
            });
        let proposed = if valid(i) {
            best.map(|j| {
                (
                    j,
                    crate::capacity::usable(&h.adaptive)
                        .then(|| {
                            crate::capacity::split(&h.adaptive.survey, i, j, score(i), score(j))
                        })
                        .flatten()
                        .unwrap_or_else(|| ratio(score(i), score(j))),
                )
            })
        } else {
            None
        };
        if share.is_some_and(|(j, _)| {
            self.misses[j] >= c.failures.unwrap_or(3)
                || h.path_errors.get(j).is_some_and(Option::is_some)
                || h.adaptive.windows[j][0].loss >= 75. && h.adaptive.windows[j][0].samples >= 2
        }) {
            self.changed = t;
            self.votes = 0;
            return None;
        }
        if self.proposal != proposed {
            self.proposal = proposed;
            self.votes = 0;
        }
        self.votes = self.votes.saturating_add(1);
        if self.votes >= 3 && proposed != share && t >= self.changed + 30 {
            self.changed = t;
            self.votes = 0;
            proposed
        } else {
            share
        }
    }
}
fn ratio(a: f64, b: f64) -> u8 {
    if b > a * 1.25 + 5. {
        20
    } else if a > b * 1.25 + 5. {
        80
    } else {
        50
    }
}
#[test]
fn suppressed_udp_does_not_add_loss_samples() {
    let mut c: Config = toml::from_str(include_str!("../examples/iran.toml")).unwrap();
    let mut engine = Engine::default();
    let mut h = Health::default();
    assert!(engine.sample_udp(&c.paths(), &h).is_empty());
    c.udp_echo_port = Some(38081);
    h.path_errors = vec![Some("admin down".into())];
    assert_eq!(engine.sample_udp(&c.paths(), &h), [None]);
    assert!(engine.udp[0].is_empty());
    h.service.paused = true;
    assert!(engine.sample_udp(&c.paths(), &h).is_empty());
    h.service.paused = false;
    c.service_checks = Some(false);
    assert!(engine.sample_udp(&c.paths(), &h).is_empty());
    let st = stats([Some(8.), None, Some(12.)].into_iter());
    assert_eq!((st.samples, st.ms), (3, Some(10.)));
    assert!((st.loss - 100. / 3.).abs() < 1e-8);
}
#[test]
fn cpu_hotplug_never_shifts_load_between_ids() {
    let a = cpu_times("cpu  1 1 1 1 1\ncpu0 2 0 0 0 0\ncpu2 20 0 0 20 0\ncpu7 4 0 0 12 0\n");
    let b = cpu_times("cpu  1 1 1 1 1\ncpu2 22 0 0 28 0\ncpu4 9 2 7 3 0\ncpu7 14 0 0 12 0\n");
    assert_eq!(cpu_loads(&a, &b), (vec![2, 7], vec![20., 100.]));
    assert_eq!(cpu_loads(&b, &b), (vec![], vec![]));
    assert_eq!(cpu_loads(&b, &a), (vec![], vec![]));
    assert!(cpu_times("cpu  1 2 3 4 5\ncpu1 4 err 2 2 2 2\ncpu3 4 2").is_empty());
}
#[test]
fn ratios() {
    assert_eq!(ratio(100., 100.), 50);
    assert_eq!(ratio(100., 150.), 20);
    assert_eq!(ratio(150., 100.), 80);
    assert_eq!(weights(3, 2, Some((0, 20))), [20, 0, 80]);
}
#[test]
fn windows() {
    let q = VecDeque::from([(1, vec![None]), (9, vec![Some(20.)])]);
    assert_eq!(summarize(&q, 0, 0).loss, 50.);
    assert_eq!(summarize(&q, 0, 5).loss, 0.);
}
