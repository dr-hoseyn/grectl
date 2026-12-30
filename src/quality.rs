use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct Quality {
    pub samples: usize,
    pub loss_pct: f64,
    pub rtt_ms: Option<f64>,
    pub jitter_ms: f64,
    pub cost: Option<f64>,
}
#[derive(Default)]
pub struct Window(VecDeque<Option<f64>>);
impl Window {
    pub fn record(&mut self, rtt: Option<f64>) -> Quality {
        if self.0.len() == 12 {
            self.0.pop_front();
        }
        self.0.push_back(rtt);
        let n = self.0.len();
        let ok: Vec<_> = self.0.iter().flatten().copied().collect();
        let mean = (!ok.is_empty()).then(|| ok.iter().sum::<f64>() / ok.len() as f64);
        let loss = 100. * (n - ok.len()) as f64 / n as f64;
        let jitter = ok.windows(2).map(|p| (p[1] - p[0]).abs()).sum::<f64>()
            / ok.len().saturating_sub(1).max(1) as f64;
        Quality {
            samples: n,
            loss_pct: loss,
            rtt_ms: mean,
            jitter_ms: jitter,
            cost: mean.map(|ms| ms + 2. * jitter + 5. * loss),
        }
    }
}
#[derive(Default)]
pub struct Selector {
    candidate: Option<usize>,
    misses: u32,
    wins: u32,
    hold_until: u64,
}
impl Selector {
    pub fn choose(
        &mut self,
        i: usize,
        r: &[Option<f64>],
        h: &crate::health::Health,
        threshold: u32,
        now: u64,
    ) -> Option<(usize, &'static str)> {
        self.misses = if r[i].is_none() {
            self.misses.saturating_add(1)
        } else {
            0
        };
        let proof = h
            .outage()
            .filter(|p| p.active == i && now.saturating_sub(p.checked) <= 3);
        if r[i].is_none() {
            self.wins = 0;
            self.candidate = None;
            if self.misses < threshold {
                return None;
            }
            if let Some(p) = proof {
                if p.success(i) {
                    self.hold_until = self.hold_until.max(now + 30);
                    return None;
                }
                if r.iter().all(Option::is_none) {
                    return p
                        .confirmed
                        .iter()
                        .copied()
                        .find(|&j| j != i && j < r.len() && p.success(j))
                        .map(|j| {
                            (
                                j,
                                if h.outage_udp.is_some() {
                                    "udp_outage"
                                } else {
                                    "tcp_outage"
                                },
                            )
                        });
                }
            }
        }
        let svc = |k: usize| {
            if let Some(p) = proof {
                return p.paths.get(k).copied().flatten();
            }
            if now.saturating_sub(h.service.checked) <= 25 && !h.service.paused {
                h.service_paths.get(k).copied().flatten()
            } else {
                None
            }
        };
        let cost = |k: usize| {
            let q = &h.quality[k];
            // A single missed echo can remain in the window for twelve
            // decisions. Keep it visible but limit its influence on routing.
            let isolated = (q.loss_pct * q.samples as f64 - 100.).abs() < 0.01;
            let v = q.cost.unwrap_or(1e6) - if isolated { 4.5 * q.loss_pct } else { 0. };
            let learned = h.hourly_ms.get(k).copied().flatten().unwrap_or(v);
            let udp = h
                .adaptive
                .udp
                .get(k)
                .filter(|u| u.samples >= 6)
                .map_or(0., |u| u.loss * 2.);
            let congestion = if h.adaptive.congested.get(k) == Some(&true) {
                25.
            } else {
                0.
            };
            crate::capacity::cost(h, k, v + (learned - v).clamp(-25., 25.) * 0.1) + udp + congestion
        };
        let j = (0..r.len())
            .filter(|&j| j != i && r[j].is_some())
            .min_by(|&a, &b| {
                (svc(a) == Some(false))
                    .cmp(&(svc(b) == Some(false)))
                    .then_with(|| cost(a).total_cmp(&cost(b)))
            });

        let Some(mut j) = j else {
            self.wins = 0;
            self.candidate = None;
            return None;
        };
        if i != 0
            && r[0].is_some()
            && svc(0) != Some(false)
            && cost(0) <= cost(j) * 1.05 + 2.
            && h.quality[0].loss_pct <= h.quality[j].loss_pct
        {
            j = 0;
        }
        if self.candidate != Some(j) {
            self.wins = 0;
            self.candidate = Some(j);
        }
        if self.misses >= threshold {
            return Some((j, "outage"));
        }
        let a = cost(i);
        let b = cost(j);
        let service = h.service.confirmed && svc(i) == Some(false) && svc(j) == Some(true);
        let better = b + 15. < a && b < a * 0.75;
        let home = j == 0 && b <= a * 1.05 + 2.;
        let enough = h.quality[i].samples >= 8 && h.quality[j].samples >= 8;
        let gain = service || ((better || home) && h.quality[j].loss_pct <= h.quality[i].loss_pct);
        if now >= self.hold_until
            && enough
            && gain
            && !(svc(j) == Some(false) && svc(i) != Some(false))
        {
            self.wins = self.wins.saturating_add(1)
        } else {
            self.wins = 0
        }
        (self.wins >= 3).then_some((
            j,
            if service {
                "service"
            } else if better {
                "quality"
            } else {
                "primary_recovered"
            },
        ))
    }
    #[cfg(test)]
    fn decision(
        &mut self,
        active: bool,
        r: [Option<f64>; 2],
        q: &[Quality; 2],
        threshold: u32,
        now: u64,
    ) -> Option<&'static str> {
        let h = crate::health::Health {
            quality: q.to_vec(),
            ..Default::default()
        };
        self.choose(active as usize, &r, &h, threshold, now)
            .map(|p| p.1)
    }
    pub fn switched(&mut self, now: u64) {
        self.hold_until = now + 30;
        self.misses = 0;
        self.wins = 0
    }
}
pub fn cadence(base: u64, quality: &Quality, failed: bool) -> u64 {
    if failed || quality.loss_pct >= 8. || quality.jitter_ms >= 20. {
        return if failed { 1 } else { (base / 2).max(1) };
    }
    if quality.samples >= 12 && quality.loss_pct == 0. && quality.jitter_ms < 5. {
        return (base + 1).min(5).max(base);
    }
    base
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn healthy_service_wins() {
        let q = Quality {
            samples: 12,
            cost: Some(50.),
            ..Default::default()
        };
        let mut h = crate::health::Health {
            quality: vec![q; 3],
            service_paths: vec![Some(false), Some(false), Some(true)],
            ..Default::default()
        };
        let mut s = Selector::default();
        for _ in 0..6 {
            assert!(s.choose(0, &[Some(1.); 3], &h, 3, 0).is_none());
        }
        h.service.confirmed = true;
        for t in 0..2 {
            assert!(s.choose(0, &[Some(1.); 3], &h, 3, t).is_none());
        }
        assert_eq!(s.choose(0, &[Some(1.); 3], &h, 3, 2), Some((2, "service")));
        h.service_paths.clear();
        assert!(s.choose(0, &[Some(1.); 3], &h, 3, 3).is_none());
    }
    #[test]
    fn fresh_tcp_preserves_active_but_expired_evidence_cannot() {
        let mut h = crate::health::Health {
            quality: vec![Quality::default(); 2],
            outage_tcp: Some(crate::telemetry::OutageCheck {
                checked: 10,
                paths: vec![Some(true), Some(true)],
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut s = Selector::default();
        for t in 10..14 {
            assert_eq!(s.choose(0, &[None, Some(2.)], &h, 3, t), None);
        }
        assert_eq!(
            s.choose(0, &[None, Some(2.)], &h, 3, 14),
            Some((1, "outage"))
        );
        let p = h.outage_tcp.as_mut().unwrap();
        p.checked = 15;
        p.paths[0] = Some(false);
        assert_eq!(s.choose(0, &[None, None], &h, 3, 15), None);
        h.outage_tcp.as_mut().unwrap().confirmed = vec![1];
        assert_eq!(
            s.choose(0, &[None, None], &h, 3, 16),
            Some((1, "tcp_outage"))
        );
    }
    #[test]
    fn isolated_loss_does_not_move_traffic() {
        let mut a = Window::default();
        let mut b = Window::default();
        let mut selector = Selector::default();
        for n in 0..24 {
            let r = if n == 10 { None } else { Some(100.) };
            let q = [a.record(r), b.record(Some(98.))];
            assert!(selector.decision(false, [r, Some(98.)], &q, 3, n).is_none());
        }
    }
    #[test]
    fn window() {
        let mut w = Window::default();
        w.record(Some(10.));
        w.record(None);
        let q = w.record(Some(20.));
        assert_eq!(q.rtt_ms, Some(15.));
        assert_eq!(q.jitter_ms, 10.);
        assert_eq!(cadence(4, &q, false), 2);
        for _ in 0..12 {
            w.record(Some(3.));
        }
        let v = w.record(Some(3.));
        assert_eq!(v.loss_pct, 0.);
        assert_eq!(cadence(4, &v, false), 5)
    }
    #[test]
    fn needs_confirmation_and_hold() {
        let mut s = Selector::default();
        let mut q = [
            Quality {
                cost: Some(120.),
                samples: 12,
                ..Default::default()
            },
            Quality {
                cost: Some(30.),
                samples: 12,
                ..Default::default()
            },
        ];
        let ok = [Some(1.); 2];
        for _ in 0..2 {
            assert!(s.decision(false, ok, &q, 3, 1).is_none());
        }
        assert_eq!(s.decision(false, ok, &q, 3, 3), Some("quality"));
        s.switched(3);
        q.swap(0, 1);
        for t in 4..33 {
            assert!(s.decision(true, ok, &q, 3, t).is_none())
        }
        for t in 33..35 {
            assert!(s.decision(true, ok, &q, 3, t).is_none())
        }
        assert_eq!(s.decision(true, ok, &q, 3, 35), Some("quality"))
    }
    #[test]
    fn fail_closed() {
        let mut s = Selector::default();
        let q = Default::default();
        for t in 0..6 {
            assert!(s.decision(false, [None, None], &q, 3, t).is_none())
        }
        assert_eq!(
            s.decision(false, [None, Some(5.)], &q, 3, 6),
            Some("outage")
        );
        s.switched(6);
        assert!(s.decision(true, [Some(5.), None], &q, 3, 7).is_none());
        assert!(s.decision(true, [Some(5.), None], &q, 3, 8).is_none());
        assert_eq!(s.decision(true, [Some(5.), None], &q, 3, 9), Some("outage"))
    }
}
