use anyhow::{ensure, Context, Result};
use ipnet::Ipv4Net;
use serde::{Deserialize, Serialize};
use std::{fs, net::Ipv4Addr, path::Path};

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub name: String,
    pub local: Ipv4Addr,
    pub remote: Ipv4Addr,
    pub inner: Ipv4Addr,
    pub peer: Ipv4Addr,
    pub mtu: Option<u32>,
    pub key: Option<u32>,
    pub ttl: Option<u8>,
    pub tos: Option<u8>,
    #[serde(default)]
    pub routes: Vec<Ipv4Net>,
    #[serde(default)]
    pub forward: Vec<Rule>,
    #[serde(default)]
    pub management_ports: Vec<u16>,
    pub interval: Option<u64>,
    pub failures: Option<u32>,
}
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub protocol: String,
    pub ports: Vec<String>,
    pub targets: Option<Vec<String>>,
}
#[derive(Debug, PartialEq)]
pub struct Mapping {
    pub proto: String,
    pub start: u16,
    pub end: u16,
    pub dest: u16,
}
fn range(s: &str) -> Result<(u16, u16)> {
    let (a, b) = s.split_once('-').unwrap_or((s, s));
    let (a, b) = (a.parse()?, b.parse()?);
    ensure!(a > 0 && a <= b, "invalid port range {s}");
    Ok((a, b))
}
impl Config {
    pub fn read(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path).context("read configuration")?;
        let c: Self = toml::from_str(&raw)
            .map_err(|e| anyhow::anyhow!("invalid TOML near byte {:?}", e.span()))?;
        c.validate()?;
        Ok(c)
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.name.starts_with("gre")
                && (4..=15).contains(&self.name.len())
                && self.name != "gre0"
                && self
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "use gre followed by letters, digits or underscores, except gre0 (max 15)"
        );
        let ips = [self.local, self.remote, self.inner, self.peer];
        for (i, a) in ips.iter().enumerate() {
            ensure!(
                !ips[..i].contains(a)
                    && !a.is_loopback()
                    && a.octets()[0] > 0
                    && a.octets()[0] < 224,
                "need four distinct unicast IPv4 addresses"
            );
        }
        for r in &self.routes {
            ensure!(
                r.prefix_len() > 0 && r.addr() == r.network() && !ips.iter().any(|a| r.contains(a)),
                "unsafe route {r}"
            );
        }
        ensure!(
            (1..=60).contains(&self.interval.unwrap_or(4))
                && (2..=30).contains(&self.failures.unwrap_or(3)),
            "invalid probe settings"
        );
        if let Some(m) = self.mtu {
            ensure!((576..=65511).contains(&m), "invalid mtu")
        }
        self.mappings()?;
        Ok(())
    }
    pub fn effective_mtu(&self, underlay: u32) -> Result<u32> {
        let max = underlay
            .min(65535)
            .saturating_sub(if self.key.is_some() { 28 } else { 24 });
        let m = self.mtu.unwrap_or(max);
        ensure!(
            (576..=max).contains(&m),
            "mtu exceeds local path budget or underlay too small (max {max})"
        );
        Ok(m)
    }
    pub fn mappings(&self) -> Result<Vec<Mapping>> {
        let mut out = Vec::new();
        for f in &self.forward {
            ensure!(
                matches!(f.protocol.as_str(), "tcp" | "udp" | "both"),
                "expected tcp, udp or both"
            );
            let targets = f.targets.as_ref().unwrap_or(&f.ports);
            ensure!(
                !f.ports.is_empty() && f.ports.len() == targets.len(),
                "ports/targets length mismatch"
            );
            for (source, target) in f.ports.iter().zip(targets) {
                let (start, end) = range(source)?;
                let (dest, last) = range(target)?;
                ensure!(end - start == last - dest, "unequal ranges");
                for proto in ["tcp", "udp"] {
                    if f.protocol != "both" && f.protocol != proto {
                        continue;
                    }
                    ensure!(
                        proto != "tcp"
                            || !std::iter::once(&22)
                                .chain(&self.management_ports)
                                .any(|p| (start..=end).contains(p)),
                        "protected management port"
                    );
                    out.push(Mapping {
                        proto: proto.into(),
                        start,
                        end,
                        dest,
                    });
                }
            }
        }
        out.sort_by_key(|r| (r.proto.clone(), r.start));
        for w in out.windows(2) {
            ensure!(
                w[0].proto != w[1].proto || w[0].end < w[1].start,
                "overlapping port rules"
            )
        }
        Ok(out)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Config {
        toml::from_str(include_str!("../examples/iran.toml")).unwrap()
    }
    #[test]
    fn overhead() {
        let mut c = sample();
        assert_eq!(c.effective_mtu(1500).unwrap(), 1476);
        c.key = Some(7);
        assert_eq!(c.effective_mtu(1492).unwrap(), 1464);
        c.mtu = Some(1476);
        assert!(c.effective_mtu(1500).is_err());
    }
    #[test]
    fn invalid_ports() {
        for s in ["0", "-1", "1-0", "65536", "1-3-4", ""] {
            assert!(range(s).is_err())
        }
    }
    #[test]
    fn overlap() {
        let mut c = sample();
        c.forward.push(c.forward[0].clone());
        assert!(c.validate().is_err())
    }
    #[test]
    fn protected() {
        let mut c = sample();
        c.forward[0].ports = vec!["20-25".into()];
        c.forward[0].targets = None;
        assert!(c.validate().is_err())
    }
    #[test]
    fn route_guard() {
        let mut c = sample();
        c.routes.push("0.0.0.0/0".parse().unwrap());
        assert!(c.validate().is_err())
    }
    #[test]
    fn mismatched() {
        let mut c = sample();
        c.forward[0].targets = Some(vec!["80-81".into()]);
        assert!(c.validate().is_err())
    }
}
