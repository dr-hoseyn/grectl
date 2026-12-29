mod command;
mod config;
mod events;
mod firewall;
mod health;
mod mtu;
mod network;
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
  status | health | diagnose | metrics | dashboard [--once] | profile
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
    if let Some(b) = c.secondary() {
        changed |= reconcile(&b, &file(&b, "json"))?;
    }
    Ok(changed)
}
#[derive(Default)]
struct PathMonitor {
    windows: [quality::Window; 2],
    selector: quality::Selector,
    discovery: [mtu::Discovery; 2],
    sampler: telemetry::Sampler,
}
impl PathMonitor {
    fn tick(&mut self, c: &Config, path: &Path, h: &mut Health) -> Result<()> {
        let threshold = c.failures.unwrap_or(3);
        let backup = c.secondary();
        let (primary, other) = thread::scope(|scope| {
            let worker = backup
                .as_ref()
                .filter(|_| h.backup_error.is_none())
                .map(|b| scope.spawn(move || probe(b, None).ok()));
            (
                probe(c, None).ok(),
                worker.and_then(|w| w.join().ok().flatten()),
            )
        });
        h.primary_rtt = primary;
        h.backup_rtt = other;
        h.quality[0] = self.windows[0].record(primary);
        if backup.is_some() {
            h.quality[1] = self.windows[1].record(other);
            if !c.forward.is_empty() {
                h.using_backup = state(path)?.context("missing state")?.using_backup;
                if let Some(reason) = self.selector.decision(
                    h.using_backup,
                    [primary, other],
                    &h.quality,
                    threshold,
                    now(),
                ) {
                    let next = !h.using_backup;
                    switch(c, path, next)?;
                    self.selector.switched(now());
                    h.using_backup = next;
                    h.last_switch = now();
                    h.switches += 1;
                    h.switch_reason = reason.into();
                    event(
                        "path_changed",
                        &format!("{} {reason}", if next { "backup" } else { "primary" }),
                    );
                }
            }
        }
        let i = usize::from(h.using_backup);
        h.observe([primary, other][i], threshold);
        h.cadence_seconds = quality::cadence(
            c.interval.unwrap_or(4),
            &h.quality[i],
            h.latency_ms.is_none(),
        );
        // Check at most one path per cycle, leaving manual MTU values untouched.
        let slot = if backup.is_some() {
            (h.attempts as usize - 1) % 2
        } else {
            0
        };
        let selected = if slot == 0 {
            c
        } else {
            backup.as_ref().unwrap()
        };
        if let Err(e) = self.discovery[slot].check(
            selected,
            &file(selected, "json"),
            [primary, other][slot].is_some(),
        ) {
            event("mtu_probe_error", &e.to_string())
        }
        self.sampler.capture(c, h);
        Ok(())
    }
}
fn daemon(mut c: Config, cfg: &Path, path: &Path) -> Result<()> {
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
    let mut monitor = PathMonitor::default();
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
    while !stop.load(Ordering::Relaxed) {
        if reload.swap(false, Ordering::Relaxed) {
            let candidate = Config::read(cfg).and_then(|v| {
                ensure!(v.name == c.name, "cannot rename via reload");
                reconcile(&v, path)?;
                Ok(v)
            });
            match candidate {
                Ok(v) => {
                    c = v;
                    monitor = PathMonitor::default();
                    h.service = Default::default();
                    dirty = true;
                    event("reloaded", &c.name);
                    retry = Instant::now();
                }
                Err(e) => event("reload_rejected", &e.to_string()),
            }
        }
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
                || h.consecutive > 0)
        {
            dirty = false;
            h.audits += 1;
            gate = cycle + Duration::from_secs(1);
            audit = cycle + Duration::from_secs(if h.netlink { 20 } else { 4 });
            if let Some(b) = c.secondary() {
                let err = reconcile(&b, &file(&b, "json"))
                    .err()
                    .map(|e| e.to_string());
                if err != h.backup_error {
                    if let Some(e) = &err {
                        event("backup_error", e)
                    } else {
                        event("backup_restored", &b.name)
                    }
                }
                h.backup_error = err;
            }
            match reconcile(&c, path) {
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
            h.state = "conflict_or_error".into()
        } else {
            if let Err(e) = monitor.tick(&c, path, &mut h) {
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
    event("stopped_preserving_network", &c.name);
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
        "profile" => {
            let h: Health = serde_json::from_slice(&fs::read(file(&c, "health"))?)?;
            json!({"profile":h.profile,"netlink":h.netlink,"audits":h.audits,"service":h.service,"quality":h.quality,"checked":h.checked})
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
            let _backup_guard = c.secondary().as_ref().map(lock).transpose()?;
            match op.as_str() {
                "run" => return daemon(c, &cfg, &path),
                "tunnel down" | "tunnel delete" => {
                    ensure!(confirm, "requires --confirm");
                    delete(&c, &path)?;
                    if let Some(b) = c.secondary() {
                        delete(&b, &file(&b, "json"))?;
                    }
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
            json!({"network":inspect(&c).ok(),"backup":c.secondary().and_then(|b|inspect(&b).ok()),"managed":path.try_exists()?,"health":fs::read(file(&c,"health")).ok().and_then(|b|serde_json::from_slice::<Value>(&b).ok())})
        }
        "metrics" | "health" => {
            let h: Health =
                serde_json::from_slice(&fs::read(file(&c, "health")).context("no daemon report")?)?;
            let stale = now().saturating_sub(h.checked) > c.interval.unwrap_or(4) * 3 + 5;
            if op == "metrics" && !machine {
                println!("{}grectl_stale {}", h.metrics(), u8::from(stale));
                let info = inspect(&c)?;
                for direction in ["rx", "tx"] {
                    for key in ["bytes", "packets", "errors", "dropped"] {
                        if let Some(v) = info["link"]["stats64"][direction][key].as_u64() {
                            println!("grectl_{direction}_{key}_total {v}")
                        }
                    }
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
