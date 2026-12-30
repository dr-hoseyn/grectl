"""Exercise change transactions without touching system services."""

import sys
import tempfile
import importlib.util
import unittest
from pathlib import Path
from unittest.mock import patch, Mock

if sys.platform == "win32":
    sys.modules["fcntl"] = Mock()
spec = importlib.util.spec_from_file_location("adm", "packaging/admin.py")
adm = importlib.util.module_from_spec(spec)
spec.loader.exec_module(adm)


class Tests(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        adm.root = Path(d.name)
        adm.cfg = adm.root / "gre1.toml"
        adm.saved = adm.root / "gre1.good"
        (adm.root / "gre1.setup").touch()
        self.old = Path("examples/iran.toml").read_bytes()
        self.new = self.old.replace(b"8443", b"8444")
        adm.cfg.write_bytes(self.old)
        clock = patch.object(adm, "time")
        self.clock = clock.start()
        self.addCleanup(clock.stop)
        self.clock.time.return_value = 1000
        self.h = {
            "checked": 1000,
            "state": "healthy",
            "service": {"ok": True, "checked": 1000},
        }
        for name, value in [("health", self.h), ("matches", True), ("call", None)]:
            p = patch.object(adm, name, return_value=value)
            p.start()
            self.addCleanup(p.stop)
        def tick(seconds):
            self.clock.time.return_value += seconds
            self.h["checked"] = self.clock.time.return_value
            self.h["service"]["checked"] = self.clock.time.return_value
        self.clock.sleep.side_effect = tick

    def test_expired_or_future_health(self):
        for timestamp in (930, 1001):
            self.h["checked"] = timestamp
            with self.assertRaisesRegex(ValueError, "healthy"):
                adm.apply_candidate(self.old, self.new)
            self.assertEqual(adm.cfg.read_bytes(), self.old)
            self.assertFalse(adm.saved.exists())

    def test_single_snapshot_per_decision(self):
        adm.apply_candidate(self.old, self.new)
        self.assertEqual(adm.health.call_count, 2)


    def test_connections(self):
        config = {"inner":"10.77.0.2","peer":"10.77.0.1",
                  "backup":{"inner":"10.77.1.2","peer":"10.77.1.1"}}
        lines = [
            "0 0 10.77.0.2:443 10.77.0.1:38000",
            "    bbr wscale:7,7 rtt:40/2",
            "ESTAB 0 4 10.77.0.2:443 10.77.1.1:38001 cubic rtt:50/2",
            "0 0 192.0.2.1:22 10.77.0.1:38000",
            "    reno rtt:30/1",
            "0 0 10.77.0.2:443 203.0.113.1:38002",
            "    bbr rtt:40/1",
            "0 0 10.77.0.2:443 10.77.0.1:38003",
            "    rtt:50/2",
        ]
        self.assertEqual(adm.connection_algorithms(config,lines),
                         {0:{"bbr":1,"unidentified":1},1:{"cubic":1}})
        self.assertEqual(adm.connection_algorithms(dict(config,forward=[{}]),lines),{})

    def test_update_rollback(self):
        old = adm.root / "old.deb"
        new = adm.root / "new.deb"
        old.write_bytes(b"old")
        new.write_bytes(b"new")
        with (
            patch.object(adm, "get", side_effect=["0.7.12", "grectl", "grectl", "0.7.12", "0.7.13"]),
            patch.object(
                adm, "verify_service", side_effect=[RuntimeError("new failed"), None]
            ) as healthcheck,
        ):
            with self.assertRaises(RuntimeError):
                adm.transaction(new, old)
            self.assertEqual([x.args[0] for x in healthcheck.call_args_list], ["0.7.13", "0.7.12"])
        self.assertIn("--allow-downgrades", adm.call.call_args.args)
        self.assertEqual((adm.root / "upgrade" / "gre1.toml").read_bytes(), self.old)
        self.assertEqual((adm.root / "upgrade" / "previous.deb").read_bytes(), b"old")

    def test_apply_and_backup(self):
        adm.apply_candidate(self.old, self.new)
        self.assertEqual(adm.cfg.read_bytes(), self.new)
        self.assertEqual(adm.saved.read_bytes(), self.old)

    def test_service_rollback(self):
        self.h["service"]["ok"] = False
        with self.assertRaises(ValueError):
            adm.apply_candidate(self.old, self.new)
        self.assertEqual(adm.cfg.read_bytes(), self.old)
        adm.call.assert_called_with("systemctl", "restart", adm.unit)

    def test_preserve_manual(self):
        adm.cfg.write_bytes(self.old + b"\n")
        with self.assertRaises(ValueError):
            adm.apply_candidate(self.old, self.new)
        self.assertEqual(adm.cfg.read_bytes(), self.old + b"\n")

    def test_render(self):
        s = adm.tomllib.loads(self.old.decode())
        s.update(
            backup={
                "local": "192.0.2.1",
                "remote": "192.0.2.3",
                "inner": "10.77.1.1",
                "peer": "10.77.1.2",
            },
            backups=[
                {
                    "local": "2001:db8::1",
                    "remote": "2001:db8::2",
                    "inner": "10.77.2.1",
                    "peer": "10.77.2.2",
                }
            ],
        )
        self.assertEqual(adm.tomllib.loads(adm.get_json_config(s).decode()), s)


unittest.main()
