mod command;
mod config;
mod firewall;
mod health;
mod network;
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
  status | health | diagnose | metrics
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
    let mut retry = Instant::now();
    let mut strikes = 0u32;
    let mut last_change = None;
    let mut first = true;
    let mut next = Instant::now();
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
                    event("reloaded", &c.name);
                    retry = Instant::now();
                }
                Err(e) => event("reload_rejected", &e.to_string()),
            }
        }
        if Instant::now() < next {
            thread::sleep(Duration::from_millis(150));
            continue;
        }
        next = Instant::now() + Duration::from_secs(c.interval.unwrap_or(4));
        if Instant::now() >= retry {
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
        }
        let prev = h.state.clone();
        if h.error.is_some() {
            h.checked = now();
            h.latency_ms = None;
            h.state = "conflict_or_error".into()
        } else {
            h.observe(probe(&c, None).ok(), c.failures.unwrap_or(3));
        }
        if h.state != prev {
            event("health", &h.state)
        }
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
            match op.as_str() {
                "run" => return daemon(c, &cfg, &path),
                "tunnel down" | "tunnel delete" => {
                    ensure!(confirm, "requires --confirm");
                    delete(&c, &path)?;
                    json!({"removed":true,"configuration_preserved":true})
                }
                _ => json!({"changed":reconcile(&c,&path)?}),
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
            json!({"network":inspect(&c)?,"managed":path.try_exists()?,"health":fs::read(file(&c,"health")).ok().and_then(|b|serde_json::from_slice::<Value>(&b).ok())})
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
