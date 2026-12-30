use crate::{
    config::Config,
    network::{adjust_mtu, probe, state, underlay, MtuUpdate},
};
use anyhow::{Context, Result};
use serde_json::Value;
use std::{
    path::Path,
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const PERIOD: Duration = Duration::from_secs(30);
const RETRY: Duration = Duration::from_secs(3);
const MAX_AGE: Duration = Duration::from_secs(15);

#[derive(Default)]
pub struct Discovery {
    next: Option<Instant>,
    failed: Option<Value>,
    search: Option<Search>,
}

// The worker only sends DF pings. Dropping this handle invalidates its weak
// token on an outage, reload or shutdown. Only the daemon can change a link.
struct Search {
    snapshot: Value,
    ceiling: u32,
    started: Instant,
    _token: Arc<()>,
    job: JoinHandle<Option<u32>>,
}

impl Discovery {
    pub fn searching(&self) -> bool {
        self.search.is_some()
    }
    pub fn urgent(&self) -> bool {
        self.searching() || self.failed.is_some()
    }
    pub fn due(&mut self, reachable: bool) -> bool {
        if !reachable {
            self.failed = None;
            self.search = None;
            return false;
        }
        if let Some(search) = &self.search {
            return search.job.is_finished() || search.started.elapsed() > MAX_AGE;
        }
        self.next.is_none_or(|t| t <= Instant::now())
    }
    pub fn check(&mut self, c: &Config, path: &Path) -> Result<()> {
        self.next = Some(Instant::now() + PERIOD);
        let pending = self.search.take();
        let failed = self.failed.take();
        if let Some(search) = pending {
            if search.started.elapsed() > MAX_AGE || !search.job.is_finished() {
                return Ok(());
            }
            if let Some(size) = search.job.join().ok().flatten() {
                adjust_mtu(
                    c,
                    path,
                    size,
                    MtuUpdate::Learn(&search.snapshot, search.ceiling),
                )?;
            }
            return Ok(());
        }
        let s = state(path)?.context("missing tunnel record")?;
        let ceiling = c.effective_mtu(underlay(c)?.1)?;
        if s.cfg != *c || c.mtu.is_some() || s.mtu > ceiling {
            return Ok(());
        }
        // A temporary increase and its rollback must stay in the same writer.
        if s.mtu < ceiling
            && s.learned_at > 0
            && crate::health::now().saturating_sub(s.learned_at) >= 300
        {
            adjust_mtu(c, path, ceiling, MtuUpdate::Retry)?;
            if (0..2).any(|_| probe(c, Some(ceiling - 28)).is_err()) {
                adjust_mtu(c, path, s.mtu, MtuUpdate::Rollback)?;
            }
            return Ok(());
        }
        if s.mtu <= 576 || probe(c, Some(s.mtu - 28)).is_ok() || probe(c, None).is_err() {
            return Ok(());
        }
        if failed.as_ref() != Some(&s.snapshot) {
            self.failed = Some(s.snapshot);
            self.next = Some(Instant::now() + RETRY);
            return Ok(());
        }
        let token = Arc::new(());
        let alive = Arc::downgrade(&token);
        let started = Instant::now();
        let config = c.clone();
        let mtu = s.mtu;
        let job = thread::Builder::new()
            .name("mtu-search".into())
            .spawn(move || {
                discover(mtu, |size| {
                    if alive.strong_count() == 0 || started.elapsed() > MAX_AGE {
                        return None;
                    }
                    Some(probe(&config, Some(size - 28)).is_ok())
                })
            })?;
        self.search = Some(Search {
            snapshot: s.snapshot,
            ceiling,
            started,
            _token: token,
            job,
        });
        Ok(())
    }
}

// Search multiples of eight in [576, current). None cancels the entire search.
// A candidate needs two successes and the original size must still fail.
fn discover(current: u32, mut test: impl FnMut(u32) -> Option<bool>) -> Option<u32> {
    let mut lo = 576 / 8;
    let mut hi = current.div_ceil(8);
    let mut best = None;
    while lo < hi {
        let middle = lo + (hi - lo) / 2;
        if test(middle * 8)? {
            best = Some(middle * 8);
            lo = middle + 1;
        } else {
            hi = middle;
        }
    }
    let size = best?;
    if test(current)? || !test(size)? {
        return None;
    }
    Some(size)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_search() {
        for current in [576, 577, 1024, 1412, 1476, 9000, 65511] {
            for limit in 575..current {
                let mut count = 0;
                let found = discover(current, |n| {
                    count += 1;
                    assert!((576..=current).contains(&n));
                    Some(n <= limit)
                });
                assert_eq!(found, (limit >= 576).then_some(limit / 8 * 8));
                assert!(count <= 15);
            }
        }
    }
    #[test]
    fn recovery_cancellation_and_unconfirmed_size() {
        assert_eq!(discover(1476, |n| Some(n <= 1199 || n == 1476)), None);
        assert_eq!(
            discover(1476, |n| if n == 1476 { None } else { Some(n <= 1199) }),
            None
        );
        let mut hits = 0;
        assert_eq!(
            discover(1476, |n| {
                if n == 1192 {
                    hits += 1;
                }
                Some(n <= 1199 && hits < 2)
            }),
            None
        );
        assert_eq!(hits, 2);
    }
}
