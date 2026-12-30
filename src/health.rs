use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
#[derive(Serialize, Deserialize, Default, Debug)]
#[serde(default)]
pub struct Health {
    pub started: u64,
    pub quality: Vec<crate::quality::Quality>,
    pub active: usize,
    pub adaptive: crate::adaptive::Report,
    pub path_errors: Vec<Option<String>>,
    pub service_paths: Vec<Option<bool>>,
    pub warnings: Vec<String>,
    pub hourly_ms: Vec<Option<f64>>,
    pub cadence_seconds: u64,
    pub last_switch: u64,
    pub switch_reason: String,
    pub switches: u64,
    pub service: crate::telemetry::Service,
    pub outage_tcp: Option<crate::telemetry::OutageCheck>,
    pub outage_udp: Option<crate::telemetry::OutageCheck>,
    pub profile: crate::telemetry::Profile,
    pub audits: u64,
    pub netlink: bool,
    pub mtu: Vec<Option<u64>>,
    pub mtu_searching: Vec<bool>,
    pub using_backup: bool,
    pub primary_rtt: Option<f64>,
    pub backup_rtt: Option<f64>,
    pub backup_error: Option<String>,
    pub checked: u64,
    pub attempts: u64,
    pub lost: u64,
    pub consecutive: u32,
    pub latency_ms: Option<f64>,
    pub last_success: u64,
    pub recoveries: u64,
    pub last_recovery: u64,
    pub state: String,
    pub error: Option<String>,
}
fn path_label(i: usize) -> String {
    match i {
        0 => "primary".to_owned(),
        1 => "backup".to_owned(),
        _ => format!("backup{i}"),
    }
}

pub fn link_metrics(i: usize, link: Option<&serde_json::Value>) -> String {
    let label = path_label(i);
    let mut s = format!(
        "grectl_path_present{{path=\"{label}\"}} {}\n",
        u8::from(link.is_some())
    );
    if let Some(link) = link {
        for direction in ["rx", "tx"] {
            for key in ["bytes", "packets", "errors", "dropped"] {
                if let Some(v) = link["stats64"][direction][key].as_u64() {
                    if i == 0 {
                        s.push_str(&format!("grectl_{direction}_{key}_total {v}\n"));
                    }
                    s.push_str(&format!("grectl_path_{key}_total{{path=\"{label}\",direction=\"{direction}\"}} {v}\n"));
                }
            }
        }
    }
    s
}
impl Health {
    pub fn outage(&self) -> Option<&crate::telemetry::OutageCheck> {
        self.outage_udp.as_ref().or(self.outage_tcp.as_ref())
    }
    pub fn clear_outage(&mut self) {
        self.outage_tcp = None;
        self.outage_udp = None;
    }
    pub fn observe(&mut self, ms: Option<f64>, threshold: u32) {
        self.checked = now();
        self.attempts += 1;
        self.latency_ms = ms;
        self.state = if ms.is_some() {
            self.consecutive = 0;
            self.last_success = self.checked;
            "healthy"
        } else {
            self.lost += 1;
            self.consecutive = self.consecutive.saturating_add(1);
            if self
                .outage_udp
                .as_ref()
                .is_some_and(|p| p.success(self.active))
            {
                "udp_reachable"
            } else if self
                .outage_tcp
                .as_ref()
                .is_some_and(|p| p.success(self.active))
            {
                "tcp_reachable"
            } else if self.consecutive >= threshold {
                "unreachable"
            } else {
                "suspect"
            }
        }
        .into();
    }
    pub fn metrics(&self) -> String {
        let mut s = String::new();
        for (k, v) in [
            ("probe_success", u64::from(self.state == "healthy")),
            ("using_backup", u64::from(self.using_backup)),
            (
                "tcp_reachable_without_echo",
                u64::from(self.state == "tcp_reachable"),
            ),
            (
                "udp_reachable_without_echo",
                u64::from(self.state == "udp_reachable"),
            ),
            ("probes_total", self.attempts),
            ("lost_total", self.lost),
            ("recoveries_total", self.recoveries),
            ("last_recovery_seconds", self.last_recovery),
            ("last_success_seconds", self.last_success),
            ("last_check_seconds", self.checked),
            ("started_seconds", self.started),
        ] {
            s.push_str(&format!("grectl_{k} {v}\n"));
        }
        s.push_str(&format!(
            "grectl_capacity_weighting_available {}\n",
            u8::from(crate::capacity::usable(&self.adaptive))
        ));
        for (i, searching) in self.mtu_searching.iter().enumerate() {
            s.push_str(&format!(
                "grectl_path_mtu_searching{{path=\"{}\"}} {}\n",
                path_label(i),
                u8::from(*searching)
            ));
        }
        for (i, err) in self.path_errors.iter().enumerate() {
            s.push_str(&format!(
                "grectl_path_blocked{{path=\"{}\"}} {}\n",
                path_label(i),
                u8::from(err.is_some())
            ));
        }
        for (i, q) in self.quality.iter().enumerate() {
            if q.samples == 0 {
                continue;
            }
            let label = path_label(i);
            if let Some(v) = self.adaptive.pacing.get(i) {
                if let Some(rate) = v.tx_limit_mbps {
                    s.push_str(&format!(
                        "grectl_fou_tx_limit_mbps{{path=\"{label}\"}} {rate}\n"
                    ));
                }
                if let Some(stable) = v.stable_mbps {
                    s.push_str(&format!("grectl_fou_stable_mbps{{path=\"{label}\"}} {stable}\ngrectl_fou_backlog_ms{{path=\"{label}\"}} {}\n",v.backlog_ms));
                }
            }
            if let Some(r) = self.adaptive.observed.get(i) {
                if let Some(index) = r.ifindex {
                    s.push_str(&format!(
                        "grectl_path_ifindex{{path=\"{label}\"}} {index}\n"
                    ));
                }
                if let Some(drops) = r.drop_delta {
                    for (direction, value) in ["rx", "tx"].into_iter().zip(drops) {
                        s.push_str(&format!("grectl_path_drops_last_interval{{path=\"{label}\",direction=\"{direction}\"}} {value}\n"));
                    }
                }
                for (name, values) in [("observed", r.latest_mbps), ("peak", r.peak_mbps)] {
                    if let Some(values) = values {
                        for (direction, value) in ["rx", "tx"].into_iter().zip(values) {
                            s.push_str(&format!("grectl_path_{name}_bits_per_second{{path=\"{label}\",direction=\"{direction}\"}} {}\n",value*1e6));
                        }
                    }
                }
            }
            for (key, value) in [
                (
                    "target_percent",
                    self.adaptive.weights.get(i).map(|p| *p as f64),
                ),
                (
                    "udp_echo_loss_percent",
                    self.adaptive
                        .udp
                        .get(i)
                        .filter(|v| v.samples > 0)
                        .map(|v| v.loss),
                ),
                ("loss_percent", Some(q.loss_pct)),
                ("jitter_ms", Some(q.jitter_ms)),
                ("rtt_ms", q.rtt_ms),
                ("mtu", self.mtu.get(i).copied().flatten().map(|m| m as f64)),
            ] {
                if let Some(v) = value {
                    s.push_str(&format!("grectl_path_{key}{{path=\"{label}\"}} {v}\n"));
                }
            }
        }
        s.push_str(&format!(
            "grectl_switches_total {}\ngrectl_audits_total {}\n",
            self.switches, self.audits
        ));
        if let Some(p) = self.profile.conntrack_pct {
            s.push_str(&format!("grectl_conntrack_percent {p}\n"))
        }
        let tcp = match &self.outage_tcp {
            Some(check) => check.paths.get(self.active).copied().flatten(),
            None => self.service.ok,
        };
        if let Some(v) = tcp {
            s.push_str(&format!("grectl_tcp_service_up {}\n", u8::from(v)))
        }
        if let Some(v) = self.latency_ms {
            s.push_str(&format!("grectl_rtt_ms {v}\n"))
        }
        s
    }
}
pub fn backoff(n: u32, jitter: u64) -> u64 {
    (4u64 << n.min(6)) + (jitter % 4)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn per_path_stats_keep_primary_series() {
        let v = serde_json::json!({"stats64":{"rx":{"bytes":17},"tx":{"dropped":3}}});
        assert!(link_metrics(0, Some(&v)).contains("grectl_rx_bytes_total 17\n"));
        let backup = link_metrics(1, Some(&v));
        assert!(backup.contains("grectl_path_dropped_total{path=\"backup\",direction=\"tx\"} 3\n"));
        assert!(!backup.contains("grectl_rx_bytes_total"));
        assert_eq!(
            link_metrics(2, None),
            "grectl_path_present{path=\"backup2\"} 0\n"
        );
    }
    #[test]
    fn measured_metrics() {
        let mut h = Health::default();
        h.quality.push(crate::quality::Quality {
            samples: 1,
            ..Default::default()
        });
        assert!(!h.metrics().contains("observed_bits_per_second"));
        h.adaptive.observed.push(crate::observed::Rates {
            ifindex: Some(44),
            drop_delta: Some([1, 2]),
            latest_mbps: Some([10., 2.]),
            peak_mbps: Some([20., 3.]),
            ..Default::default()
        });
        let metrics = h.metrics();
        assert!(metrics.contains("grectl_path_ifindex{path=\"primary\"} 44\n"));
        assert!(metrics
            .contains("grectl_path_drops_last_interval{path=\"primary\",direction=\"tx\"} 2\n"));
        assert!(metrics.contains(
            "grectl_path_observed_bits_per_second{path=\"primary\",direction=\"rx\"} 10000000\n"
        ));
        assert!(metrics.contains(
            "grectl_path_peak_bits_per_second{path=\"primary\",direction=\"tx\"} 3000000\n"
        ));
    }
    #[test]
    fn loss_is_not_repair() {
        let mut h = Health::default();
        for _ in 0..2 {
            h.observe(None, 3)
        }
        assert_eq!(h.state, "suspect");
        h.observe(None, 3);
        assert_eq!(h.state, "unreachable");
        assert_eq!(h.recoveries, 0);
        h.observe(Some(3.0), 3);
        assert_eq!(h.state, "healthy");
        assert_eq!(h.consecutive, 0)
    }
    #[test]
    fn fallback_does_not_forge_ping_success() {
        let mut h = Health {
            outage_tcp: Some(crate::telemetry::OutageCheck {
                paths: vec![Some(true)],
                ..Default::default()
            }),
            ..Default::default()
        };
        h.observe(None, 3);
        assert_eq!(h.state, "tcp_reachable");
        assert_eq!(
            (h.attempts, h.lost, h.last_success, h.latency_ms),
            (1, 1, 0, None)
        );
        assert!(h.metrics().contains("grectl_probe_success 0\n"));
        assert!(h
            .metrics()
            .contains("grectl_tcp_reachable_without_echo 1\n"));
    }
    #[test]
    fn bounded() {
        assert!(backoff(100, 999) < 300)
    }
}
