use crate::events::LinkStats;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::time::Duration;

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Rates {
    pub ifindex: Option<u32>,
    pub drop_delta: Option<[u64; 2]>,
    pub latest_mbps: Option<[f64; 2]>,
    pub peak_mbps: Option<[f64; 2]>,
    pub repeated_mbps: Option<[f64; 2]>,
    pub windows: usize,
    pub interval_ms: u64,
}

#[derive(Default)]
pub struct Meter {
    interval_ms: u64,
    base: Option<(Duration, [u64; 2])>,
    last: Option<(Duration, LinkStats)>,
    samples: VecDeque<(Duration, [f64; 2])>,
}

impl Meter {
    pub fn sample(&mut self, t: Duration, current: Option<LinkStats>) -> Rates {
        let Some(link) = current else {
            *self = Self::default();
            return Rates::default();
        };
        let prior = self.last.filter(|(at, old)| {
            t > *at && t - *at <= Duration::from_secs(75) && link.follows(*old)
        });
        if prior.is_none() {
            *self = Self::default();
        }
        let counts = link.bytes;
        self.last = Some((t, link));
        let (at, old) = *self.base.get_or_insert((t, counts));
        let elapsed = t - at;
        if elapsed >= Duration::from_secs(10) {
            let rate = [0, 1].map(|i| (counts[i] - old[i]) as f64 * 8e-6 / elapsed.as_secs_f64());
            self.samples.push_back((t, rate));
            self.base = Some((t, counts));
            self.interval_ms = elapsed.as_millis() as u64;
        }
        while self
            .samples
            .front()
            .is_some_and(|(at, _)| t.saturating_sub(*at) > Duration::from_secs(900))
        {
            self.samples.pop_front();
        }
        let mut highest = [0_f64; 2];
        let mut second = [0_f64; 2];
        for (_, rate) in &self.samples {
            for i in 0..2 {
                second[i] = second[i].max(highest[i].min(rate[i]));
                highest[i] = highest[i].max(rate[i]);
            }
        }
        Rates {
            ifindex: Some(link.ifindex),
            drop_delta: prior.map(|(_, old)| [0, 1].map(|i| link.drops[i] - old.drops[i])),
            latest_mbps: self.samples.back().map(|x| x.1),
            peak_mbps: (!self.samples.is_empty()).then_some(highest),
            repeated_mbps: (self.samples.len() >= 2).then_some(second),
            windows: self.samples.len(),
            interval_ms: self.interval_ms,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    impl Meter {
        fn observe(&mut self, t: Duration, bytes: Option<[u64; 2]>) -> Rates {
            self.sample(
                t,
                bytes.map(|bytes| LinkStats {
                    ifindex: 1,
                    bytes,
                    drops: [0; 2],
                }),
            )
        }
    }
    fn sec(t: u64) -> Duration {
        Duration::from_secs(t)
    }
    #[test]
    fn replacement_with_larger_counters_resets_all_history() {
        let mut meter = Meter::default();
        let stats = |ifindex, count| {
            Some(LinkStats {
                ifindex,
                bytes: [count; 2],
                drops: [count, 0],
            })
        };
        meter.sample(sec(0), stats(1, 1));
        assert_eq!(meter.sample(sec(10), stats(1, 2)).windows, 1);
        let fresh = meter.sample(sec(20), stats(2, 100));
        assert_eq!(
            (fresh.ifindex, fresh.windows, fresh.drop_delta),
            (Some(2), 0, None)
        );
        let next = meter.sample(sec(30), stats(2, 107));
        assert_eq!(next.drop_delta, Some([7, 0]));
        assert_eq!(next.windows, 1);
        meter.sample(sec(35), None);
        assert!(meter.sample(sec(40), stats(2, 108)).drop_delta.is_none());
        assert!(meter.sample(sec(120), stats(2, 109)).drop_delta.is_none());
    }
    #[test]
    fn independent_paths_and_drop_resets() {
        let mut meters = [Meter::default(), Meter::default()];
        let stats = |drops| {
            Some(LinkStats {
                ifindex: 5,
                bytes: [100; 2],
                drops,
            })
        };
        meters[0].sample(sec(0), stats([500, 0]));
        meters[1].sample(sec(0), stats([0, 5]));
        assert_eq!(meters[0].sample(sec(10), stats([1, 0])).drop_delta, None);
        assert_eq!(
            meters[1].sample(sec(10), stats([0, 7])).drop_delta,
            Some([0, 2])
        );
    }
    #[test]
    fn rollover() {
        let mut m = Meter::default();
        assert_eq!(m.observe(sec(0), Some([1000, 0])).windows, 0);
        assert_eq!(m.observe(sec(9), Some([2000, 1])).windows, 0);
        let v = m.observe(sec(10), Some([1251000, 2500000]));
        assert_eq!(v.latest_mbps, Some([1., 2.]));
        assert_eq!(v.interval_ms, 10000);
        let v = m.observe(sec(20), Some([5001000, 2500000]));
        assert_eq!(v.latest_mbps, Some([3., 0.]));
        assert_eq!(v.peak_mbps, Some([3., 2.]));
        assert_eq!(v.repeated_mbps, Some([1., 0.]));
        assert_eq!(m.observe(sec(21), Some([1000, 3000000])).windows, 0);
        assert_eq!(m.observe(sec(22), None).peak_mbps, None);
    }
    #[test]
    fn expires() {
        let mut m = Meter::default();
        m.observe(sec(0), Some([0, 0]));
        for t in 1..=92 {
            m.observe(sec(t * 10), Some([1000000, 1]));
        }
        assert_eq!(
            m.observe(sec(921), Some([1000000, 1])).peak_mbps,
            Some([0., 0.])
        );
        assert_eq!(m.observe(sec(1010), Some([200000000, 1])).windows, 0);
        assert_eq!(m.observe(sec(920), Some([200000000, 1])).windows, 0);
    }
}
