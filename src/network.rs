use crate::{command::*, config::Config, firewall::*};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, path::Path};

#[derive(Serialize, Deserialize)]
pub struct State {
    pub cfg: Config,
    pub mtu: u32,
    pub snapshot: Value,
    pub rules: Option<String>,
}
pub fn save(path: &Path, obj: &impl Serialize) -> Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(obj)?)?;
    fs::rename(tmp, path)?;
    Ok(())
}
pub fn state(path: &Path) -> Result<Option<State>> {
    if !path.try_exists()? {
        return Ok(None);
    }
    Ok(Some(serde_json::from_slice(&fs::read(path)?)?))
}
fn link(name: &str) -> Result<Option<Value>> {
    Ok(json(&["-j", "-d", "link", "show"])?
        .into_iter()
        .find(|l| l["ifname"] == name))
}
fn details(l: &Value) -> Value {
    json!({"alias":l["ifalias"],"kind":l["linkinfo"],"mtu":l["mtu"],"ifindex":l["ifindex"],"master":l["master"],"up":l["flags"].as_array().is_some_and(|a|a.iter().any(|v|v=="UP"))})
}
fn addr(c: &Config) -> Result<bool> {
    let a = json(&["-j", "-4", "addr", "show", "dev", &c.name])?;
    let Some(list) = a.first().and_then(|v| v["addr_info"].as_array()) else {
        return Ok(false);
    };
    if list.is_empty() {
        return Ok(false);
    }
    ensure!(
        list.len() == 1
            && list[0]["local"] == c.inner.to_string()
            && list[0]["address"] == c.peer.to_string()
            && list[0]["prefixlen"] == 32,
        "address conflict"
    );
    Ok(true)
}
fn rules(c: &Config) -> Result<Option<String>> {
    let t = table(c);
    if !run("nft", &["list", "tables"], None)?
        .lines()
        .any(|s| s == format!("table ip {t}"))
    {
        return Ok(None);
    }
    Ok(Some(run("nft", &["-s", "list", "table", "ip", &t], None)?))
}
pub fn underlay(c: &Config) -> Result<(String, u32)> {
    let r = json(&[
        "-j",
        "-4",
        "route",
        "get",
        &c.remote.to_string(),
        "from",
        &c.local.to_string(),
    ])?;
    let route = r.first().context("missing underlay route")?;
    let dev = route["dev"].as_str().context("missing underlay device")?;
    ensure!(dev != c.name && dev != "lo", "recursive or local underlay");
    let l = link(dev)?.context("underlay disappeared")?;
    let mtu = l["mtu"].as_u64().context("missing mtu")? as u32;
    let path = route["metrics"]["mtu"]
        .as_u64()
        .or_else(|| route["mtu"].as_u64())
        .unwrap_or(mtu as u64);
    Ok((dev.to_owned(), mtu.min(path as u32)))
}
fn check_peer(c: &Config) -> Result<()> {
    let peer = json(&["-j", "route", "get", &c.peer.to_string()])?;
    ensure!(
        peer.first().is_some_and(|v| v["dev"] == c.name),
        "peer routed outside tunnel"
    );
    Ok(())
}
fn check_routes(c: &Config) -> Result<Vec<String>> {
    let mut missing = Vec::new();
    for r in &c.routes {
        let dst = r.to_string();
        let rows = json(&["-j", "-4", "route", "show", "exact", &dst])?;
        if rows.is_empty() {
            missing.push(dst);
            continue;
        }
        ensure!(
            rows.len() == 1
                && rows[0]["dev"] == c.name
                && rows[0]["protocol"] == "242"
                && rows[0].get("gateway").is_none()
                && rows[0].get("metric").is_none(),
            "external route conflict for {dst}"
        );
    }
    Ok(missing)
}
fn check_config(s: &State, c: &Config) -> Result<()> {
    let mut old = s.cfg.clone();
    old.forward.clone_from(&c.forward);
    old.mtu = c.mtu;
    old.failures = c.failures;
    old.interval = c.interval;
    old.management_ports.clone_from(&c.management_ports);
    ensure!(
        old == *c,
        "endpoint, key or static route changes require explicit delete using the original config"
    );
    Ok(())
}
fn verify_link(l: &Value, s: &State) -> Result<()> {
    ensure!(
        details(l) == s.snapshot,
        "interface changed externally; preserving it"
    );
    Ok(())
}
pub fn inspect(c: &Config) -> Result<Value> {
    let (dev, mtu) = underlay(c)?;
    let stats = json(&["-j", "-s", "-d", "link", "show"])?
        .into_iter()
        .find(|l| l["ifname"] == c.name);
    Ok(
        json!({"device":dev,"underlay_mtu":mtu,"target_mtu":c.effective_mtu(mtu)?,"link":stats,"ip_forward":sysctl("ip_forward"),"rp_filter":sysctl(&format!("conf/{dev}/rp_filter")),"all_rp_filter":sysctl("conf/all/rp_filter"),"routes":json(&["-j","-4","route","show","dev",&c.name]).ok()}),
    )
}
fn sysctl(key: &str) -> String {
    fs::read_to_string(format!("/proc/sys/net/ipv4/{key}"))
        .unwrap_or_default()
        .trim()
        .to_owned()
}
pub fn probe(c: &Config, size: Option<u32>) -> Result<f64> {
    let mut a = vec!["-4", "-n", "-c", "1", "-W", "1", "-I", &c.name];
    let bytes = size.unwrap_or(56).to_string();
    a.extend(["-M", "do", "-s", &bytes]);
    let dst = c.peer.to_string();
    a.push(&dst);
    let out = run("ping", &a, None)?;
    let time = out
        .split_once("time=")
        .or_else(|| out.split_once("time<"))
        .context("missing ping time")?
        .1;
    Ok(time
        .split_whitespace()
        .next()
        .context("missing latency")?
        .parse()?)
}
#[derive(Default)]
struct Undo {
    created: bool,
    added: bool,
    mtu: Option<u32>,
    routes: Vec<String>,
    firewall: Option<String>,
}
impl Undo {
    fn rollback(self, c: &Config) -> Vec<String> {
        let mut errors = vec![];
        let mut attempt = |r: Result<()>| {
            if let Err(e) = r {
                errors.push(e.to_string())
            }
        };
        if let Some(script) = self.firewall {
            attempt(nft(&script))
        }
        for d in self.routes {
            attempt(ip(&["route", "del", &d, "dev", &c.name, "proto", "242"]).map(drop))
        }
        if self.created {
            attempt(ip(&["link", "del", &c.name]).map(drop))
        } else {
            if self.added {
                attempt(
                    ip(&[
                        "addr",
                        "del",
                        &c.inner.to_string(),
                        "peer",
                        &format!("{}/32", c.peer),
                        "dev",
                        &c.name,
                    ])
                    .map(drop),
                )
            }
            if let Some(m) = self.mtu {
                attempt(ip(&["link", "set", &c.name, "mtu", &m.to_string()]).map(drop))
            }
        }
        errors
    }
}
pub fn reconcile(c: &Config, path: &Path) -> Result<bool> {
    let old = state(path)?;
    if let Some(s) = &old {
        check_config(s, c)?
    }
    let (dev, under) = underlay(c)?;
    let mtu = c.effective_mtu(under)?;
    let existing = link(&c.name)?;
    let have_addr = if let Some(l) = &existing {
        let s = old
            .as_ref()
            .context("refusing to adopt existing interface")?;
        verify_link(l, s)?;
        addr(c)?
    } else {
        false
    };
    let missing = check_routes(c)?;
    if old.is_none() || existing.is_none() {
        ensure!(missing.len() == c.routes.len(), "refusing to adopt routes");
    }
    let desired = !c.forward.is_empty();
    if desired {
        ensure!(
            sysctl("ip_forward") == "1",
            "enable IPv4 forwarding on ingress host before applying"
        );
    }
    let before = if desired || old.as_ref().is_some_and(|s| s.rules.is_some()) {
        rules(c)?
    } else {
        None
    };
    if before.is_some() {
        ensure!(
            old.as_ref().and_then(|s| s.rules.as_ref()) == before.as_ref(),
            "external firewall changes; preserving table"
        );
    }
    let edit =
        before.is_some() != desired || old.as_ref().is_some_and(|s| s.cfg.forward != c.forward);
    if !edit
        && have_addr
        && missing.is_empty()
        && old.as_ref().is_some_and(|s| s.mtu == mtu && s.cfg == *c)
    {
        check_peer(c)?;
        return Ok(false);
    }
    let mut u = Undo::default();
    let n = &c.name;
    let result = (|| -> Result<()> {
        if existing.is_none() {
            let local = c.local.to_string();
            let remote = c.remote.to_string();
            let ttl = c.ttl.unwrap_or(64).to_string();
            let tos = c.tos.unwrap_or(0).to_string();
            let key = c.key.unwrap_or_default().to_string();
            let mut args = vec![
                "link", "add", n, "type", "gre", "local", &local, "remote", &remote, "ttl", &ttl,
                "tos", &tos,
            ];
            if c.key.is_some() {
                args.extend(["key", &key]);
            }
            ip(&args)?;
            u.created = true;
            ip(&["link", "set", n, "alias", &format!("grectl:{n}")])?;
        }
        if u.created || old.as_ref().is_some_and(|s| s.mtu != mtu) {
            ip(&["link", "set", n, "mtu", &mtu.to_string(), "up"])?;
            u.mtu = old.as_ref().map(|s| s.mtu);
        }
        if !have_addr {
            ip(&[
                "addr",
                "add",
                &c.inner.to_string(),
                "peer",
                &format!("{}/32", c.peer),
                "dev",
                n,
            ])?;
            u.added = true;
        }
        for dst in missing {
            ip(&["route", "add", &dst, "dev", n, "proto", "242"])?;
            u.routes.push(dst);
        }
        ensure!(underlay(c)?.0 == dev, "underlay changed");
        ensure!(addr(c)?, "address missing");
        check_peer(c)?;
        let snapshot = details(&link(n)?.context("link disappeared")?);
        ensure!(
            snapshot["up"] == true && snapshot["mtu"] == mtu,
            "kernel rejected link settings"
        );
        if edit {
            let previous = if let Some(s) = old.as_ref().filter(|_| before.is_some()) {
                render(&s.cfg, desired)?
            } else {
                format!("delete table ip {}", table(c))
            };
            nft(&render(c, before.is_some())?)?;
            u.firewall = Some(previous);
        }
        let after = if desired {
            Some(rules(c)?.context("missing nft table")?)
        } else {
            None
        };
        save(
            path,
            &State {
                cfg: c.clone(),
                mtu,
                snapshot,
                rules: after,
            },
        )
    })();
    if let Err(e) = result {
        let errors = u.rollback(c);
        if !errors.is_empty() {
            bail!("{e}; rollback errors: {errors:?}")
        }
        return Err(e);
    }
    Ok(true)
}
pub fn delete(c: &Config, path: &Path) -> Result<()> {
    let Some(s) = state(path)? else {
        ensure!(link(&c.name)?.is_none(), "unowned interface");
        return Ok(());
    };
    ensure!(s.cfg == *c, "use saved configuration for deletion");
    let l = link(&c.name)?;
    if let Some(v) = &l {
        verify_link(v, &s)?;
        addr(c)?;
        check_routes(c)?;
        let all = json(&["-j", "-4", "route", "show", "dev", &c.name])?;
        for r in all {
            let dst = r["dst"].as_str().unwrap_or_default();
            ensure!(
                dst == c.peer.to_string()
                    || c.routes
                        .iter()
                        .any(|a| a.to_string() == dst || a.addr().to_string() == dst),
                "unmanaged route on interface"
            )
        }
    }
    if let Some(expected) = s.rules {
        if let Some(current) = rules(c)? {
            ensure!(current == expected, "firewall changed");
            nft(&format!("delete table ip {}", table(c)))?;
        }
    }
    if l.is_some() {
        ip(&["link", "del", &c.name])?;
    }
    fs::remove_file(path)?;
    Ok(())
}
