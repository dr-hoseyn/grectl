use anyhow::{ensure, Context, Result};
use ipnet::Ipv4Net;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    net::{IpAddr, Ipv4Addr},
    path::Path,
};

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub name: String,
    pub local: IpAddr,
    pub remote: IpAddr,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fou_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fou_rate_mbps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fou_max_mbps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ingress_ipv4: Option<Ipv4Addr>,
    pub backup: Option<Backup>,
    #[serde(default)]
    pub backups: Vec<Backup>,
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
    pub service_checks: Option<bool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub balance: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub udp_echo_port: Option<u16>,
}
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Backup {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<u32>,
    pub local: IpAddr,
    pub remote: IpAddr,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fou_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fou_rate_mbps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fou_max_mbps: Option<u32>,
    pub inner: Ipv4Addr,
    pub peer: Ipv4Addr,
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
        ensure!(
            self.backups.is_empty() || self.backup.is_some(),
            "first backup required"
        );
        ensure!(self.backups.len() <= 7, "maximum eight backups");
        ensure!(
            self.backup.is_none() || self.name.len() <= 13,
            "leave two characters for backup device"
        );
        ensure!(
            self.local.is_ipv4() || self.forward.is_empty() || self.ingress_ipv4.is_some(),
            "IPv6 outer transport needs an IPv4 service ingress address"
        );
        let paths = self.paths();
        let mut ips = Vec::new();
        let mut ports = vec![];
        for (i, p) in paths.iter().enumerate() {
            ensure!(
                p.local.is_ipv4() == p.remote.is_ipv4() && p.local != p.remote,
                "invalid endpoint pair"
            );
            for addr in [p.local, p.remote] {
                ensure!(
                    !addr.is_loopback() && !addr.is_unspecified() && !addr.is_multicast(),
                    "invalid address"
                );
                if let IpAddr::V6(v) = addr {
                    ensure!(
                        !v.is_unicast_link_local() && v.to_ipv4_mapped().is_none(),
                        "routable IPv6 required"
                    );
                } else if let IpAddr::V4(v) = addr {
                    ensure!(
                        v.octets()[0] > 0
                            && v.octets()[0] < 224
                            && !self.routes.iter().any(|r| r.contains(&v))
                            && paths.iter().all(|q| q.inner != v && q.peer != v),
                        "invalid outer IPv4"
                    );
                }
            }
            ensure!(
                !paths[..i]
                    .iter()
                    .any(|q| (q.local, q.remote, q.key.unwrap_or(0))
                        == (p.local, p.remote, p.key.unwrap_or(0))),
                "duplicate path needs a distinct GRE key"
            );
            if let Some(limit) = p.fou_max_mbps {
                ensure!(p.fou_port.is_some() && p.fou_rate_mbps.is_none() && (1..=10000).contains(&limit), "adaptive FOU requires a FOU port and a ceiling of 1..10000 without a fixed rate");
            }
            if let Some(rate) = p.fou_rate_mbps {
                ensure!(
                    p.fou_port.is_some() && (1..=10000).contains(&rate),
                    "FOU pacing requires FOU and 1..10000 Mbit/s"
                );
            }
            if let Some(port) = p.fou_port {
                ensure!(
                    port > 0 && !ports.contains(&port),
                    "invalid or duplicate FOU port"
                );
                ports.push(port);
            }
            ips.extend([p.inner, p.peer]);
        }
        if let Some(ip) = self.ingress_ipv4 {
            ensure!(
                self.local.is_ipv6() && !self.forward.is_empty(),
                "ingress_ipv4 only applies to IPv6 ingress"
            );
            ips.push(ip);
        }
        for m in self.mappings()? {
            ensure!(
                m.proto != "udp" || !ports.iter().any(|port| (m.start..=m.end).contains(port)),
                "forwarded UDP range overlaps FOU"
            );
        }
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
        ensure!(self.udp_echo_port != Some(0), "invalid UDP echo port");
        Ok(())
    }
    pub fn ingress(&self) -> IpAddr {
        self.ingress_ipv4.map(IpAddr::V4).unwrap_or(self.local)
    }
    pub fn secondary(&self) -> Option<Self> {
        self.alternates().into_iter().next()
    }
    pub fn paths(&self) -> Vec<Self> {
        self.clone().into_paths()
    }
    pub fn into_paths(self) -> Vec<Self> {
        let backups = self.alternates();
        std::iter::once(self).chain(backups).collect()
    }
    pub fn alternates(&self) -> Vec<Self> {
        self.backup
            .iter()
            .chain(&self.backups)
            .enumerate()
            .map(|(i, b)| Self {
                name: if i == 0 {
                    format!("{}_b", self.name)
                } else {
                    format!("{}_{}", self.name, i + 1)
                },
                backups: vec![],
                local: b.local,
                remote: b.remote,
                inner: b.inner,
                peer: b.peer,
                backup: None,
                forward: vec![],
                routes: vec![],
                management_ports: self.management_ports.clone(),
                mtu: self.mtu,
                key: b.key.or(self.key),
                fou_port: b.fou_port,
                fou_rate_mbps: b.fou_rate_mbps,
                fou_max_mbps: b.fou_max_mbps,
                ingress_ipv4: None,
                ttl: self.ttl,
                tos: self.tos,
                interval: self.interval,
                failures: self.failures,
                service_checks: self.service_checks,
                balance: self.balance,
                udp_echo_port: self.udp_echo_port,
            })
            .collect()
    }
    pub fn effective_mtu(&self, underlay: u32) -> Result<u32> {
        let max = underlay
            .min(65535)
            .saturating_sub(if self.local.is_ipv6() { 44 } else { 24 })
            .saturating_sub(if self.fou_port.is_some() { 8 } else { 0 })
            .saturating_sub(if self.key.is_some() { 4 } else { 0 });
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
        out.sort_unstable_by(|a, b| a.proto.cmp(&b.proto).then(a.start.cmp(&b.start)));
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
    fn backup_validation() {
        let mut c = sample();
        c.backup = Some(Backup {
            key: None,
            fou_port: None,
            fou_rate_mbps: None,
            fou_max_mbps: None,
            local: "2001:db8::1".parse().unwrap(),
            remote: "2001:db8::2".parse().unwrap(),
            inner: "10.77.1.1".parse().unwrap(),
            peer: "10.77.1.2".parse().unwrap(),
        });
        c.validate().unwrap();
        let b = c.secondary().unwrap();
        assert_eq!(b.effective_mtu(1500).unwrap(), 1456);
        assert!(b.forward.is_empty());
        c.backup.as_mut().unwrap().remote = c.remote;
        assert!(c.validate().is_err());
        c.backup.as_mut().unwrap().local = "192.0.2.3".parse().unwrap();
        c.validate().unwrap();
        c.backup.as_mut().unwrap().inner = c.inner;
        assert!(c.validate().is_err());
    }
    #[test]
    fn fou_pacing_bounds() {
        let mut c = sample();
        c.fou_rate_mbps = Some(40);
        assert!(c.validate().is_err());
        c.fou_port = Some(4754);
        c.validate().unwrap();
        for rate in [0, 10001] {
            c.fou_rate_mbps = Some(rate);
            assert!(c.validate().is_err());
        }
    }
    #[test]
    fn fou_budget_and_collisions() {
        let mut c = sample();
        c.fou_port = Some(4754);
        c.validate().unwrap();
        assert_eq!(c.effective_mtu(1500).unwrap(), 1468);
        c.fou_port = Some(8080);
        assert!(c.validate().is_err());
        c.fou_port = Some(4754);
        c.local = "2001:db8::1".parse().unwrap();
        c.remote = "2001:db8::2".parse().unwrap();
        assert!(c.validate().is_err());
        c.ingress_ipv4 = Some("192.0.2.1".parse().unwrap());
        c.validate().unwrap();
        assert_eq!(c.effective_mtu(1500).unwrap(), 1448);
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
