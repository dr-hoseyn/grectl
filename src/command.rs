use anyhow::{bail, Context, Result};
use std::{
    io::Write,
    process::{Command, Stdio},
};
pub fn run(program: &str, args: &[&str], input: Option<&str>) -> Result<String> {
    let mut child = Command::new("timeout")
        .arg("15")
        .arg(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("start timeout")?;
    let written = input.map(|v| child.stdin.take().unwrap().write_all(v.as_bytes()));
    let result = child.wait_with_output()?;
    if !result.status.success() {
        bail!(
            "{} {} ({}): {}",
            program,
            args.join(" "),
            result.status,
            String::from_utf8_lossy(&result.stderr)
                .chars()
                .take(500)
                .collect::<String>()
        )
    }
    if let Some(w) = written {
        w?
    }
    Ok(String::from_utf8(result.stdout)?.trim().to_owned())
}
pub fn ip(a: &[&str]) -> Result<String> {
    run("ip", a, None)
}
pub fn json(a: &[&str]) -> Result<Vec<serde_json::Value>> {
    Ok(serde_json::from_str(&ip(a)?)?)
}
pub fn nft(script: &str) -> Result<()> {
    if !script.is_empty() {
        run("nft", &["-f", "-"], Some(script))?;
    }
    Ok(())
}
