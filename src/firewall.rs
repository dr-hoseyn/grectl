use crate::config::Config;
use anyhow::Result;
use std::fmt::Write;

fn port_expression(ranges: &[(u16, u16)]) -> String {
    let pieces: Vec<String> = ranges
        .iter()
        .map(|&(start, end)| {
            if start == end {
                start.to_string()
            } else {
                format!("{start}-{end}")
            }
        })
        .collect();
    if pieces.len() == 1 {
        pieces[0].clone()
    } else {
        format!("{{ {} }}", pieces.join(", "))
    }
}

// Inputs are already sorted and checked for overlaps. Coalesce only when
// the destination has the same offset and both ranges are adjacent.
fn compact(mappings: Vec<crate::config::Mapping>) -> Vec<crate::config::Mapping> {
    let mut out: Vec<crate::config::Mapping> = Vec::with_capacity(mappings.len());
    for m in mappings {
        if let Some(prev) = out.last_mut() {
            if prev.proto == m.proto
                && prev.end.checked_add(1) == Some(m.start)
                && i32::from(prev.dest) - i32::from(prev.start)
                    == i32::from(m.dest) - i32::from(m.start)
            {
                prev.end = m.end;
                continue;
            }
        }
        out.push(m);
    }
    out
}

fn source_ranges(
    mappings: &[crate::config::Mapping],
    proto: &str,
    identity: bool,
) -> Vec<(u16, u16)> {
    let mut ranges: Vec<(u16, u16)> = Vec::new();
    for m in mappings
        .iter()
        .filter(|m| m.proto == proto && (!identity || m.start == m.dest))
    {
        if let Some(prev) = ranges.last_mut() {
            if prev.1.checked_add(1) == Some(m.start) {
                prev.1 = m.end;
                continue;
            }
        }
        ranges.push((m.start, m.end));
    }
    ranges
}

pub fn table(c: &Config) -> String {
    format!("grectl_{}", c.name)
}
// A single nft transaction. Only the dedicated table may be replaced.
pub fn render(c: &Config, replace: bool) -> Result<String> {
    render_path(c, replace, 0, None)
}
pub fn render_path(
    c: &Config,
    replace: bool,
    backup: usize,
    share: Option<(usize, u8)>,
) -> Result<String> {
    let t = table(c);
    let mut s = String::new();
    if replace {
        writeln!(s, "delete table ip {t}")?;
    }
    if c.forward.is_empty() {
        if c.backup.is_some() {
            writeln!(s, "create table ip {t}")?;
            writeln!(s,"add chain ip {t} service {{ type nat hook prerouting priority dstnat - 1; policy accept; }}")?;
            for b in c.alternates() {
                writeln!(s,"add rule ip {t} service iifname \"{}\" ip saddr {} ip daddr {} meta l4proto {{ tcp, udp }} dnat to {}",b.name,b.peer,b.inner,c.inner)?;
            }
        }
        return Ok(s);
    }
    writeln!(s, "create table ip {t}")?;
    writeln!(s,"add chain ip {t} incoming {{ type nat hook prerouting priority dstnat - 1; policy accept; }}")?;
    writeln!(s,"add chain ip {t} outgoing {{ type nat hook postrouting priority srcnat - 1; policy accept; }}")?;
    writeln!(
        s,
        "add chain ip {t} guard {{ type filter hook forward priority - 1; policy accept; }}"
    )?;
    let paths = c.paths();
    // Apply the kernel route MSS only to translated TCP handshakes.
    for device in &paths {
        for dir in ["iifname", "oifname"] {
            writeln!(s,"add rule ip {t} guard ct status dnat ct original ip daddr {} {dir} \"{}\" tcp flags & (syn | rst) == syn tcp option maxseg size set rt mtu counter",c.ingress(),device.name)?;
        }
        writeln!(s,"add rule ip {t} guard iifname \"{}\" ct direction reply ct status dnat ct original ip daddr {} meta l4proto udp counter comment \"grectl-udp-reply\"",device.name,c.ingress())?;
    }
    let mut choices = vec![];
    if let Some((j, pct)) = share {
        anyhow::ensure!(j != backup && (1..100).contains(&pct), "invalid split");
        choices.push((j, format!("numgen random mod 100 < {pct} ")));
    }
    choices.push((backup, String::new()));
    let excluded = paths
        .iter()
        .map(|p| format!("\"{}\"", p.name))
        .collect::<Vec<_>>()
        .join(", ");
    let mappings = compact(c.mappings()?);
    for (idx, selector) in choices {
        let path = paths
            .get(idx)
            .ok_or_else(|| anyhow::anyhow!("unknown path"))?;
        let name = &path.name;
        let peer = path.peer;
        let local = c.ingress();
        for p in ["tcp", "udp"] {
            let all = source_ranges(&mappings, p, false);
            if all.is_empty() {
                continue;
            }
            // Keep the address and protocol checks ahead of any selection
            // so that unrelated ports never participate in a random decision.
            let prefix = format!(
                "add rule ip {t} incoming iifname != {{ {excluded} }} ip daddr {local} {p} dport"
            );
            for chunk in source_ranges(&mappings, p, true).chunks(128) {
                let ports = port_expression(chunk);
                writeln!(s, "{prefix} {ports} {selector}counter dnat to {peer}")?;
            }
            for m in mappings
                .iter()
                .filter(|m| m.proto == p && m.dest != m.start)
            {
                let mut start = m.start;
                loop {
                    let end = m.end.min(start.saturating_add(127));
                    let ports = port_expression(&[(start, end)]);
                    let suffix = if start == end {
                        format!(":{}", m.dest + (start - m.start))
                    } else {
                        let map = (start..=end)
                            .map(|i| format!("{i} : {}", m.dest + (i - m.start)))
                            .collect::<Vec<_>>()
                            .join(", ");
                        format!(":{p} dport map {{ {map} }}")
                    };
                    writeln!(
                        s,
                        "{prefix} {ports} {selector}counter dnat to {peer}{suffix}"
                    )?;
                    if end == m.end {
                        break;
                    }
                    start = end + 1;
                }
            }
            // The forwarding guard sees established packets too. Match a
            // bounded set of original ports instead of walking one rule per port.
            for chunk in all.chunks(128) {
                let ports = port_expression(chunk);
                let flow=format!("ct direction original ct status dnat ct original ip daddr {local} meta l4proto {p} ct original proto-dst {ports} ip daddr {peer}");
                writeln!(
                    s,
                    "add rule ip {t} guard {flow} oifname != \"{name}\" counter drop"
                )?;
                writeln!(
                    s,
                    "add rule ip {t} outgoing {flow} oifname \"{name}\" counter snat to {}",
                    path.inner
                )?;
            }
        }
    }
    Ok(s)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_sparse_port_set() {
        let mut c: Config = toml::from_str(include_str!("../examples/iran.toml")).unwrap();
        c.forward = vec![crate::config::Rule {
            protocol: "both".into(),
            ports: (0..1024).map(|p| (30000 + p * 2).to_string()).collect(),
            targets: None,
        }];
        let s = render(&c, false).unwrap();
        assert_eq!(s.matches("counter drop").count(), 16);
        assert_eq!(s.matches("counter snat").count(), 16);
        assert_eq!(s.matches("counter dnat").count(), 16);
        assert!(s.contains("30000, 30002, 30004"));
        assert!(!s.contains("30001"));
    }
    #[test]
    fn only_merge_matching_destinations() {
        let mut c: Config = toml::from_str(include_str!("../examples/iran.toml")).unwrap();
        c.forward = vec![crate::config::Rule {
            protocol: "tcp".into(),
            ports: ["3000", "3001", "3002", "3003", "65534", "65535"]
                .map(String::from)
                .to_vec(),
            targets: Some(
                ["4000", "4001", "5000", "3003", "65534", "65535"]
                    .map(String::from)
                    .to_vec(),
            ),
        }];
        let m = compact(c.mappings().unwrap());
        assert_eq!(m.len(), 4);
        assert_eq!(m[0].end, 3001);
        assert_eq!(m[1].dest, 5000);
        assert_eq!(
            source_ranges(&m, "tcp", false),
            vec![(3000, 3003), (65534, 65535)]
        );
        assert_eq!(
            source_ranges(&m, "tcp", true),
            vec![(3003, 3003), (65534, 65535)]
        );
        assert_eq!(source_ranges(&m, "udp", true), vec![]);
        let s = render(&c, false).unwrap();
        assert!(s.contains("3000 : 4000, 3001 : 4001"));
        assert!(s.contains("3002 counter dnat to 10.77.0.2:5000"));
    }
    #[test]
    fn offset() {
        let c: Config = toml::from_str(include_str!("../examples/iran.toml")).unwrap();
        let s = render(&c, true).unwrap();
        assert!(s.contains("10001 : 20001"));
        assert!(s.contains("udp dport"));
        assert_eq!(s.matches("maxseg size set rt mtu").count(), 2);
        assert!(!s.contains("flush"));
        assert!(s.contains("snat to 10.77.0.1"));
    }
    #[test]
    fn no_nat_on_peer() {
        let c: Config = toml::from_str(include_str!("../examples/foreign.toml")).unwrap();
        assert!(render(&c, false).unwrap().is_empty())
    }
}
