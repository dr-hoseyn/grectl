mod adaptive;
mod capacity;
mod command;
mod config;
mod events;
mod firewall;
mod health;
mod learning;
mod mtu;
mod network;
mod observed;
mod pacing;
mod quality;
mod telemetry;
use anyhow::{bail, ensure, Context, Result};
use config::Config;
use health::{now, Health};
use network::*;
use serde_json::{json, Value};
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

const USAGE: &str = "grectl [-c FILE] [--json] COMMAND
  config validate | config backup | config reload | plan | apply | run
  tunnel create|up|down|delete|list|inspect
  status | health | diagnose | metrics | dashboard [--once] | profile | resources | menu | doctor | update | history
  down/delete require --confirm and a stopped daemon
  default config /etc/grectl/gre1.toml";
fn print_value(v: Value, machine: bool) {
    if machine {
        println!("{v}")
    } else {
        println!("{}", serde_json::to_string_pretty(&v).unwrap())
    }
}
fn event(msg: &str, detail: &str) {
    eprintln!("{}", json!({"time":now(),"event":msg,"detail":detail}));
}
fn root() -> PathBuf {
    PathBuf::from(env::var_os("GRECTL_STATE").unwrap_or("/var/lib/grectl".into()))
}
fn file(c: &Config, suffix: &str) -> PathBuf {
    root().join(format!("{}.{}", c.name, suffix))
}
fn lock(c: &Config) -> Result<fs::File> {
    fs::create_dir_all(root())?;
    let f = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(file(c, "lock"))?;
    f.try_lock()
        .context("another grectl writer holds this tunnel")?;
    Ok(f)
}
fn reconcile_pair(c: &Config, path: &Path) -> Result<bool> {
    let mut changed = reconcile(c, path)?;
    for b in c.alternates() {
        changed |= reconcile(&b, &file(&b, "json"))?;
    }
    Ok(changed)
}
#[derive(Default)]
struct PathMonitor {
    windows: [quality::Window; 9],
    selector: quality::Selector,
    discovery: [mtu::Discovery; 9],
    sampler: telemetry::Sampler,
    history: learning::History,
    adaptive: adaptive::Engine,
    pacers: [pacing::Controller; 9],
}
impl PathMonitor {
    fn new(c: &Config) -> Result<Self> {
        Ok(Self {
            sampler: telemetry::Sampler::new(c)?,
            ..Self::default()
        })
    }
    fn tick(&mut self, paths: &[Config], path: &Path, h: &mut Health) -> Result<()> {
        let c = &paths[0];
        let threshold = c.failures.unwrap_or(3);
        telemetry::Sampler::refresh_pressure(h);
        let (results, udp) = thread::scope(|scope| {
            let jobs = paths
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let skip = h.path_errors.get(i).is_some_and(Option::is_some);
                    scope.spawn(move || if skip { None } else { probe(p, None).ok() })
                })
                .collect::<Vec<_>>();
            let udp = self.adaptive.sample_udp(paths, h);
            (
                jobs.into_iter()
                    .map(|w| w.join().ok().flatten())
                    .collect::<Vec<_>>(),
                udp,
            )
        });
        h.primary_rtt = results[0];
        h.backup_rtt = results.get(1).copied().flatten();
        h.quality = results
            .iter()
            .enumerate()
            .map(|(i, &r)| self.windows[i].record(r))
            .collect();
        let current = state(path)?.context("missing state")?;
        let mut i = current.index();
        let mut share = current.share;
        ensure!(i < paths.len(), "invalid active index");
        h.active = i;
        h.using_backup = i > 0;
        h.adaptive.survey = capacity::Survey::load(paths);
        self.sampler.outage_check(
            paths,
            h,
            results[i].is_none() && h.consecutive.saturating_add(1) >= threshold,
            udp,
        );
        self.history.update(c, paths, &results, h);
        if paths.len() > 1 && !c.forward.is_empty() {
            if let Some((next, reason)) = self.selector.choose(i, &results, h, threshold, now()) {
                switch(c, path, next, None)?;
                share = None;
                self.selector.switched(now());
                h.active = next;
                h.using_backup = next != 0;
                h.last_switch = now();
                h.switches += 1;
                h.switch_reason = reason.into();
                event(
                    "path_changed",
                    &format!("{} -> {} {reason}", paths[i].name, paths[next].name),
                );
                i = next;
                h.service = Default::default();
                h.service_paths.clear();
            }
        }
        h.observe(results[i], threshold);
        h.cadence_seconds = quality::cadence(
            c.interval.unwrap_or(4),
            &h.quality[i],
            results[i].is_none() || !h.warnings.is_empty(),
        );
        if h.outage().is_some() && results[i].is_none() {
            h.cadence_seconds = 3;
        }
        if results[i].is_some() {
            h.clear_outage();
        }
        // Admit at most one discovery action per cycle. Rotate through due
        // paths and keep checking reachability while a search is pending.
        if c.mtu.is_none() {
            let first = (h.attempts as usize - 1) % paths.len();
            let mut slot = None;
            for k in 0..paths.len() {
                let j = (first + k) % paths.len();
                if self.discovery[j].due(results[j].is_some()) && slot.is_none() {
                    slot = Some(j);
                }
            }
            if let Some(j) = slot {
                let selected = &paths[j];
                if let Err(e) = self.discovery[j].check(selected, &file(selected, "json")) {
                    event("mtu_probe_error", &e.to_string())
                }
            }
            if self.discovery.iter().any(mtu::Discovery::urgent) {
                h.cadence_seconds = 1;
            }
        }
        h.mtu_searching = self.discovery[..paths.len()]
            .iter()
            .map(mtu::Discovery::searching)
            .collect();
        self.sampler.capture(paths, h);
        h.profile.alerts.extend(h.adaptive.survey.alerts(i));
        for k in capacity::conflicts(&h.adaptive.survey, &h.adaptive.observed) {
            h.profile
                .alerts
                .push(format!("probe_below_traffic_path_{k}"));
        }
        let next = self.adaptive.step(paths, h, &results, share);
        pacing::tick(&mut self.pacers, paths, h, &results);
        if next != share {
            switch(c, path, i, next)?;
            event("split_changed", &format!("{next:?}"));
        }
        h.adaptive.weights = adaptive::weights(paths.len(), i, next);
        Ok(())
    }
}
fn daemon(c: Config, cfg: &Path, path: &Path) -> Result<()> {
    let stop = Arc::new(AtomicBool::new(false));
    let reload = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    {
        use signal_hook::{consts::*, flag};
        for sig in [SIGINT, SIGTERM] {
            flag::register(sig, stop.clone())?;
        }
        flag::register(SIGHUP, reload.clone())?;
    }
    let mut h = Health {
        started: now(),
        ..Default::default()
    };
    let mut monitor = PathMonitor::new(&c)?;
    let mut retry = Instant::now();
    let mut strikes = 0u32;
    let mut last_change = None;
    let mut first = true;
    let mut next = Instant::now();
    let events = events::Events::open();
    h.netlink = events.is_some();
    let mut audit = Instant::now();
    let mut dirty = true;
    let mut gate = Instant::now();
    let report = file(&c, "health");
    event("start", &c.name);
    let mut paths = c.into_paths();
    while !stop.load(Ordering::Relaxed) {
        if reload.swap(false, Ordering::Relaxed) {
            let candidate = Config::read(cfg).and_then(|v| {
                ensure!(v.name == paths[0].name, "cannot rename via reload");
                let next_monitor = PathMonitor::new(&v)?;
                reconcile(&v, path)?;
                Ok((v, next_monitor))
            });
            match candidate {
                Ok((v, next_monitor)) => {
                    paths = v.into_paths();
                    monitor = next_monitor;
                    h.adaptive = Default::default();
                    h.service = Default::default();
                    h.service_paths.clear();
                    h.clear_outage();
                    h.consecutive = 0;
                    dirty = true;
                    event("reloaded", &paths[0].name);
                    // Publish fresh service checks without waiting for the old interval.
                    retry = Instant::now();
                    next = retry;
                }
                Err(e) => event("reload_rejected", &e.to_string()),
            }
        }
        let c = &paths[0];
        if events.as_ref().is_some_and(|s| s.changed()) {
            dirty = true;
        }
        if Instant::now() < next && !(dirty && Instant::now() >= gate && Instant::now() >= retry) {
            thread::sleep(Duration::from_millis(150));
            continue;
        }
        let cycle = Instant::now();
        if cycle >= retry
            && (dirty
                || cycle >= audit
                || h.error.is_some()
                || h.backup_error.is_some()
                || (h.consecutive > 0
                    && !matches!(h.state.as_str(), "tcp_reachable" | "udp_reachable")))
        {
            dirty = false;
            h.audits += 1;
            gate = cycle + Duration::from_secs(1);
            audit = cycle + Duration::from_secs(if h.netlink { 20 } else { 4 });
            let mut errors = vec![None];
            for b in &paths[1..] {
                let applied = reconcile(b, &file(b, "json"));
                if !first && matches!(&applied, Ok(true)) {
                    h.last_recovery = now();
                    h.recoveries += 1;
                    event("recovered", &b.name);
                }
                let err = applied.err().map(|e| format!("{}: {e}", b.name));
                if h.path_errors.get(errors.len()).and_then(Option::as_ref) != err.as_ref() {
                    event("backup_state", err.as_deref().unwrap_or(&b.name));
                }
                errors.push(err);
            }
            h.backup_error = errors.iter().flatten().next().cloned();
            let was_down = h.path_errors.first().is_some_and(Option::is_some);
            h.path_errors = errors;
            match reconcile(c, path) {
                Ok(changed) => {
                    h.error = None;
                    if changed {
                        if !first {
                            h.last_recovery = now();
                            h.recoveries += 1;
                            event("recovered", &c.name)
                        } else {
                            event("applied", &c.name)
                        }
                        if last_change.is_some_and(|t: Instant| t.elapsed().as_secs() < 120) {
                            strikes = strikes.saturating_add(1)
                        } else {
                            strikes = 0
                        }
                        last_change = Some(Instant::now());
                        if strikes > 0 {
                            retry = Instant::now()
                                + Duration::from_secs(health::backoff(
                                    strikes,
                                    now() ^ std::process::id() as u64,
                                ))
                        }
                    }
                }
                Err(_) if primary_disabled(c, path).unwrap_or(false) => {
                    h.error = None;
                    h.path_errors[0] = Some(format!("{} administratively down", c.name));
                }
                Err(e) => {
                    h.error = Some(e.to_string());
                    event("reconcile_error", &e.to_string());
                    retry = Instant::now()
                        + Duration::from_secs(health::backoff(
                            strikes,
                            now() ^ std::process::id() as u64,
                        ));
                    strikes = strikes.saturating_add(1);
                }
            }
            if was_down != h.path_errors[0].is_some() {
                event(
                    "primary_state",
                    h.path_errors[0]
                        .as_deref()
                        .or(h.error.as_deref())
                        .unwrap_or(&c.name),
                );
                next = cycle;
            }
            first = false;
            h.profile.audit_ms = cycle.elapsed().as_secs_f64() * 1000.;
        }
        if cycle < next && h.error.is_none() {
            continue;
        }
        let prev = h.state.clone();
        if h.error.is_some() {
            h.checked = now();
            h.latency_ms = None;
            h.clear_outage();
            monitor.discovery = Default::default();
            h.mtu_searching.fill(false);
            h.state = "conflict_or_error".into()
        } else {
            if let Err(e) = monitor.tick(&paths, path, &mut h) {
                h.error = Some(e.to_string());
                h.state = "switch_error".into();
                event("switch_error", &e.to_string());
            }
        }
        if h.state != prev {
            event("health", &h.state)
        }
        h.profile.cycle_ms = cycle.elapsed().as_secs_f64() * 1000.;
        next = cycle
            + Duration::from_secs(if h.error.is_some() {
                c.interval.unwrap_or(4)
            } else {
                h.cadence_seconds.max(1)
            });
        save(&report, &h)?;
    }
    h.state = "stopped".into();
    save(&report, &h)?;
    event("stopped_preserving_network", &paths[0].name);
    Ok(())
}
fn execute() -> Result<()> {
    let mut args = env::args().skip(1);
    let mut cfg = PathBuf::from("/etc/grectl/gre1.toml");
    let mut machine = false;
    let mut confirm = false;
    let mut words = vec![];
    while let Some(a) = args.next() {
        match a.as_str() {
            "-c" | "--config" => cfg = args.next().context("missing file")?.into(),
            "--json" => machine = true,
            "--confirm" => confirm = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            "--version" => {
                println!("{}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            _ => words.push(a),
        }
    }
    let op = words.join(" ");
    if op.is_empty() {
        println!("{USAGE}");
        return Ok(());
    }
    if op == "resources" {
        let report = command::run("/usr/bin/grectl-tune", &["resources"], None)
            .context("packaged resource helper required")?;
        print_value(serde_json::from_str(&report)?, machine);
        return Ok(());
    }
    if op == "menu" || op == "doctor" || op == "update" {
        ensure!(
            std::process::Command::new("/usr/bin/grectl-admin")
                .arg(op)
                .status()?
                .success(),
            "packaged administration command failed"
        );
        return Ok(());
    }
    if op == "tunnel list" {
        print_value(
            json!(command::json(&["-j", "link", "show", "type", "gre"])?),
            machine,
        );
        return Ok(());
    }
    let c = Config::read(&cfg)?;
    let path = file(&c, "json");
    if op == "config backup" {
        let backup = cfg.with_extension("toml.bak");
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&backup)
            .context("backup already exists or directory inaccessible")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            out.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        std::io::copy(&mut fs::File::open(&cfg)?, &mut out)?;
        out.sync_all()?;
        print_value(json!({"backup":backup}), machine);
        return Ok(());
    }
    let result = match op.as_str() {
        "dashboard" | "dashboard --once" => {
            return telemetry::dashboard(&c, &file(&c, "health"), op.ends_with("--once"))
        }
        "history" => adaptive::read_history(&c)?,
        "profile" => {
            let h: Health = serde_json::from_slice(&fs::read(file(&c, "health"))?)?;
            json!({"active":h.active,"path_errors":h.path_errors,"outage_tcp":h.outage_tcp,"outage_udp":h.outage_udp,"mtu":h.mtu,"mtu_searching":h.mtu_searching,"service_paths":h.service_paths,"warnings":h.warnings,"hourly_ms":h.hourly_ms,"adaptive":h.adaptive,"profile":h.profile,"netlink":h.netlink,"audits":h.audits,"service":h.service,"quality":h.quality,"checked":h.checked})
        }
        "config validate" => json!({"valid":true,"tunnel":c.name,"mappings":c.mappings()?.len()}),
        "plan" => json!({"config":c,"nft_batch_for_new_table":firewall::render(&c,false)?}),
        "config reload" => {
            ensure!(
                cfg == Path::new(&format!("/etc/grectl/{}.toml", c.name)),
                "use SIGHUP for custom paths"
            );
            command::run(
                "systemctl",
                &["reload", &format!("grectl@{}.service", c.name)],
                None,
            )?;
            json!({"reload_requested":true})
        }
        "run" | "apply" | "tunnel create" | "tunnel up" | "tunnel down" | "tunnel delete" => {
            ensure!(cfg!(target_os = "linux"), "Linux required");
            let _guard = lock(&c)?;
            let _backup_guard = c
                .alternates()
                .iter()
                .map(lock)
                .collect::<Result<Vec<_>>>()?;
            match op.as_str() {
                "run" => return daemon(c, &cfg, &path),
                "tunnel down" | "tunnel delete" => {
                    ensure!(confirm, "requires --confirm");
                    delete_all(&c)?;
                    json!({"removed":true,"configuration_preserved":true})
                }
                _ => json!({"changed":reconcile_pair(&c,&path)?}),
            }
        }
        "diagnose" => {
            let info = inspect(&c)?;
            let m = info["target_mtu"].as_u64().unwrap() as u32;
            let small = probe(&c, None);
            let large = probe(&c, Some(m - 28));
            json!({"network":info,"small_rtt_ms":small.as_ref().ok(),"large_rtt_ms":large.as_ref().ok(),"small_error":small.as_ref().err().map(ToString::to_string),"large_error":large.as_ref().err().map(ToString::to_string),"possible_mtu_issue":small.is_ok()&&large.is_err()})
        }
        "status" | "tunnel inspect" => {
            json!({"network":inspect(&c).ok(),"backup":c.secondary().and_then(|b|inspect(&b).ok()),"paths":c.paths().iter().map(|p|inspect(p).ok()).collect::<Vec<_>>(),"managed":path.try_exists()?,"health":fs::read(file(&c,"health")).ok().and_then(|b|serde_json::from_slice::<Value>(&b).ok())})
        }
        "metrics" | "health" => {
            let h: Health =
                serde_json::from_slice(&fs::read(file(&c, "health")).context("no daemon report")?)?;
            let stale = now().saturating_sub(h.checked) > c.interval.unwrap_or(4) * 3 + 5;
            if op == "metrics" && !machine {
                println!("{}grectl_stale {}", h.metrics(), u8::from(stale));
                // An unavailable primary route must not suppress live backup counters.
                let links = command::json(&["-j", "-s", "link", "show"])?;
                for (i, p) in c.paths().iter().enumerate() {
                    print!(
                        "{}",
                        health::link_metrics(i, links.iter().find(|l| l["ifname"] == p.name))
                    );
                }
                return Ok(());
            }
            let v = json!({"report":h,"stale":stale});
            if op == "health" && (stale || h.state != "healthy") {
                print_value(v, machine);
                std::process::exit(2)
            }
            v
        }
        _ => bail!("unknown command\n{USAGE}"),
    };
    print_value(result, machine);
    Ok(())
}
fn main() {
    if let Err(e) = execute() {
        event("error", &format!("{e:#}"));
        std::process::exit(1)
    }
}
