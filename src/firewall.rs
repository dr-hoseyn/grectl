use crate::config::Config;
use anyhow::Result;
use std::fmt::Write;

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
            writeln!(s,"add rule ip {t} guard ct status dnat ct original ip daddr {} {dir} \"{}\" tcp flags & (syn | rst) == syn tcp option maxseg size set rt mtu counter",c.local,device.name)?;
        }
        writeln!(s,"add rule ip {t} guard iifname \"{}\" ct direction reply ct status dnat ct original ip daddr {} meta l4proto udp counter comment \"grectl-udp-reply\"",device.name,c.local)?;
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
    for (idx, selector) in choices {
        let path = paths
            .get(idx)
            .ok_or_else(|| anyhow::anyhow!("unknown path"))?;
        let name = &path.name;
        let peer = path.peer;
        let local = c.local;
        for m in c.mappings()? {
            let p = m.proto;
            let mut start = m.start;
            loop {
                let end = if m.dest == m.start {
                    m.end
                } else {
                    m.end.min(start.saturating_add(127))
                };
                let ports = if start == end {
                    start.to_string()
                } else {
                    format!("{start}-{end}")
                };
                let suffix = if m.dest == m.start {
                    String::new()
                } else if start == end {
                    format!(":{}", m.dest + (start - m.start))
                } else {
                    let map = (start..=end)
                        .map(|i| format!("{i} : {}", m.dest + (i - m.start)))
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!(":{p} dport map {{ {map} }}")
                };
                writeln!(s,"add rule ip {t} incoming iifname != {{ {excluded} }} ip daddr {local} {p} dport {ports} {selector}counter dnat to {peer}{suffix}")?;
                if end == m.end {
                    break;
                }
                start = end + 1;
            }
            let flow=format!("ct direction original ct status dnat ct original ip daddr {local} meta l4proto {p} ct original proto-dst {}-{} ip daddr {peer}",m.start,m.end);
            let flow = if m.start == m.end {
                flow.replace(&format!("{}-{}", m.start, m.end), &m.start.to_string())
            } else {
                flow
            };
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
    Ok(s)
}
#[cfg(test)]
mod tests {
    use super::*;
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
