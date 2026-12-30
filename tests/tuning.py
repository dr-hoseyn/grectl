import importlib.util
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
from types import SimpleNamespace

spec = importlib.util.spec_from_file_location("tune", "packaging/tune.py")
t = importlib.util.module_from_spec(spec)
sys.modules["fcntl"] = (
    __import__("unittest.mock", fromlist=["Mock"]).Mock()
    if sys.platform == "win32"
    else __import__("fcntl")
)
spec.loader.exec_module(t)


class Tests(unittest.TestCase):
    def test_transmit(self):
        with tempfile.TemporaryDirectory() as d:
            base = Path(d)
            dev = base / "gre1"
            dev.mkdir()
            (dev / "ifalias").write_text("grectl:gre1")
            for i in range(2):
                path = dev / "queues" / f"tx-{i}" / "xps_cpus"
                path.parent.mkdir(parents=True)
                path.write_text("0")
            self.assertEqual(list(t.transmit_targets({}, list(range(4)), base).values()), ["00000005","0000000a"])
            self.assertEqual(t.transmit_targets({}, list(range(4)), base, {"gre1_b"}), {})
            path.write_text("1")
            self.assertEqual(t.transmit_targets({}, list(range(4)), base), {})

    def test_trial(self):
        for rate, action in [(80, "reverted gro"), (110, "kept gro")]:
            rec = {"manual": [], "owned": {}}
            desired = {"gro": "on", "gso": "on"}
            rec["trial"] = t.queue_trial(rec, desired, {"gro":"off","gso":"off"}, {"rx": t.Traffic(True, 100), "tx": t.Traffic(True, 100)}, 0)
            self.assertEqual(desired, {"gro":"on"})
            rec["owned"]["gro"] = ["off","on"]
            t.queue_trial(rec, desired, {"gro":"on"}, {"rx": t.Traffic(True, rate), "tx": t.Traffic(True, 9999)}, 60)
            self.assertEqual(rec["action"], action)
            self.assertEqual("gro" in desired, rate == 110)

    def test_conntrack(self):
        with tempfile.TemporaryDirectory() as d:
            base = Path(d)
            limit = base / "nf_conntrack_max"
            self.assertEqual(t.conntrack_target({}, 8192, base), {})
            limit.write_text("65536")
            (base / "nf_conntrack_buckets").write_text("65536")
            count = base / "nf_conntrack_count"
            count.write_text("50000")
            self.assertEqual(t.conntrack_target({}, 8192, base), {})
            count.write_text("60000")
            self.assertEqual(t.conntrack_target({}, 1024, base), {})
            self.assertEqual(t.conntrack_target({}, 8192, base), {str(limit): "81920"})
            limit.write_text("66000")
            self.assertEqual(t.conntrack_target({}, 8192, base), {})

    def test_pressure(self):
        for rx, tx, drops, expected in [
            (6000000, 0, 0, {"rx"}), (0, 6000000, 0, {"tx"}),
            (3000000, 3000000, 0, set()), (1, 1, 10, {"rx", "tx"}), (1, 1, 9, set())
        ]:
            rec = {}
            t.queue_sample(rec, [0, 0, 0], 0, [0, 0], 0)
            result = t.queue_sample(rec, [rx, int(bool(drops)), max(0, drops-1)], tx, [30000, 60000], 300)
            self.assertEqual({d for d, v in result.items() if v.busy}, expected)
            self.assertEqual(result["rx"].rate, 100)
            self.assertEqual(result["tx"].rate, 200)
            self.assertAlmostEqual(sum(v.drops for v in result.values()), drops/300)

    def test_queue_upgrade(self):
        rec = dict(at=0, counts=[1, 2, 3], bytes=10)
        result = t.queue_sample(rec, [1, 2, 3], 10**10, [60, 10], 60)
        self.assertEqual(result, {"rx": t.Traffic(), "tx": t.Traffic()})
        self.assertEqual(rec["counts"], [1, 2, 3])
        self.assertEqual(rec["bytes"], 70)
        result = t.queue_sample(rec, [1, 2, 3], 10**10+1200000, [60, 70], 120)
        self.assertEqual(result["tx"], t.Traffic(True, 1, 0))

    def test_queue_reset(self):
        for counters, tx, size, now in [
            ([0, 12, 12], 100, 100, 60), ([2, 0, 20], 100, 100, 60),
            ([2, 12, 12], 0, 100, 60), ([2, 12, 12], 100, 0, 60),
            ([2, 12, 12], 100, 100, 901), ([2, 12, 12], 100, 100, 0)
        ]:
            rec = dict(at=0, counts=[1, 1, 1], direction_bytes=[5, 5], tx_packets=1)
            result = t.queue_sample(rec, counters, tx, [size, 5000], now)
            self.assertEqual(result, {"rx": t.Traffic(), "tx": t.Traffic()})
            result = t.queue_sample(rec, counters, tx+1200000, [size, 5060], now+60)
            self.assertEqual(result["tx"], t.Traffic(True, 1, 0))

    def test_sender_trial_uses_only_sender_evidence(self):
        for tx, expected in [(80, "reverted"), (110, "kept")]:
            rec = {"manual": [], "owned": {"gso": ["off", "on"]},
                   "trial": ["gso", "off", None, 100, 0, 0]}
            traffic = {"rx": t.Traffic(True, 10000, 100), "tx": t.Traffic(True, tx)}
            t.queue_trial(rec, {"gso": "on"}, {"gso": "on"}, traffic, 60)
            self.assertEqual(rec["action"], expected + " gso")

    def test_sender_trial_and_rollback(self):
        with tempfile.TemporaryDirectory() as d:
            base = Path(d)
            dev = base / "gre1"
            stats = dev / "statistics"
            stats.mkdir(parents=True)
            queue = dev / "queues/rx-0/rps_cpus"
            queue.parent.mkdir(parents=True)
            queue.write_text("0")
            (dev / "ifalias").write_text("grectl:gre1")
            (dev / "ifindex").write_text("7")
            (dev / "tx_queue_len").write_text("1000")
            for key in ["rx_packets", "rx_dropped", "tx_dropped", "rx_bytes"]:
                (stats / key).write_text("0")

            def sample(packets):
                (stats / "tx_packets").write_text(str(packets))
                (stats / "tx_bytes").write_text(str(packets * 1024))
                return t.hardware("auto", [0, 3], 2, 4096)

            original = t.read
            def read(path):
                return "boot" if path.name == "boot_id" else original(path)

            def change(args, **kwargs):
                self.assertEqual(args[:-1], ["ip", "link", "set", "dev", "gre1", "txqueuelen"])
                (dev / "tx_queue_len").write_text(args[-1])

            with patch.object(t, "DEV", base), patch.object(t, "ROOT", base), \
                 patch.object(t, "read", read), patch.object(t, "features", return_value={}), \
                 patch.object(t.time, "monotonic", side_effect=[0, 60, 120, 180, 240]), \
                 patch.object(t.subprocess, "run", side_effect=change) as run:
                self.assertFalse(sample(0))
                self.assertEqual(sample(1200000), {"gre1": ["tx"]})
                self.assertEqual(int(queue.read_text(), 16), 0)
                self.assertEqual((dev / "tx_queue_len").read_text(), "1500")
                self.assertTrue(sample(2400000))
                self.assertEqual(int(queue.read_text(), 16), 0)
                self.assertEqual((dev / "tx_queue_len").read_text(), "1000")
                self.assertIn("reverted txqueuelen", (base / "queues.state").read_text())
                self.assertTrue(sample(2400000))
                self.assertFalse(sample(2400000))
                self.assertEqual(run.call_count, 2)

    def test_pending_queue_write(self):
        for observed, expected in [("1500", ["1000", "1500"]), ("2048", ["1000", "2048"]),
                                   ("1200", None)]:
            rec = {"owned": {"txqueuelen": ["1000", "1500"]}, "manual": [],
                   "writing": ["txqueuelen", "1500", "2048", True, None]}
            with self.assertRaises(OSError):
                t.finish_queue_write(rec, {})
            t.finish_queue_write(rec, {"txqueuelen": observed})
            self.assertEqual(rec["owned"].get("txqueuelen"), expected)
            self.assertEqual("txqueuelen" in rec["manual"], expected is None)
            self.assertNotIn("writing", rec)

    def test_crash_after_queue_write(self):
        with tempfile.TemporaryDirectory() as d:
            base = Path(d)
            dev = base / "gre1"
            queue = dev / "queues/rx-0/rps_cpus"
            queue.parent.mkdir(parents=True)
            queue.write_text("0")
            (dev / "ifalias").write_text("grectl:gre1")
            (dev / "ifindex").write_text("42")
            length = dev / "tx_queue_len"
            length.write_text("1000")
            stats = dev / "statistics"
            stats.mkdir()
            for field in ("rx_packets", "tx_packets", "rx_dropped", "tx_dropped", "rx_bytes", "tx_bytes"):
                (stats / field).write_text("0")
            journal = base / "queues.state"
            original = t.read

            def read(path):
                return "boot" if path.name == "boot_id" else original(path)

            def interrupt(args, **kwargs):
                self.assertEqual(json.loads(journal.read_text())["gre1"]["writing"][2], args[-1])
                length.write_text(args[-1])
                raise KeyboardInterrupt

            with patch.object(t, "DEV", base), patch.object(t, "ROOT", base), \
                 patch.object(t, "read", read), patch.object(t, "features", return_value={}), \
                 patch.object(t.subprocess, "run", side_effect=interrupt):
                with self.assertRaises(KeyboardInterrupt):
                    t.hardware("throughput", [0], 2, 4096)
                self.assertEqual(length.read_text(), "1500")
                (stats / "rx_bytes").unlink()
                t.hardware("auto", [0], 2, 4096)
                self.assertIn("writing", json.loads(journal.read_text())["gre1"])
                queue.unlink()
                with self.assertRaisesRegex(SystemExit, "Queue restore incomplete"):
                    t.hardware("balanced", [], 0, 0, True)
                self.assertTrue(journal.exists())
                queue.write_text("0")
                with self.assertRaises(KeyboardInterrupt):
                    t.hardware("balanced", [], 0, 0, True)
                self.assertEqual(length.read_text(), "1000")
                t.hardware("balanced", [], 0, 0, True)
                self.assertFalse(journal.exists())

    def test_udp(self):
        with tempfile.TemporaryDirectory() as d:
            base = Path(d)
            (base / "udp_rmem_min").write_text("4096")
            (base / "udp_wmem_min").write_text("65536")
            self.assertEqual(t.udp_limits({}, 8192, False, base), {})
            self.assertEqual(
                t.udp_limits({}, 8192, True, base), {str(base / "udp_rmem_min"): "16384"}
            )
            self.assertEqual(t.steer([0, 1, 2], {0: 96, 1: 50, 2: 5}), [1, 2])
            self.assertEqual(t.steer([0, 1], {0: 96, 1: 5}), [0, 1])

    def test_auto(self):
        self.assertEqual(t.limits("auto", 8, 8192), 32)
        self.assertEqual(t.limits("auto", 8, 4096), 16)
        self.assertEqual(t.limits("auto", 8, 2048), 8)
        self.assertEqual(t.limits("auto", 4, 8192), 16)
        self.assertEqual(t.limits("balanced", 16, 8192), 0)
        self.assertEqual(t.mask(range(8)), "000000ff")
        self.assertEqual(t.mask([0, 33]), "00000002,00000001")

    def test_cgroup(self):
        with tempfile.TemporaryDirectory() as d:
            base = Path(d)
            group = base / "slice" / "service"
            group.mkdir(parents=True)
            (group / "cpu.max").write_text("max 100000")
            (group.parent / "cpu.max").write_text("150000 100000")
            (group / "memory.max").write_text(str(2048 * 1048576))
            self.assertEqual(t.budget(range(16), 32768, "0::/slice/service", base), (1.5, 2048))
            self.assertEqual(t.limits("auto", 0.5, 1024), 0)
            self.assertEqual(t.limits("auto", 2, 8192), 8)

    def test_sparse_cores(self):
        def samples(ids, loads):
            return t.cpu_loads({"adaptive": {"core_ids": ids, "cores": loads}})
        loads = samples([0, 2, 7], [25, 100, 8])
        self.assertEqual(t.steer([0, 2, 7, 9], loads), [0, 7, 9])
        self.assertEqual(t.steer([2, 7, 9], loads), [2, 7, 9])
        self.assertEqual(samples([0, 2], [11]), {})
        self.assertEqual(samples([2, 2], [11, 12]), {})
        self.assertEqual(samples([2], [float("nan")]), {})
        self.assertEqual(t.cpu_loads({"adaptive": {"cores": [100, 0]}}), {})

    def test_memory_high(self):
        with tempfile.TemporaryDirectory() as d:
            base = Path(d)
            group = base / "slice" / "unit"
            group.mkdir(parents=True)
            (group.parent / "memory.high").write_text(str(1024 << 20))
            (group / "memory.high").write_text("max")
            (group / "memory.max").write_text(str(4096 << 20))
            (group / "cpu.max").write_text("850000 100000")
            report = t.resource_limits([0, 2, 7], 16384, "0::/slice/unit", base)
            self.assertEqual(report["quota_cores"], 8.5)
            self.assertEqual(report["cpu_budget"], 3)
            self.assertEqual(report["memory_max_mib"], 4096)
            self.assertEqual(report["effective_ram_mib"], 1024)
            self.assertEqual(t.limits("auto", 3, report["effective_ram_mib"]), 0)
            (group / "memory.max").write_text(str(512 << 20))
            self.assertEqual(t.budget([2, 7], 16384, "0::/slice/unit", base), (2, 512))

    def test_snapshot_without_writes(self):
        with tempfile.TemporaryDirectory() as d, patch.object(t, "ROOT", Path(d)):
            src = Path(d) / "gre1.health"
            sample = {"checked": 90, "adaptive": {"core_ids": [2, 7, 10], "cores": [95, 4, 12]}}
            src.write_text(json.dumps(sample))
            limits = t.resource_limits([2, 7, 10], 8192, "")
            with (patch.object(t, "resources", return_value=limits),
                  patch.object(t.time, "time", return_value=100),
                  patch.object(t, "available", return_value=True),
                  patch.object(t, "read", return_value="bbr"),
                  patch.object(t, "save", side_effect=AssertionError),
                  patch.object(t.subprocess, "run", side_effect=AssertionError)):
                report = t.resource_report()
                self.assertEqual(report["auto_steering_candidates"], [7, 10])
                self.assertEqual(report["auto_base_buffer_mib"], 8)
                for checked in [10, 101]:
                    sample["checked"] = checked
                    src.write_text(json.dumps(sample))
                    self.assertEqual(t.recent_health(), {})
            self.assertEqual(list(Path(d).iterdir()), [src])

    def test_legacy(self):
        with tempfile.TemporaryDirectory() as d:
            base = Path(d)
            (base / "memory").mkdir()
            (base / "cpu").mkdir()
            (base / "memory" / "memory.limit_in_bytes").write_text(str(1024 * 1048576))
            (base / "cpu" / "cpu.cfs_quota_us").write_text("200000")
            (base / "cpu" / "cpu.cfs_period_us").write_text("100000")
            self.assertEqual(t.budget(range(16), 32768, "2:cpu:/\n1:memory:/", base), (2, 1024))

    def test_interrupted_tuning_retains_completed_writes(self):
        with tempfile.TemporaryDirectory() as d, patch.object(t, "STATE", Path(d) / "state"):
            cc = Path(d) / "cc"
            cc.write_text("cubic")
            t.update({}, str(cc), "bbr", "boot-a")
            saved = json.loads(t.STATE.read_text())
            saved["unrelated"] = {"boot": "boot-b"}
            saved["legacy"] = {}
            recovered = t.current_boot(saved, "boot-a")
            self.assertEqual(list(recovered), [str(cc)])
            self.assertEqual(t.current_boot(saved, "boot-c"), {})
            t.restore(recovered)
            self.assertEqual(t.read(cc), "cubic")

    def test_interrupted_second_update(self):
        for phase in ("before", "after", "operator"):
            with self.subTest(phase=phase), tempfile.TemporaryDirectory() as d, \
                 patch.object(t, "STATE", Path(d) / "state"):
                path = Path(d) / "tcp_wmem"
                key = str(path)
                path.write_text("1 2 3")
                state = {}
                t.update(state, key, "1 2 4", "a")
                write = Path.write_text

                def interrupt(target, value, *args, **kwargs):
                    if target != path:
                        return write(target, value, *args, **kwargs)
                    if phase != "before":
                        write(target, value)
                    if phase == "operator":
                        write(target, "1 2 9")
                    raise KeyboardInterrupt

                with patch.object(Path, "write_text", interrupt), self.assertRaises(KeyboardInterrupt):
                    t.update(state, key, "1 2 5", "a")
                disk = json.loads(t.STATE.read_text())
                self.assertEqual(disk[key]["before"], "1 2 4")
                t.restore(disk)
                self.assertEqual(t.read(path), "1 2 9" if phase == "operator" else "1 2 3")

    def test_failed_readback_after_write(self):
        with tempfile.TemporaryDirectory() as d, patch.object(t, "STATE", Path(d) / "state"):
            path = Path(d) / "cc"
            path.write_text("cubic")
            with patch.object(t, "read", side_effect=["cubic", "cubic", OSError("readback")]), \
                 self.assertRaisesRegex(OSError, "readback"):
                t.update({}, str(path), "bbr", "a")
            self.assertEqual(t.read(path), "bbr")
            disk = json.loads(t.STATE.read_text())
            t.restore(disk)
            self.assertEqual(t.read(path), "cubic")

    def test_restore_retry_missing_xps_and_recreated_device(self):
        with tempfile.TemporaryDirectory() as d, patch.object(t, "STATE", Path(d) / "state"):
            base = Path(d) / "gre1"
            path = base / "queues/tx-0/xps_cpus"
            path.parent.mkdir(parents=True)
            idx = base / "ifindex"
            idx.write_text("1")
            path.write_text("0")
            state = {}
            t.update(state, str(path), "1", "boot")
            path.unlink()
            with self.assertRaisesRegex(SystemExit, "Restore incomplete"):
                t.restore(state)
            self.assertIn(str(path), json.loads(t.STATE.read_text()))
            idx.write_text("2")
            path.write_text("1")
            t.restore(state)
            self.assertEqual(t.read(path), "1")
            self.assertFalse(state)

    def test_unconfirmed_restore_retry(self):
        with tempfile.TemporaryDirectory() as d, patch.object(t, "STATE", Path(d) / "state"):
            path = Path(d) / "cc"
            path.write_text("cubic")
            state = {}
            t.update(state, str(path), "bbr", "a")
            with patch.object(t, "read", side_effect=["bbr", "bbr"]), self.assertRaises(SystemExit):
                t.restore(state)
            self.assertIn(str(path), json.loads(t.STATE.read_text()))
            t.restore(state)
            self.assertFalse(state)
            self.assertEqual(t.read(path), "cubic")

    def test_restore_and_operator_changes(self):
        with tempfile.TemporaryDirectory() as d:
            t.STATE = Path(d) / "state"
            cc = Path(d) / "cc"
            cc.write_text("cubic")
            state = {}
            t.update(state, str(cc), "bbr", "boot-a")
            t.update(state, str(cc), "bbr", "boot-a")
            t.restore(state)
            self.assertEqual(t.read(cc), "cubic")
            t.update(state, str(cc), "bbr", "boot-a")
            cc.write_text("reno")
            t.update(state, str(cc), "bbr", "boot-a")
            t.restore(state)
            self.assertEqual(t.read(cc), "reno")

    def simulate(self, correct):
        installed = []

        def run(argv, **kwargs):
            cmd = argv[0]
            rc = int(cmd in ("dpkg-query", "modinfo", "systemd-detect-virt"))
            output = ""
            if argv[:2] == ["apt-get", "download"]:
                (Path(kwargs["cwd"]) / "test.deb").touch()
            if cmd == "dpkg-deb":
                output = (
                    "./usr/lib/modules/"
                    + ("6.8-test" if correct else "6.7-old")
                    + "/kernel/net/ipv4/tcp_bbr.ko.zst"
                )
            if argv[:2] == ["apt-get", "install"]:
                installed.append(argv)
            return SimpleNamespace(returncode=rc, stdout=output)

        with (
            patch.object(t, "load_bbr", side_effect=[False, True]),
            patch.object(
                t.os, "uname", create=True, return_value=SimpleNamespace(release="6.8-test")
            ),
            patch.object(t.subprocess, "run", side_effect=run),
        ):
            self.assertEqual(t.install_bbr(), correct)
            self.assertEqual(len(installed), int(correct))
            if correct:
                self.assertIn("--no-remove", installed[0])

    def test_missing_module(self):
        self.simulate(True)

    def test_wrong_kernel(self):
        self.simulate(False)

    def test_existing_bbr(self):
        with (
            patch.object(t, "load_bbr", return_value=True),
            patch.object(t.subprocess, "run") as run,
        ):
            self.assertTrue(t.install_bbr())
            run.assert_not_called()


unittest.main()
