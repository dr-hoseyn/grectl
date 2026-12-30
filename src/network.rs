use crate::{command::*, config::Config, firewall::*};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, path::Path};

#[derive(Serialize, Deserialize)]
pub struct State {
    pub cfg: Config,
    #[serde(default)]
    pub using_backup: bool,
    #[serde(default)]
    pub active: usize,
    #[serde(default)]
    pub learned_at: u64,
    #[serde(default)]
    pub rule_version: u8,
    #[serde(default)]
    pub share: Option<(usize, u8)>,
    pub mtu: u32,
    pub snapshot: Value,
    pub rules: Option<String>,
}
impl State {
    pub fn index(&self) -> usize {
        self.active.max(usize::from(self.using_backup))
    }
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
fn family(c: &Config) -> &'static str {
    if c.local.is_ipv6() {
        "-6"
    } else {
        "-4"
    }
}

fn fou_present(c: &Config) -> Result<bool> {
    let Some(port) = c.fou_port else {
        return Ok(false);
    };
    let mut found = false;
    for row in json(&["-j", family(c), "fou", "show"])? {
        if row["port"] != port {
            continue;
        }
        ensure!(
            !found
                && row["ipproto"] == 47
                && row["local"] == c.local.to_string()
                && row["peer"] == c.remote.to_string()
                && row["peer_port"] == port
                && row.get("dev").is_none(),
            "FOU port {port} differs from managed settings, preserving it"
        );
        found = true;
    }
    Ok(found)
}

fn fou_update(c: &Config, add: bool) -> Result<()> {
    let port = c.fou_port.context("missing FOU port")?.to_string();
    let local = c.local.to_string();
    let remote = c.remote.to_string();
    let mut args = vec![
        family(c),
        "fou",
        if add { "add" } else { "del" },
        "port",
        &port,
    ];
    if add {
        args.extend(["ipproto", "47"]);
    }
    args.extend(["local", &local, "peer", &remote, "peer_port", &port]);
    ip(&args)?;
    Ok(())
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
        if c.local.is_ipv6() { "-6" } else { "-4" },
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
pub fn check_peer(c: &Config) -> Result<()> {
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
    old.balance = c.balance;
    old.udp_echo_port = c.udp_echo_port;
    old.service_checks = c.service_checks;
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
    let mut a = vec![
        "-4",
        "-n",
        "-c",
        "1",
        "-W",
        if size.is_some() { "0.4" } else { "1" },
        "-I",
        &c.name,
    ];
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
    fou: bool,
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
        if self.fou {
            attempt(fou_update(c, false));
        }
        errors
    }
}
pub fn reconcile(c: &Config, path: &Path) -> Result<bool> {
    let old = state(path)?;
    if let Some(s) = &old {
        check_config(s, c)?
    }
    let active = if c.forward.is_empty() {
        0
    } else {
        old.as_ref().map_or(0, State::index)
    };
    let share = old
        .as_ref()
        .filter(|s| c.balance && s.cfg.forward == c.forward)
        .and_then(|s| s.share);
    let fallback = || -> Result<(String, u32)> {
        let (dev, mtu) = underlay(c)?;
        Ok((dev, c.effective_mtu(mtu)?))
    };
    let (dev, mtu) = match fallback() {
        Ok(pair) => pair,
        Err(e)
            if c.backup.is_some()
                && old.is_some()
                && link(&c.name)?.is_some()
                && old.as_ref().is_some_and(|s| s.cfg == *c) =>
        {
            let s = old.as_ref().unwrap();
            verify_link(&link(&c.name)?.context("missing device")?, s)?;
            ensure!(
                addr(c)? && rules(c)? == s.rules,
                "external change while primary is offline: {e}"
            );
            return Ok(false);
        }
        Err(e) => return Err(e),
    };

    let learned_at = old
        .as_ref()
        .filter(|s| c.mtu.is_none() && s.cfg.mtu.is_none())
        .map_or(0, |s| s.learned_at);
    let mtu = if learned_at > 0 {
        mtu.min(old.as_ref().unwrap().mtu)
    } else {
        mtu
    };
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
    let desired = !c.forward.is_empty() || c.backup.is_some();
    if !c.forward.is_empty() {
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
    let edit = before.is_some() != desired
        || old.as_ref().is_some_and(|s| {
            s.cfg.forward != c.forward || (desired && s.rule_version < 4 || s.share != share)
        });
    let listener = fou_present(c)?;
    ensure!(
        !listener || old.is_some(),
        "refusing to adopt unowned FOU port"
    );
    let need_fou = c.fou_port.is_some() && !listener;
    if !edit
        && !need_fou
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
        if need_fou {
            fou_update(c, true)?;
            u.fou = true;
            ensure!(fou_present(c)?, "FOU registration failed");
        }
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
            if c.local.is_ipv6() {
                args = vec![
                    "link",
                    "add",
                    n,
                    "type",
                    "ip6gre",
                    "local",
                    &local,
                    "remote",
                    &remote,
                    "hoplimit",
                    &ttl,
                    "encaplimit",
                    "none",
                ];
            }
            if c.key.is_some() {
                args.extend(["key", &key]);
            }
            let port = c.fou_port.unwrap_or_default().to_string();
            if c.fou_port.is_some() {
                args.extend([
                    "encap",
                    "fou",
                    "encap-sport",
                    &port,
                    "encap-dport",
                    &port,
                    "encap-csum",
                ]);
            }
            ip(&args)?;
            u.created = true;
            ip(&["link", "set", n, "alias", &format!("grectl:{n}")])?;
        }
        if u.created || old.as_ref().is_some_and(|s| s.mtu != mtu) {
            ip(&["link", "set", n, "mtu", &mtu.to_string(), "up"])?;
            u.mtu = old.as_ref().map(|s| s.mtu);
        }
        // Only shape a newly created device. Never replace a custom queue.
        if u.created && c.fou_max_mbps.is_some() {
            crate::pacing::create(c, mtu)?;
        }
        if let (true, Some(rate)) = (u.created, c.fou_rate_mbps) {
            let burst = 1514.max(mtu + 50);
            run(
                "tc",
                &[
                    "qdisc",
                    "add",
                    "dev",
                    n,
                    "root",
                    "tbf",
                    "rate",
                    &format!("{rate}mbit"),
                    "burst",
                    &burst.to_string(),
                    "latency",
                    "100ms",
                ],
                None,
            )
            .context("install FOU pacing (sch_tbf)")?;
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
                render_path(&s.cfg, desired, s.index(), s.share)?
            } else {
                format!("delete table ip {}", table(c))
            };
            nft(&render_path(c, before.is_some(), active, share)?)?;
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
                using_backup: active != 0,
                active,
                learned_at,
                rule_version: 4,
                share,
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
pub enum MtuUpdate<'a> {
    Retry,
    Rollback,
    Learn(&'a Value, u32),
}
pub fn adjust_mtu(c: &Config, path: &Path, mtu: u32, update: MtuUpdate<'_>) -> Result<()> {
    let mut s = state(path)?.context("missing MTU owner")?;
    let ceiling = c.effective_mtu(underlay(c)?.1)?;
    ensure!(
        s.cfg == *c && c.mtu.is_none() && (576..=ceiling).contains(&mtu),
        "invalid adaptive MTU"
    );
    let learned = match update {
        MtuUpdate::Retry => false,
        MtuUpdate::Rollback => true,
        MtuUpdate::Learn(snapshot, original_ceiling) => {
            ensure!(
                s.snapshot == *snapshot
                    && snapshot["mtu"] == s.mtu
                    && mtu < s.mtu
                    && ceiling == original_ceiling,
                "stale MTU search"
            );
            ensure!(addr(c)?, "missing peer address");
            check_peer(c)?;
            true
        }
    };
    verify_link(&link(&c.name)?.context("link missing")?, &s)?;
    let old = s.mtu;
    ip(&["link", "set", &c.name, "mtu", &mtu.to_string()])?;
    s.mtu = mtu;
    s.snapshot["mtu"] = json!(mtu);
    s.learned_at = if learned { crate::health::now() } else { 0 };
    if let Err(e) = save(path, &s) {
        if link(&c.name)?.is_some_and(|l| details(&l) == s.snapshot) {
            ip(&["link", "set", &c.name, "mtu", &old.to_string()])?;
        }
        return Err(e);
    }
    crate::event("mtu_changed", &format!("{} {old} -> {mtu}", c.name));
    Ok(())
}
pub fn switch(c: &Config, path: &Path, backup: usize, share: Option<(usize, u8)>) -> Result<()> {
    let mut s = state(path)?.context("no primary state")?;
    ensure!(
        c.backup.is_some() && !c.forward.is_empty() && s.cfg == *c,
        "invalid failover context"
    );
    ensure!(
        s.rules.is_some() && rules(c)? == s.rules,
        "preserving modified firewall"
    );
    if s.index() == backup && s.share == share {
        return Ok(());
    }
    let paths = c.paths();
    for index in std::iter::once(backup).chain(share.map(|x| x.0)) {
        let target = paths.get(index).context("missing path")?;
        let owner = state(&path.with_file_name(format!("{}.json", target.name)))?
            .context("missing switch target state")?;
        ensure!(
            owner.cfg == *target && addr(target)?,
            "incorrect switch target"
        );
        verify_link(
            &link(&target.name)?.context("missing switch target")?,
            &owner,
        )?;
        check_peer(target)?;
    }
    let undo = render_path(c, true, s.index(), s.share)?;
    nft(&render_path(c, true, backup, share)?)?;
    s.share = share;
    s.active = backup;
    s.using_backup = backup != 0;
    let result = (|| -> Result<()> {
        s.rules = Some(rules(c)?.context("missing updated table")?);
        save(path, &s)
    })();
    if result.is_err() {
        nft(&undo)?;
    }
    result
}
fn only_down(mut live: Value, saved: &Value) -> bool {
    if live["up"] != false || saved["up"] != true {
        return false;
    }
    live["up"] = json!(true);
    live == *saved
}

pub fn primary_disabled(c: &Config, path: &Path) -> Result<bool> {
    if c.forward.is_empty() || c.backup.is_none() || sysctl("ip_forward") != "1" {
        return Ok(false);
    }
    let Some(s) = state(path)? else {
        return Ok(false);
    };
    if s.cfg != *c || s.rules.is_none() {
        return Ok(false);
    }
    let Some(l) = link(&c.name)? else {
        return Ok(false);
    };
    if !only_down(details(&l), &s.snapshot) {
        return Ok(false);
    }
    check_routes(c)?;
    Ok(addr(c)? && rules(c)? == s.rules)
}

pub fn delete_all(c: &Config) -> Result<()> {
    let paths = c.paths();
    // Check every path before the first removal, then recheck each at commit.
    for commit in [false, true] {
        for p in &paths {
            delete_one(p, &crate::file(p, "json"), commit)?;
        }
    }
    Ok(())
}

fn delete_one(c: &Config, path: &Path, commit: bool) -> Result<()> {
    let Some(s) = state(path)? else {
        ensure!(link(&c.name)?.is_none(), "unowned interface");
        return Ok(());
    };
    ensure!(s.cfg == *c, "use saved configuration for deletion");
    let listener = fou_present(c)?;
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
            if commit {
                nft(&format!("delete table ip {}", table(c)))?;
            }
        }
    }
    if !commit {
        return Ok(());
    }
    if l.is_some() {
        ip(&["link", "del", &c.name])?;
    }
    if listener {
        fou_update(c, false)?;
    }
    fs::remove_file(path)?;
    if c.fou_max_mbps.is_some() {
        let _ = fs::remove_file(crate::file(c, "pace"));
    }
    Ok(())
}

#[test]
fn accepts_only_admin_down() {
    let saved = json!({"up":true,"mtu":1440,"ifindex":8,"alias":"owned"});
    assert!(!only_down(saved.clone(), &saved));
    let mut down = saved.clone();
    down["up"] = json!(false);
    assert!(only_down(down.clone(), &saved));
    for field in ["mtu", "alias", "ifindex", "up"] {
        let mut changed = down.clone();
        changed[field] = Value::Null;
        assert!(!only_down(changed, &saved));
    }
}
