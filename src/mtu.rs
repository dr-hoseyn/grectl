use crate::{
    config::Config,
    network::{adjust_mtu, probe, state, underlay},
};
use anyhow::{Context, Result};
use std::{path::Path, time::Instant};

#[derive(Default)]
pub struct Discovery {
    next: Option<Instant>,
    bad: u8,
}
impl Discovery {
    pub fn check(&mut self, c: &Config, path: &Path, reachable: bool) -> Result<()> {
        if c.mtu.is_some() || !reachable || self.next.is_some_and(|t| t > Instant::now()) {
            return Ok(());
        }
        self.next = Some(Instant::now() + std::time::Duration::from_secs(30));
        let s = state(path)?.context("missing tunnel record")?;
        let ceiling = c.effective_mtu(underlay(c)?.1)?;
        if s.mtu > ceiling {
            return Ok(());
        }
        // Retry the local ceiling after five minutes. A successful larger test
        // requires temporarily restoring the link MTU, never exceeding its budget.
        if s.mtu < ceiling
            && s.learned_at > 0
            && crate::health::now().saturating_sub(s.learned_at) >= 300
        {
            adjust_mtu(c, path, ceiling, false)?;
            if (0..2).any(|_| probe(c, Some(ceiling - 28)).is_err()) {
                adjust_mtu(c, path, s.mtu, true)?;
            }
            return Ok(());
        }
        if probe(c, Some(s.mtu - 28)).is_ok() {
            self.bad = 0;
            return Ok(());
        }
        if probe(c, None).is_err() {
            self.bad = 0;
            return Ok(());
        }
        self.bad += 1;
        self.next = Some(Instant::now() + std::time::Duration::from_secs(3));
        if self.bad < 2 {
            return Ok(());
        }
        self.bad = 0;
        self.next = Some(Instant::now() + std::time::Duration::from_secs(30));
        for size in candidates(s.mtu) {
            if (0..2).all(|_| probe(c, Some(size - 28)).is_ok()) {
                adjust_mtu(c, path, size, true)?;
                return Ok(());
            }
        }
        Ok(())
    }
}
fn candidates(mtu: u32) -> impl Iterator<Item = u32> {
    [1500, 1440, 1400, 1360, 1280, 1200, 1024, 768, 576]
        .into_iter()
        .filter(move |&n| n < mtu)
}
#[test]
fn bounded() {
    assert_eq!(candidates(1412).next(), Some(1400));
    assert_eq!(candidates(576).count(), 0)
}
