import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch, Mock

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

    def receive(self, events):
        current = 0.
        sock = Mock()
        stream = iter(events)
        def read(buf, limit):
            nonlocal current
            delay, n = next(stream)
            current += delay
            if n is None:
                raise cal.socket.timeout
            self.assertLessEqual(n, limit)
            return n
        sock.recv_into.side_effect = read
        with patch.object(cal, "clock", side_effect=lambda: current):
            result = cal.receive(sock)
        sock.settimeout.assert_called_with(3)
        return result

    def test_reverse_turnaround_excluded(self):
        for delay in (0, .1, .6):
            for chunk in (1, 4096, 65536):
                events = [(delay,chunk)] + [(.05,50000)] * 10 + [(.2,0)]
                self.assertEqual(self.receive(events), 8.)

    def test_incomplete_measurements(self):
        for events in [[(0.,0)], [(.1,65536),(.01,0)], [(0.,1),(.4,100),(.1,0)],
                       [(0.,1),(.1,65536),(.1,0)], [(0.,10),(.3,50000),(1.2,None)],
                       [(0.,1),(.5,50000),(1.1,50000)]]:
            self.assertEqual(self.receive(events), 0.)

    def test_byte_cap_and_minimum_interval(self):
        self.assertEqual(self.receive([(0.,65536)]*64),
                         round((cal.LIMIT-65536)*8e-6/.001,4))
        self.assertEqual(self.receive([(.01,65536)]*64), 52.4288)

    @patch.object(cal.socket, "TCP_INFO", 11, create=True)
    def test_upload_retransmits(self):
        sock = Mock()
        sock.getsockopt.return_value = bytes(104)
        self.assertIsNone(cal.upload_retransmits(sock))
        buf = bytearray(160)
        cal.struct.pack_into("=I",buf,100,5)
        cal.struct.pack_into("=I",buf,156,100)
        sock.getsockopt.return_value = buf
        self.assertEqual(cal.upload_retransmits(sock),5.)

    def test_closed_send_socket(self):
        sock = Mock()
        sock.send.return_value = 0
        with self.assertRaises(OSError):
            cal.send(sock)
        sock.send.assert_called_once()

    def test_health(self):
        self.assertTrue(cal.ready(self.h, 130))
        self.assertFalse(cal.ready(self.h, 131))
        self.assertFalse(cal.ready(self.h, 99))
        self.assertFalse(cal.ready(dict(self.h, profile={"conntrack_pct":90}), 100))
        self.assertFalse(cal.ready(dict(self.h, service={"paused":True}), 100))

    def test_service_stamp(self):
        stamp = cal.service_stamp([self.path])
        self.assertEqual(len(stamp), 16)
        self.assertEqual(stamp, cal.service_stamp([self.path]))
        self.identify.return_value = {"boot":"b","links":[{"ifindex":8,"mtu":1476}]}
        self.assertNotEqual(stamp, cal.service_stamp([self.path]))

    def test_marker_framing(self):
        for data in (b"", b"I", b"ID01x", b"FAIL", b"ID01"+bytes(16)):
            source, target = cal.socket.socketpair()
            with source, target:
                source.sendall(data)
                source.shutdown(cal.socket.SHUT_WR)
                if not data:
                    self.assertIsNone(cal.read_stamp(target, legacy=True))
                    with self.assertRaises(OSError):
                        cal.read_stamp(target)
                elif len(data)==20:
                    self.assertEqual(cal.read_stamp(target), "00"*16)
                else:
                    with self.assertRaises(OSError):
                        cal.read_stamp(target, legacy=True)

    @patch.object(cal.socket, "create_connection")
    def test_peer_refresh(self, connect):
        snapshot = {"peer_stamp":"ab"*16}
        for mode in ("same","different","newer","offline"):
            self.out.write_text(json.dumps(snapshot))
            if mode=="newer":
                self.out.write_text(json.dumps(dict(snapshot,time=500)))
            if mode=="offline":
                connect.side_effect=TimeoutError
                with self.assertRaises(TimeoutError):
                    cal.check_peer(self.path,self.out,snapshot)
            else:
                server,client=cal.socket.socketpair()
                with server:
                    connect.return_value=client
                    server.sendall(b"ID01"+bytes.fromhex(("ab" if mode=="same" else "cd")*16))
                    self.assertEqual(cal.check_peer(self.path,self.out,snapshot),mode=="different")
                    self.assertEqual(server.recv(5),b"GREID")
            self.assertEqual(self.out.exists(), mode!="different")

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
        measure.return_value = [dict(self.path, gre=[20,10])], "ab"*16
        with self.assertRaisesRegex(ValueError, "discarded"):
            cal.main(self.cfg, self.root, True)
        self.assertEqual(self.out.read_text(), "previous")

    @patch.object(cal, "measure")
    @patch.object(cal.subprocess, "run")
    @patch.object(cal.time, "sleep")
    @patch.object(cal.time, "time", return_value=101)
    def test_timer(self, now, sleep, validate, measure):
        measure.return_value = [dict(self.path, gre=[20,10])], "ab"*16
        cal.main(self.cfg, self.root)
        self.assertTrue(self.out.exists())
        cal.main(self.cfg, self.root)
        measure.assert_called_once()
        validate.assert_called_once()
        sleep.assert_called_once_with(3)

    @patch.object(cal, "measure")
    @patch.object(cal, "check_peer")
    @patch.object(cal.subprocess, "run")
    @patch.object(cal.time, "sleep")
    @patch.object(cal.time, "time", return_value=1001)
    def test_peer_timer(self, now, sleep, validate, check, measure):
        self.health.write_text(json.dumps(dict(self.h, checked=1000)))
        sample = dict(time=702, identity=self.identity, peer_stamp="01"*16,
                      paths=[dict(self.path,gre=[10,20])])
        self.out.write_text(json.dumps(sample))
        cal.main(self.cfg, self.root)
        check.assert_not_called()
        sample["time"]=701
        self.out.write_text(json.dumps(sample))
        cal.main(self.cfg, self.root)
        check.assert_called_once_with(self.path,self.out,sample)
        self.assertFalse(self.out.with_suffix(".attempt").exists())
        self.out.with_suffix(".peer-check").touch()
        with patch.object(cal.time, "time", return_value=self.out.with_suffix(".peer-check").stat().st_mtime+60):
            self.health.write_text(json.dumps(dict(self.h,checked=int(cal.time.time()))))
            sample["time"]=int(cal.time.time())-600
            self.out.write_text(json.dumps(sample))
            cal.main(self.cfg,self.root)
        check.assert_called_once()
        measure.assert_not_called()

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
