import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("cal", "packaging/calibrate.py")
cal = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cal)


class TestCalibration(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.cfg = self.root / "gre1.toml"
        self.cfg.write_text(Path("examples/iran.toml").read_text())
        self.h = {"state":"healthy", "checked":100}
        self.health = self.root / "gre1.health"
        self.health.write_text(json.dumps(self.h))
        self.out = self.root / "gre1.capacity"
        self.path = cal.tomllib.loads(self.cfg.read_text())
        self.identity = {"boot":"a", "links":[{"ifindex":8,"mtu":1476}]}
        fake = patch.object(cal, "identity", return_value=self.identity)
        self.identify = fake.start()
        self.addCleanup(fake.stop)

    def test_health(self):
        self.assertTrue(cal.ready(self.h, 130))
        self.assertFalse(cal.ready(self.h, 131))
        self.assertFalse(cal.ready(self.h, 99))
        self.assertFalse(cal.ready(dict(self.h, profile={"conntrack_pct":90}), 100))
        self.assertFalse(cal.ready(dict(self.h, service={"paused":True}), 100))

    def test_cache(self):
        self.out.write_text(json.dumps({"time":1, "paths":[dict(self.path,gre=[1,2])], "identity":self.identity}))
        self.assertTrue(cal.fresh_survey(self.out,[self.path],self.h,1801))
        self.assertFalse(cal.fresh_survey(self.out,[self.path],dict(self.h,warnings=["loss"]),1801))
        self.assertFalse(cal.fresh_survey(self.out,[dict(self.path,peer="10.77.0.4")],self.h,10))
        self.assertFalse(cal.fresh_survey(self.out,[self.path],self.h,21601))
        self.out.write_text("invalid")
        self.assertFalse(cal.fresh_survey(self.out,[self.path],self.h,100))

    def test_incomplete_cache_and_legacy(self):
        cache = {"time":1, "paths":[self.path]}
        self.out.write_text(json.dumps(cache))
        self.assertFalse(cal.fresh_survey(self.out,[self.path],self.h,2))
        cache["identity"] = self.identity
        self.out.write_text(json.dumps(cache))
        self.assertTrue(cal.fresh_survey(self.out,[self.path],self.h,1800))
        self.assertFalse(cal.fresh_survey(self.out,[self.path],self.h,1801))
        for bad in ([True,2], [0,2], [3], [1,1e9], None):
            self.assertFalse(cal.valid_gre({"gre":bad}))

    def test_cache_identity(self):
        cache = {"time":1, "paths":[dict(self.path,gre=[1,2])], "identity":self.identity}
        self.out.write_text(json.dumps(cache))
        for changed in [dict(self.identity,boot="b"),
                        dict(self.identity,links=[dict(ifindex=9,mtu=1476)]),
                        dict(self.identity,links=[dict(ifindex=8,mtu=1400)])]:
            self.identify.return_value = changed
            self.assertFalse(cal.fresh_survey(self.out,[self.path],self.h,2))

    @patch.object(cal, "measure")
    def test_changed_during_measurement(self, measure):
        self.out.write_text("previous")
        self.identify.side_effect = [self.identity, dict(self.identity,boot="b")]
        measure.return_value = [dict(self.path, gre=[20,10])]
        with self.assertRaisesRegex(ValueError, "discarded"):
            cal.main(self.cfg, self.root, True)
        self.assertEqual(self.out.read_text(), "previous")

    @patch.object(cal, "measure")
    @patch.object(cal.subprocess, "run")
    @patch.object(cal.time, "sleep")
    @patch.object(cal.time, "time", return_value=101)
    def test_timer(self, now, sleep, validate, measure):
        measure.return_value = [dict(self.path, gre=[20,10])]
        cal.main(self.cfg, self.root)
        self.assertTrue(self.out.exists())
        cal.main(self.cfg, self.root)
        measure.assert_called_once()
        validate.assert_called_once()
        sleep.assert_called_once_with(3)

    @patch.object(cal, "measure")
    def test_disabled_and_invalid(self, measure):
        flag = self.cfg.with_suffix(".no-calibration")
        flag.touch()
        cal.main(self.cfg,self.root, True)
        flag.unlink()
        self.cfg.write_text(self.cfg.read_text().replace("gre1", "other"))
        with self.assertRaises(ValueError):
            cal.main(self.cfg,self.root, True)
        measure.assert_not_called()


unittest.main()
