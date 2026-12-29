use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::time::Duration;

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Rates {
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
    last: Option<(Duration, [u64; 2])>,
    samples: VecDeque<(Duration, [f64; 2])>,
}

impl Meter {
    pub fn observe(&mut self, t: Duration, counts: Option<[u64; 2]>) -> Rates {
        let Some(counts) = counts else {
            *self = Self::default();
            return Rates::default();
        };
        let reset = self.last.is_some_and(|(prev, old)| {
            t < prev
                || t.saturating_sub(prev) > Duration::from_secs(75)
                || counts[0] < old[0]
                || counts[1] < old[1]
        });
        if reset {
            *self = Self::default()
        }
        self.last = Some((t, counts));
        let (at, old) = *self.base.get_or_insert((t, counts));
        let elapsed = t - at;
        if elapsed >= Duration::from_secs(10) {
            let rate = [0, 1].map(|i| (counts[i] - old[i]) as f64 * 8e-6 / elapsed.as_secs_f64());
            self.samples.push_back((t, rate));
            self.base = self.last;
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
    fn sec(t: u64) -> Duration {
        Duration::from_secs(t)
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
