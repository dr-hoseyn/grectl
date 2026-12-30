# Sourced by netns.sh. Replay actual kernel counter deltas at a fixed interval.
B apply
A apply
ip netns exec "$a" ping -c 1 -W 2 10.77.0.2
ip -n "$a" link set dev gre1 txqueuelen 1000
mkdir "$tmp/tx" "$tmp/rx"
sample_direction(){
 ip netns exec "$1" python3 - "$tmp/$2" "$2" "$3" <<'PY'
import importlib.util,sys
from pathlib import Path
from unittest.mock import patch
spec=importlib.util.spec_from_file_location("tune","packaging/tune.py")
t=importlib.util.module_from_spec(spec)
spec.loader.exec_module(t)
t.ROOT=Path(sys.argv[1])
direction=sys.argv[2]
step=int(sys.argv[3])
# Isolate queue length from driver capabilities and never write CPU masks.
with patch.object(t.time,"monotonic",return_value=10+step/50), patch.object(t,"features",return_value={}):
    result=t.hardware("auto",[0],2,4096)
expected={"gre1":[direction]} if step in (1,2) else {}
assert result==expected,(result,expected)
if direction=="tx":
    length=int(t.read(t.DEV/"gre1/tx_queue_len"))
    assert length==(1500 if step==1 else 1000),length
print("QUEUE_STEP",direction,step,result)
PY
}
ip netns exec "$b" python3 - "$tmp/ready" <<'PY' &
import socket,sys,time
from pathlib import Path
s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM)
s.bind(("10.77.0.2",32123))
Path(sys.argv[1]).touch()
s.settimeout(8)
s.recv(1024)
time.sleep(10)
PY
sink=$!
for i in {1..100}; do [[ -f $tmp/ready ]] && break; sleep .05; done
test -f "$tmp/ready"
for step in 0 1 2 3; do
 if [[ $step == 1 ]]; then
   ip netns exec "$a" python3 - <<'PY'
import socket
s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM)
for _ in range(1024):
    s.sendto(b"Q"*128,("10.77.0.2",32123))
PY
 fi
 sample_direction "$a" tx "$step"
 sample_direction "$b" rx "$step"
done
kill "$sink"
wait "$sink" || true
echo DIRECTIONAL_QUEUE_PASS

# Stop after the actual kernel write, before the helper confirms it.
ip netns exec "$a" python3 - "$tmp/tx" <<'PY'
import importlib.util,sys
from pathlib import Path
from unittest.mock import patch
spec=importlib.util.spec_from_file_location("tune","packaging/tune.py")
t=importlib.util.module_from_spec(spec)
spec.loader.exec_module(t)
t.ROOT=Path(sys.argv[1])
length=t.DEV/"gre1/tx_queue_len"
with patch.object(t,"features",return_value={}):
    for manual in (False, True):
        with patch.object(t,"queue_value",side_effect=KeyboardInterrupt):
            try:
                t.hardware("throughput",[0],2,4096)
            except KeyboardInterrupt:
                pass
            else:
                raise AssertionError("fault injection missed queue write")
        assert t.read(length)=="1500"
        if manual:
            t.subprocess.run(["ip","link","set","dev","gre1","txqueuelen","1250"],check=True)
        t.hardware("balanced",[],0,0,True)
        assert t.read(length)==("1250" if manual else "1000")
        assert not (t.ROOT/"queues.state").exists()
print("QUEUE_RECOVERY_PASS")

# A namespace-local scalar exercises the same journal as TCP settings.
# Avoid changing host-wide buffers or congestion control in this fault test.
import json
t.STATE=t.ROOT/"performance.state"
ttl=Path("/proc/sys/net/ipv4/ip_default_ttl")
initial=t.read(ttl)
first,second,manual=[str(v) for v in range(60,64) if str(v)!=initial][:3]
write=Path.write_text
for stage in ("before","after","manual"):
    state={}
    t.update(state,str(ttl),first,"test")
    def interrupt(path,value,*args,**kwargs):
        if path!=ttl:
            return write(path,value,*args,**kwargs)
        if stage!="before":
            write(path,value)
        if stage=="manual":
            write(path,manual+"\n")
        raise KeyboardInterrupt
    with patch.object(Path,"write_text",interrupt):
        try:
            t.update(state,str(ttl),second,"test")
        except KeyboardInterrupt:
            pass
        else:
            raise AssertionError("fault injection missed sysctl write")
    t.restore(json.loads(t.STATE.read_text()))
    assert t.read(ttl)==(manual if stage=="manual" else initial)
    write(ttl,initial+"\n")
print("SYSCTL_RECOVERY_PASS")
PY
