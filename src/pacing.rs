use crate::{
    command::run,
    config::Config,
    file,
    health::{now, Health},
    network::save,
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, time::Instant};

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub mode: String,
    pub tx_limit_mbps: Option<u32>,
    pub stable_mbps: Option<u32>,
    pub tx_mbps: Option<f64>,
    pub backlog_ms: f64,
    pub state: String,
}
#[derive(Serialize, Deserialize)]
struct Record {
    endpoint: Value,
    ifindex: u64,
    options: Value,
    rate: u32,
    stable: u32,
    updated: u64,
}
fn identity(c: &Config) -> Value {
    json!([c.local, c.remote, c.key, c.fou_port, c.fou_max_mbps])
}
fn index(c: &Config) -> Result<u64> {
    let base = format!("/sys/class/net/{}", c.name);
    ensure!(
        fs::read_to_string(format!("{base}/ifalias"))?.trim() == format!("grectl:{}", c.name),
        "alias changed"
    );
    Ok(fs::read_to_string(format!("{base}/ifindex"))?
        .trim()
        .parse()?)
}
fn queue(c: &Config) -> Result<Value> {
    let mut rows: Vec<Value> = serde_json::from_str(&run(
        "tc",
        &["-s", "-j", "qdisc", "show", "dev", &c.name],
        None,
    )?)?;
    ensure!(rows.len() == 1, "unexpected queue hierarchy");
    let row = rows.pop().unwrap();
    ensure!(
        row["kind"] == "tbf"
            && row["handle"] == "9a00:"
            && row["root"] == true
            && row["options"]["rate"].is_u64(),
        "external queue"
    );
    Ok(row)
}
fn load(c: &Config) -> Result<Record> {
    let rec: Record = serde_json::from_slice(&fs::read(file(c, "pace"))?)?;
    ensure!(
        rec.endpoint == identity(c)
            && (1..=c.fou_max_mbps.unwrap_or(0)).contains(&rec.rate)
            && (1..=c.fou_max_mbps.unwrap_or(0)).contains(&rec.stable),
        "different pacing configuration"
    );
    Ok(rec)
}
fn set(c: &Config, action: &str, rate: u32, mtu: u32, latency: u32) -> Result<Value> {
    // One full packet of burst allowance, including room for timer rounding.
    let burst = 1514.max(mtu + 50);
    run(
        "tc",
        &[
            "qdisc",
            action,
            "dev",
            &c.name,
            "root",
            "handle",
            "9a00:",
            "tbf",
            "rate",
            &format!("{rate}mbit"),
            "burst",
            &burst.to_string(),
            "latency",
            &format!("{latency}ms"),
        ],
        None,
    )?;
    let q = queue(c)?;
    ensure!(
        q["options"]["rate"] == u64::from(rate) * 125000,
        "kernel rate mismatch"
    );
    Ok(q["options"].clone())
}
pub fn create(c: &Config, mtu: u32) -> Result<()> {
    let max = c.fou_max_mbps.context("no adaptive ceiling")?;
    let rate = load(c)
        .ok()
        .filter(|r| (r.updated..=r.updated.saturating_add(86400)).contains(&now()))
        .map_or(40.min(max), |r| r.stable);
    let ifindex = index(c)?;
    let options = set(c, "add", rate, mtu, 100)?;
    save(
        &file(c, "pace"),
        &Record {
            endpoint: identity(c),
            ifindex,
            options,
            rate,
            stable: rate,
            updated: now(),
        },
    )
}

#[derive(Default)]
pub struct Controller {
    previous: Option<(u64, Instant, u64, u64)>,
    busy: u8,
    bad: u8,
    cooldown: u64,
    floor_ms: f64,
    last_change: u64,
}
struct Input {
    time: u64,
    utilization: f64,
    pressure: bool,
    severe: bool,
    max: u32,
}
impl Controller {
    fn decide(&mut self, rec: &mut Record, x: Input) -> &'static str {
        let trial = rec.rate > rec.stable;
        let loaded = x.utilization >= 0.68;
        let changed_recently = x.time.saturating_sub(self.last_change) < 3;
        self.busy = if loaded && !x.pressure {
            self.busy.saturating_add(1)
        } else {
            0
        };
        self.bad = if x.pressure && (trial || x.utilization > 0.15) {
            self.bad.saturating_add(1)
        } else {
            0
        };
        if changed_recently {
            return "settling";
        }
        if (trial && (x.utilization < 0.42 || x.severe)) || self.bad >= 2 || (x.severe && loaded) {
            rec.rate = if trial {
                rec.stable
            } else {
                (rec.rate * 4 / 5).max(x.max.min(5))
            };
            rec.stable = rec.rate;
            self.busy = 0;
            self.bad = 0;
            self.cooldown = x.time + 45;
            self.last_change = x.time;
            return "backoff";
        }
        if self.busy >= 2 {
            self.busy = 0;
            if trial {
                rec.stable = rec.rate;
                return "confirmed";
            }
            if x.time >= self.cooldown && rec.rate < x.max {
                rec.rate = (rec.rate + rec.rate.div_ceil(4)).min(x.max);
                self.last_change = x.time;
                return "probing";
            }
        }
        if x.pressure {
            "pressure"
        } else if x.time < self.cooldown {
            "cooldown"
        } else if trial {
            "probing"
        } else if loaded {
            "loaded"
        } else {
            "idle"
        }
    }
    fn sample(&mut self, c: &Config, rtt: Option<f64>, retry: bool, mtu: u32) -> Result<Status> {
        let mut rec = load(c)?;
        let idx = index(c)?;
        let q = queue(c)?;
        ensure!(
            rec.ifindex == idx && q["options"] == rec.options,
            "manual queue change"
        );
        let bytes = q["bytes"].as_u64().context("missing tc counters")?;
        let drops = q["drops"].as_u64().context("missing drop counters")?;
        let clock = Instant::now();
        let mut status = Status {
            mode: "adaptive".into(),
            tx_limit_mbps: Some(rec.rate),
            stable_mbps: Some(rec.stable),
            state: "warming".into(),
            ..Default::default()
        };
        let Some((old, at, last, lost)) = self.previous.replace((idx, clock, bytes, drops)) else {
            return Ok(status);
        };
        let dt = (clock - at).as_secs_f64();
        if old != idx || bytes < last || drops < lost || !(0.5..=75.).contains(&dt) {
            *self = Self::default();
            return Ok(status);
        }
        let tx = (bytes - last) as f64 * 8e-6 / dt;
        let backlog = q["backlog"].as_u64().unwrap_or_default() as f64 * 0.008 / rec.rate as f64;
        status.tx_mbps = Some(tx);
        status.backlog_ms = backlog;
        if let Some(ms) = rtt {
            self.floor_ms = if self.floor_ms == 0. {
                ms
            } else {
                ms.min(self.floor_ms * 1.005)
            }
        }
        let inflation = rtt.is_some_and(|t| t > self.floor_ms * 1.4 + 12.);
        let loss = drops - lost;
        let ratio = loss as f64 * 1400. / (bytes - last).max(1) as f64;
        let t = now();
        let old_rates = (rec.rate, rec.stable);
        let x = Input {
            time: t,
            utilization: tx / rec.rate as f64,
            pressure: rtt.is_none()
                || inflation
                || ratio > 0.025
                || backlog > 75.
                || (retry && backlog > 35.),
            severe: ratio > 0.12 || (retry && (inflation || rtt.is_none())),
            max: c.fou_max_mbps.unwrap(),
        };
        status.state = self.decide(&mut rec, x).into();
        if old_rates.0 != rec.rate {
            ensure!(
                index(c)? == idx && queue(c)?["options"] == rec.options,
                "external queue change"
            );
            let latency = (self.floor_ms * 0.75).clamp(35., 100.) as u32;
            rec.options = set(c, "change", rec.rate, mtu, latency)?;
        }
        if old_rates != (rec.rate, rec.stable) {
            rec.updated = t;
            save(&file(c, "pace"), &rec)?;
        }
        status.tx_limit_mbps = Some(rec.rate);
        status.stable_mbps = Some(rec.stable);
        Ok(status)
    }
}
pub fn tick(
    controllers: &mut [Controller],
    paths: &[Config],
    h: &mut Health,
    results: &[Option<f64>],
) {
    let k = &h.adaptive.kernel;
    let retry = k
        .get("OutSegs")
        .is_some_and(|&n| n > 100 && k.get("RetransSegs").copied().unwrap_or(0) > n / 20);
    h.adaptive.pacing.clear();
    for (i, c) in paths.iter().enumerate() {
        let status = if c.fou_max_mbps.is_some() {
            let mtu = h.mtu.get(i).copied().flatten().unwrap_or(1500) as u32;
            let sample = if h.path_errors.get(i).is_some_and(Option::is_some) {
                Err(anyhow::anyhow!("path conflict"))
            } else {
                controllers[i].sample(c, results[i], retry, mtu)
            };
            sample.unwrap_or_else(|e| {
                h.profile.alerts.push(format!("pacing_paused_path_{i}"));
                Status {
                    mode: "adaptive".into(),
                    state: format!("paused: {e}"),
                    ..Default::default()
                }
            })
        } else {
            Status {
                mode: if c.fou_port.is_none() {
                    "gre"
                } else if c.fou_rate_mbps.is_some() {
                    "fixed"
                } else {
                    "unshaped"
                }
                .into(),
                tx_limit_mbps: c.fou_rate_mbps,
                ..Default::default()
            }
        };
        h.adaptive.pacing.push(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn record() -> Record {
        Record {
            endpoint: Value::Null,
            ifindex: 1,
            options: Value::Null,
            rate: 40,
            stable: 40,
            updated: 0,
        }
    }
    fn traffic(time: u64, u: f64) -> Input {
        Input {
            time,
            utilization: u,
            pressure: false,
            severe: false,
            max: 60,
        }
    }
    #[test]
    fn loaded_trial_and_collapse() {
        let mut c = Controller::default();
        let mut r = record();
        c.decide(&mut r, traffic(10, 0.9));
        assert_eq!(c.decide(&mut r, traffic(15, 0.9)), "probing");
        assert_eq!(r.rate, 50);
        assert_eq!(c.decide(&mut r, traffic(20, 0.1)), "backoff");
        assert_eq!(r.rate, 40);
        for t in (25..60).step_by(5) {
            c.decide(&mut r, traffic(t, 0.99));
        }
        assert_eq!(r.rate, 40);
        for t in (65..130).step_by(5) {
            c.decide(&mut r, traffic(t, 0.99));
        }
        assert_eq!((r.rate, r.stable), (60, 60));
    }
    #[test]
    fn idle_and_pressure() {
        let mut c = Controller::default();
        let mut r = record();
        for t in 1..100 {
            c.decide(&mut r, traffic(t, 0.01));
        }
        assert_eq!(r.rate, 40);
        for t in [110, 115] {
            c.decide(
                &mut r,
                Input {
                    pressure: true,
                    ..traffic(t, 0.8)
                },
            );
        }
        assert_eq!(r.rate, 32);
    }
}
