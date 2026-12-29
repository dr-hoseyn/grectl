"""Print paired medians from the port benchmark JSON artifact (Python 3.9+)."""
import json
import math
from pathlib import Path
from statistics import median
import sys


def read_rate(path):
    report = json.loads(path.read_text(encoding="utf-8"))
    if report.get("error"):
        raise ValueError(f"{path.name}: {report['error']}")
    rate = float(report["end"]["sum_received"]["bits_per_second"]) / 1e6
    if not math.isfinite(rate) or rate <= 0:
        raise ValueError(f"{path.name}: invalid receiver rate")
    return rate


def series(folder, count, direction, tag):
    files = [folder / f"{count}-{i}-{tag}-{direction}.json" for i in [1,2,3]]
    if any(not f.is_file() for f in files):
        return []
    return [read_rate(p) for p in files]


def summarize(folder):
    rows = []
    for count in (1,128,1024):
        for direction in ("upload","download"):
            a,b = (series(folder,count,direction,v) for v in ("old","new"))
            delta = f"{(median(b) / median(a) - 1) * 100:+.1f}%" if a and b else "n/a"
            def column(values):
                if not values:
                    return "incomplete | n/a"
                return ", ".join(f"{r:.1f}" for r in values) + f" | {median(values):.1f}"
            rows.append(f"| {count} | {direction} | {column(a)} | {column(b)} | {delta} |")
    return "\n".join(rows)


if __name__ == "__main__":
    if len(sys.argv) != 2 or not Path(sys.argv[1]).is_dir():
        sys.exit("Usage: python3 tests/report-ports.py FOLDER")
    print("| Ports | Direction | 0.7.0 runs | Median | 0.7.1 runs | Median | Change |")
    print("|---:|---|---|---:|---|---:|---:|")
    print(summarize(Path(sys.argv[1])))
