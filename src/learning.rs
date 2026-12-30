use crate::{
    config::Config,
    health::{now, Health},
    network::save,
    telemetry::number,
};
use serde::{Deserialize, Serialize};
#[derive(Default, Serialize, Deserialize)]
pub struct History {
    endpoints: Vec<String>,
    hours: Vec<[Option<f64>; 24]>,
    #[serde(skip)]
    saved: u64,
    #[serde(skip)]
    rx: [u64; 9],
    #[serde(skip)]
    misses: [u32; 9],
    #[serde(skip)]
    slow: [u32; 9],
}
impl History {
    pub fn update(&mut self, c: &Config, paths: &[Config], r: &[Option<f64>], h: &mut Health) {
        let file = crate::file(c, "hours");
        if self.hours.is_empty() {
            let endpoints = paths
                .iter()
                .map(|p| format!("{}-{}-{:?}-{:?}", p.local, p.remote, p.fou_port, p.key))
                .collect::<Vec<_>>();
            let old: Self = std::fs::read(&file)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default();
            self.hours = if old.endpoints == endpoints && old.hours.len() == paths.len() {
                old.hours
            } else {
                vec![[None; 24]; paths.len()]
            };
            self.endpoints = endpoints;
        }
        let hour = (now() / 3600 % 24) as usize;
        let previous = std::mem::take(&mut h.warnings);
        h.hourly_ms.clear();
        for (i, p) in paths.iter().enumerate() {
            let rx = number(&format!("/sys/class/net/{}/statistics/rx_packets", p.name))
                .unwrap_or_default();
            let avg = &mut self.hours[i][hour];
            h.hourly_ms.push(*avg);
            if h.path_errors.get(i).is_some_and(Option::is_some) {
                // Skipped probes provide no evidence about packet delivery.
                self.misses[i] = 0;
                self.slow[i] = 0;
            } else if r[i].is_none() && h.outage().is_some_and(|p| p.success(i)) {
                self.slow[i] = 0;
                h.warnings.push(format!(
                    "{} {}_reachable_without_echo",
                    p.name,
                    if h.outage_udp.is_some() { "udp" } else { "tcp" }
                ));
            } else if let Some(ms) = r[i] {
                self.misses[i] = 0;
                let base = avg.unwrap_or(ms);
                self.slow[i] = if ms > base * 1.35 + 10. {
                    self.slow[i].saturating_add(1)
                } else {
                    0
                };
                if self.slow[i] >= 3 {
                    h.warnings.push(format!("{} rising_latency", p.name))
                }
                *avg = Some(base * 0.98 + ms * 0.02);
            } else {
                self.misses[i] = self.misses[i].saturating_add(1);
                if self.misses[i] >= 2 {
                    h.warnings.push(format!(
                        "{} {}",
                        p.name,
                        if rx > self.rx[i] {
                            "possible_one_way_or_filtered_echo"
                        } else {
                            "no_return_traffic"
                        }
                    ));
                }
            }
            self.rx[i] = rx;
        }
        if previous != h.warnings {
            crate::event("path_diagnostics", &h.warnings.join(", "))
        }
        if now().saturating_sub(self.saved) >= 300 {
            if let Err(e) = save(&file, self) {
                crate::event("history_error", &e.to_string())
            }
            self.saved = now();
        }
    }
}
