use crate::{
    config::Config,
    health::{now, Health},
};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr};

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Sample {
    local: IpAddr,
    remote: IpAddr,
    inner: Ipv4Addr,
    peer: Ipv4Addr,
    pub upload_retrans_pct: Option<f64>,
    pub direct: Option<[f64; 2]>,
    pub gre: Option<[f64; 2]>,
    pub bbr: Option<[f64; 2]>,
    pub cubic: Option<[f64; 2]>,
}
#[derive(Debug, Deserialize, PartialEq)]
struct Link {
    ifindex: u32,
    mtu: u64,
}

#[derive(Debug, Deserialize)]
struct Identity {
    boot: String,
    links: Vec<Link>,
}

impl Identity {
    fn matches(&self, boot: &str, links: &[Link]) -> bool {
        !boot.is_empty() && self.boot == boot && self.links == links
    }
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Survey {
    #[serde(default, skip_serializing)]
    identity: Option<Identity>,
    pub time: u64,
    pub paths: Vec<Sample>,
}
impl Survey {
    fn valid(&self, paths: &[Config], t: u64) -> bool {
        self.time <= t
            && t - self.time <= 25200
            && self.paths.len() == paths.len()
            && self.paths.iter().zip(paths).all(|(m, p)| {
                (m.local, m.remote, m.inner, m.peer) == (p.local, p.remote, p.inner, p.peer)
                    && [m.gre, m.direct, m.bbr, m.cubic]
                        .iter()
                        .flatten()
                        .flatten()
                        .all(|v| v.is_finite() && *v > 0. && *v < 100000.)
            })
    }
    fn current_links(&self, paths: &[Config]) -> Option<bool> {
        let identity = self.identity.as_ref()?;
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
        let links = paths
            .iter()
            .map(|p| {
                let path = format!("/sys/class/net/{}/ifindex", p.name);
                let ifindex = u32::try_from(crate::telemetry::number(&path)?).ok()?;
                let mtu = crate::telemetry::mtu(p)?;
                (u64::from(ifindex) == crate::telemetry::number(&path)?)
                    .then_some(Link { ifindex, mtu })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(identity.matches(boot.trim(), &links))
    }
    pub fn load(paths: &[Config]) -> Self {
        let c = &paths[0];
        if c.service_checks == Some(false) || c.forward.is_empty() {
            return Self::default();
        }
        std::fs::read(crate::file(c, "capacity"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Self>(&b).ok())
            .filter(|s| s.valid(paths, now()) && s.current_links(paths) == Some(true))
            .unwrap_or_default()
    }
    pub fn alerts(&self, i: usize) -> Vec<String> {
        let mut out = vec![];
        if let Some(p) = self.paths.get(i) {
            if let (Some(b), Some(c)) = (p.bbr, p.cubic) {
                if b[0] * b[1] < 0.64 * c[0] * c[1] {
                    out.push("bbr_sample_below_cubic".into())
                }
            }
            if p.upload_retrans_pct.is_some_and(|v| v > 5.) {
                out.push("upload_retransmissions".into())
            }
            if let Some(g) = p.gre {
                if g[0].max(g[1]) > 5. * g[0].min(g[1]) {
                    out.push("asymmetric_sample".into())
                }
                if let Some(d) = p.direct {
                    for (j, dir) in ["download", "upload"].iter().enumerate() {
                        if g[j] < 0.7 * d[j] {
                            out.push(format!("gre_below_direct_{dir}"))
                        }
                    }
                    if d[0].max(d[1]) > 5. * d[0].min(d[1]) {
                        out.push("direct_also_asymmetric".into())
                    }
                }
            }
        }
        out
    }
    pub fn rate(&self, i: usize) -> Option<f64> {
        let [down, up] = self.paths.get(i)?.gre?;
        Some((down * up).sqrt())
    }
}
// Require two completed windows that contradict a short sample. Treat
// repeated traffic as a lower bound, never as the link's true ceiling.
pub fn conflicts(s: &Survey, observed: &[crate::observed::Rates]) -> Vec<usize> {
    s.paths
        .iter()
        .zip(observed)
        .enumerate()
        .filter_map(|(i, (p, obs))| {
            let short = p.gre?;
            let proven = obs.repeated_mbps?;
            (obs.windows >= 3 && (0..2).any(|j| proven[j] > 1. && proven[j] > short[j] * 2.))
                .then_some(i)
        })
        .collect()
}
pub fn usable(report: &crate::adaptive::Report) -> bool {
    let s = &report.survey;
    !s.paths.is_empty()
        && s.paths.iter().all(|p| p.gre.is_some())
        && conflicts(s, &report.observed).is_empty()
}
// Lower cost wins. Compare capacity only when both sides have a recent sample.
pub fn cost(h: &Health, k: usize, base: f64) -> f64 {
    if !usable(&h.adaptive) {
        return base;
    }
    let s = &h.adaptive.survey;
    let Some(pair) = s.paths.get(k).and_then(|p| p.gre) else {
        return base;
    };
    let q = &h.quality[k];
    let best = |d: usize| {
        s.paths
            .iter()
            .enumerate()
            .filter(|(j, _)| {
                h.quality.get(*j).is_some_and(|q| q.loss_pct < 30.)
                    && h.service_paths.get(*j) != Some(&Some(false))
            })
            .filter_map(|(_, p)| p.gre.map(|rates| rates[d]))
            .fold(pair[d], f64::max)
    };
    let retry = s.paths[k].upload_retrans_pct.unwrap_or(0.).clamp(0., 100.);
    let signal = 30. * (1. - pair[0] / best(0))
        + 30. * (1. - pair[1] / best(1))
        + 15. * (q.loss_pct / 30.).min(1.)
        + 10. * (retry / 10.).min(1.)
        + 10. * (q.rtt_ms.unwrap_or(base) / 250.).min(1.)
        + 5. * (q.jitter_ms / 50.).min(1.);
    base * 0.35 + signal * 2.
}
pub fn split(s: &Survey, i: usize, j: usize, ca: f64, cb: f64) -> Option<u8> {
    let (a, b) = (s.rate(i)?, s.rate(j)?);
    let relative = (ca + 10.) / (cb + 10.);
    let odds = b / a * relative.clamp(0.5, 2.);
    Some(((20. * odds / (1. + odds)).round() as u8).clamp(2, 18) * 5)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn survey_identity_requires_same_boot_and_ordered_devices() {
        let link = |ifindex, mtu| Link { ifindex, mtu };
        let id = Identity {
            boot: "boot-a".into(),
            links: vec![link(10, 1476), link(11, 1456)],
        };
        assert!(id.matches("boot-a", &[link(10, 1476), link(11, 1456)]));
        assert!(!id.matches("boot-b", &id.links));
        assert!(!id.matches("boot-a", &[link(10, 1476), link(12, 1456)]));
        assert!(!id.matches("boot-a", &[link(10, 1400), link(11, 1456)]));
        assert!(!id.matches("boot-a", &[link(10, 1476)]));
        let survey = Survey {
            identity: Some(id),
            ..Default::default()
        };
        assert!(!serde_json::to_string(&survey).unwrap().contains("boot-a"));
        let legacy: Survey = serde_json::from_str(r#"{"time":1,"paths":[]}"#).unwrap();
        assert_eq!(legacy.current_links(&[]), None);
    }
    #[test]
    fn measured() {
        let mut s:Survey=serde_json::from_str(r#"{"time":100,"paths":[{"local":"192.0.2.1","remote":"192.0.2.2","inner":"10.1.1.1","peer":"10.1.1.2","gre":[800,800],"direct":[5000,900]}]}"#).unwrap();
        let mut b = s.paths[0].clone();
        b.gre = Some([200., 200.]);
        s.paths.push(b);
        assert_eq!(split(&s, 0, 1, 100., 100.), Some(20));
        assert!(split(&s, 0, 2, 100., 100.).is_none());
        assert!(s
            .alerts(0)
            .contains(&"gre_below_direct_download".to_string()));
        assert!(!s.valid(&[], 101));
        let mut h = Health::default();
        h.adaptive.survey = s;
        let rate = crate::observed::Rates {
            windows: 4,
            peak_mbps: Some([5000., 5000.]),
            repeated_mbps: Some([50., 210.]),
            ..Default::default()
        };
        h.adaptive.observed = vec![rate; 2];
        assert!(usable(&h.adaptive));
        h.adaptive.observed[1].repeated_mbps = Some([401., 30.]);
        assert_eq!(conflicts(&h.adaptive.survey, &h.adaptive.observed), vec![1]);
        assert_eq!(cost(&h, 0, 42.), 42.);
        h.adaptive.observed[1].windows = 2;
        assert!(usable(&h.adaptive));
        h.adaptive.survey.paths[1].gre = None;
        assert!(!usable(&h.adaptive));
    }
}
