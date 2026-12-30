"""Compare the configuration work of one TCP service-check round. No networking."""
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
BASE = "6527c79f3f0434edc7b19e3d924f80410aa4f4af"  # v0.7.3

BENCH = r"""
#[allow(dead_code)]
#[path = "old_config.rs"]
mod old_config;

#[test]
fn config_work() {
    use std::hint::black_box;
    for n in [1usize, 128, 1024] {
        let mut c:Config = toml::from_str(include_str!("../examples/iran.toml")).unwrap();
        c.forward.truncate(1);
        c.forward[0].protocol = "both".into();
        c.forward[0].ports = (0..n).map(|i|(10000+i*2).to_string()).collect();
        c.forward[0].targets = None;
        c.backup = Some(crate::config::Backup{
            local:"2001:db8::1".parse().unwrap(), remote:"2001:db8::2".parse().unwrap(),
            inner:"10.77.1.1".parse().unwrap(), peer:"10.77.1.2".parse().unwrap()
        });
        c.validate().unwrap();
        let old:old_config::Config = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
        let mut sampler=Sampler::new(&c).unwrap();
        let paths=c.into_paths();
        // Five path consumers on a service-check round without a capacity file.
        // Exclude one-time setup and all filesystem, probe and packet work.
        let baseline = |cursor:usize| {
            let paths=black_box(&old).paths();
            black_box(&paths);
            for _ in 0..4 {black_box(black_box(&old).paths());}
            let maps=black_box(&old).mappings().unwrap();
            let choices:Vec<_>=maps.iter().filter(|m|m.proto=="tcp").collect();
            let total:usize=choices.iter().map(|m|usize::from(m.end-m.start)+1).sum();
            let mut slot=cursor%total;
            for m in choices {
                let width=usize::from(m.end-m.start)+1;
                if slot<width {return m.dest+slot as u16;}
                slot-=width;
            }
            unreachable!()
        };
        let mut cached = |cursor:usize| {
            for _ in 0..5 {black_box(paths.as_slice());}
            sampler.cursor=cursor;
            black_box(&sampler).target().unwrap()
        };
        for i in 0..n {assert_eq!(baseline(i),cached(i));}
        let mut results=[vec![],vec![]];
        for round in 0..11 {
            for which in [round%2,1-round%2] {
                let loops=if which==0 { (30000/n).clamp(50,3000) } else {100000};
                let start=Instant::now();
                for i in 0..loops {
                    let k=black_box(i+round*97);
                    black_box(if which==0 {baseline(k)} else {cached(k)});
                }
                results[which].push(start.elapsed().as_nanos()/loops as u128);
            }
        }
        let [before,after]=results.map(|mut v|{v.sort();v[5]});
        println!("ports={n} baseline_ns={before} cached_ns={after}");
    }
}
"""

with tempfile.TemporaryDirectory() as tmp:
    dst = Path(tmp)
    for name in ("Cargo.toml", "Cargo.lock"):
        shutil.copyfile(ROOT / name, dst / name)
    for name in ("src", "examples"):
        shutil.copytree(ROOT / name, dst / name)
    old = subprocess.check_output(["git", "show", BASE + ":src/config.rs"], cwd=ROOT)
    (dst / "src/old_config.rs").write_bytes(old)
    with (dst / "src/telemetry.rs").open("a", encoding="utf-8") as f:
        f.write(BENCH)
    subprocess.run(["cargo", "test", "--locked", "--release", "telemetry::config_work",
                    "--", "--exact", "--nocapture"], cwd=dst, check=True)
