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
impl Health {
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
            if self.consecutive >= threshold {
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
    fn bounded() {
        assert!(backoff(100, 999) < 300)
    }
}
