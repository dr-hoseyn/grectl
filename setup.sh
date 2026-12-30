#!/usr/bin/env bash
# Local package configuration. Pass "iran" or "foreign". Missing settings use /dev/tty.
set -Eeuo pipefail
umask 077
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
role=${1:-}
case "$role" in
 iran|foreign|upgrade|tune|remove) shift;;
 *) echo 'Usage: grectl-setup iran|foreign|upgrade|tune|remove [--profile auto|balanced|throughput] [--no-bbr] [--mode gre|fou|auto] [--fou-port N] [--fou-rate-mbps N|--fou-max-mbps N] [--backup-mode gre|fou] [--ingress-ipv4 IP] [--peer IP] [--local IP] [--backup IP] [--backup-local IP] [--ports tcp:443:8443,both:8000-8100] [--ssh-port N] [--print]' >&2; exit 2;;
esac
profile=auto bbr=on restore_forwarding=0 balance=off echo_port=
mode=gre backup_mode= fou_port=4754 fou_rate= fou_max= ingress_ipv4=
peer= local_ip= backup= backup_local= ports= ssh_port= print=0
while (($#)); do
 case "$1" in
 --restore-forwarding) restore_forwarding=1; shift; continue;;
 --profile) profile=$2;;
 --balance) balance=on; shift; continue;;
 --udp-echo-port) echo_port=$2;;
 --no-bbr) bbr=off; shift; continue;;
 --print) print=1; shift; continue;;
 --mode) mode=$2;;
 --fou-port) fou_port=$2;;
 --fou-rate-mbps) fou_rate=$2;;
 --fou-max-mbps) fou_max=$2;;
 --backup-mode) backup_mode=$2;;
 --ingress-ipv4) ingress_ipv4=$2;;
 --peer) peer=$2;;
 --local) local_ip=$2;;
 --backup) backup=$2;;
 --backup-local) backup_local=$2;;
 --ports) ports=$2;;
 --ssh-port) ssh_port=$2;;
 *) echo "Unknown option $1" >&2; exit 2;;
 esac
 shift 2
done
die(){ echo "$*" >&2; exit 1; }
case "$profile" in auto|balanced|throughput) ;; *) die 'Invalid performance profile';; esac
if [[ $role == tune && $print == 1 ]]; then die 'Use grectl-tune status to see active settings'; fi
if (( ! print )); then
 [[ $EUID == 0 && -d /run/systemd/system ]] || die 'Run with sudo on a systemd server'
 [[ $(uname -m) == x86_64 ]] || die 'Prebuilt package requires Linux x86_64'
 for f in /usr/local/bin/grectl /usr/local/bin/grectl-tune /etc/systemd/system/grectl@.service /etc/systemd/system/grectl-performance.service /etc/systemd/system/grectl-refresh.timer /etc/systemd/system/grectl-refresh.service; do
  [[ ! -e $f ]] || die "Legacy or customized installation at $f. See migration guide."
 done
 export DEBIAN_FRONTEND=noninteractive
 exec 9>/run/grectl-install.lock
 flock -n 9 || die 'Another setup is running'
fi
ask(){ printf '%s' "$1" >/dev/tty; IFS= read -r "$2" </dev/tty; }
config=/etc/grectl/gre1.toml
sysfile=/etc/sysctl.d/91-grectl-gre1.conf
unit=grectl@gre1.service
record=/var/lib/grectl/gre1.setup
if [[ $role == upgrade ]]; then
 [[ $print == 0 && -f $record && -f $config ]] || die 'Upgrade needs an existing packaged setup'
 /usr/bin/grectl config validate
 systemctl daemon-reload
 systemctl restart "$unit"
 sleep 2
 systemctl is-active --quiet "$unit"
 /usr/bin/grectl status
 exit 0
fi
if [[ $role == remove ]]; then
 (( ! print )) || die 'remove cannot be combined with --print'
 [[ -f $record ]] || die "No packaged gre1 setup to remove"
 echo "Stopping gre1 and restoring tracked tuning. Modified files are preserved."
 systemctl disable --now "$unit"
 /usr/bin/grectl -c "$config" tunnel delete --confirm
 systemctl disable --now grectl-refresh.timer grectl-performance.service
 systemctl stop grectl-refresh.service
 /usr/bin/grectl-tune restore
 if [[ -f $record.forward ]]; then
  if (( restore_forwarding )); then
   cmp -s "$record.forward" "$sysfile" || die "Forwarding configuration changed. Review $sysfile"
   sysctl -qw net.ipv4.ip_forward=0
   rm -f "$sysfile" "$record.forward"
  else
   echo "Host-wide forwarding preserved. Review $sysfile before disabling it."
  fi
 fi
 if cmp -s "$record" "$config"; then rm -f "$config"; else echo "Preserved modified $config"; fi
 rm -f "$record" /var/lib/grectl/gre1.health /var/lib/grectl/gre1.hours /var/lib/grectl/gre1.good /var/lib/grectl/gre1.capacity /var/lib/grectl/gre1.attempt
 exit 0
fi
setup_performance(){
 local helper=/usr/bin/grectl-tune
 echo "System-wide TCP settings: profile=$profile BBR=$bbr. A matching module package may be installed."
 systemctl daemon-reload
 systemctl enable grectl-performance.service
 if [[ $bbr == on ]]; then "$helper" install-bbr </dev/null; fi
 "$helper" "$profile" "$bbr"
 systemctl enable --now grectl-refresh.timer
 systemctl restart grectl-refresh.timer
 "$helper" status
}
if [[ $role == tune ]]; then
 [[ -x /usr/bin/grectl && -f /etc/grectl/gre1.toml && -f $record ]] || die 'Install grectl first'
 setup_performance
 exit 0
fi
if [[ -z $peer ]]; then
 ask 'Other server primary IPv4 or IPv6: ' peer
 ask "Transport gre/fou/auto (Enter for $mode): " choice
 mode=${choice:-$mode}
 ask 'Backup peer IPs, comma-separated (Enter to skip): ' backup
fi
if [[ $role == iran && -z $ports ]]; then
 ask 'Forward rules (example tcp:443:8443,both:8000-8100): ' ports
fi
if [[ $role == iran && -z $ssh_port ]]; then
 ssh_info=${SSH_CONNECTION:-}
 ssh_port=${ssh_info##* }
 ssh_port=${ssh_port:-22}
fi
render(){
 python3 - "$role" "$local_ip" "$peer" "$backup_local" "$backup" "$ports" "$ssh_port" "$balance" "$echo_port" "$mode" "$backup_mode" "$fou_port" "$ingress_ipv4" "$fou_rate" "$fou_max" <<'PY'
import ipaddress as ip, json, re, subprocess, sys
role, local, peer, bl, br, ports, ssh, balance, echo_port, mode, backup_mode, fou_port, ingress, fou_rate, fou_max = sys.argv[1:]
def check(ok, message):
    if not ok:
        sys.exit(message)
def pair(a, b, primary=False):
    remote = ip.ip_address(b)

    if not a:
        r = json.loads(subprocess.check_output(["ip","-j","route","get",str(remote)]))[0]
        a = r.get("prefsrc") or r.get("src")
        check(a, "Supply the local address explicitly")
    local = ip.ip_address(a)
    check(local.version==remote.version and local != remote, "Invalid local/remote pair")
    for x in (local,remote):
        check(not (x.is_multicast or x.is_loopback or x.is_unspecified or x.is_link_local or "%" in str(x)), "Unusable endpoint")
    return local, remote
check(not bl or br, "Missing backup peer")
check(mode in ("gre","fou","auto"),"Expected gre, fou or auto")
check(not backup_mode or (br and backup_mode in ("gre","fou")),"Expected gre or fou with a backup")
check(fou_port.isdecimal() and 0<int(fou_port)<=65535,"Invalid FOU port")
if fou_max:
    check(not fou_rate and (mode in ("auto","fou") or backup_mode=="fou"),"Adaptive ceiling requires FOU without a fixed rate")
    check(fou_max.isdecimal() and 1<=int(fou_max)<=10000,"Expected FOU ceiling in 1..10000 Mbit/s")
if fou_rate:
    check(mode in ("auto","fou") or backup_mode=="fou","FOU rate requires a FOU path")
    check(fou_rate.isdecimal() and 1<=int(fou_rate)<=10000,"Expected FOU rate in 1..10000 Mbit/s")
next_port=int(fou_port)
def transport(kind, keyed=False):
    global next_port
    if kind=="fou":
        check(next_port<=65535,"FOU port range overflow")
        print(f"fou_port = {next_port}")
        if fou_rate: print(f"fou_rate_mbps = {int(fou_rate)}")
        else: print(f"fou_max_mbps = {int(fou_max or 1000)}")
        if keyed: print(f"key = {next_port}")
        next_port+=1
i=1 if role=="iran" else 2
def write_pair(a,b,n):
    print(f'local = "{a}"\nremote = "{b}"\ninner = "10.77.{n}.{i}"\npeer = "10.77.{n}.{3-i}"')
print('name = "gre1"')
if balance=="on":
    check(role=="iran" and (br or mode=="auto"),"Balancing needs ingress with backup")
    print("balance = true")
if echo_port:
    check(role=="iran" and echo_port.isdecimal() and 0<int(echo_port)<=65535,"Invalid UDP echo port")
    print("udp_echo_port = "+str(int(echo_port)))
main = pair(local,peer,True)
write_pair(*main,0)
transport(mode)
if role=="iran" and main[0].version==6:
    if not ingress:
        addresses=json.loads(subprocess.check_output(["ip","-j","-4","addr","show","scope","global"]))
        candidates=[a["local"] for dev in addresses for a in dev["addr_info"] if a["scope"]=="global" and not dev["ifname"].startswith("gre")]
        check(len(candidates)==1,"Specify --ingress-ipv4 for forwarded services")
        ingress=candidates[0]
    print(f'ingress_ipv4 = "{ip.IPv4Address(ingress)}"')
else:
    check(not ingress,"--ingress-ipv4 requires IPv6 transport on ingress")
if role=="iran":
    check(ssh.isdecimal() and 0<int(ssh)<65536,"Invalid SSH port")
    print(f'management_ports = [{int(ssh)}]')
else:
    check(not ports,"Only the ingress host accepts port rules")
offset=int(mode=="auto")
if offset:
    print("[backup]")
    write_pair(*main,1)
    transport("fou",True)
if br:
    remotes = br.split(",")
    locals_ = bl.split(",") if bl else [""]*len(remotes)
    check(len(remotes)==len(locals_) and len(remotes)+offset<=8,"Expected matching lists of up to eight backups")
    seen={(main,"gre" if offset else mode)}
    if offset: seen.add((main,"fou"))
    for n,(a,b) in enumerate(zip(locals_,remotes),1+offset):
        other=pair(a.strip(),b.strip())
        kind=backup_mode or ("gre" if offset else mode)
        check((other,kind) not in seen,"Duplicate backup")
        keyed=any(pair==other for pair,_ in seen)
        seen.add((other,kind))
        print("[backup]" if n==1 else "[[backups]]")
        write_pair(*other,n)
        transport(kind,keyed)
        if keyed and kind=="gre": print("key = 1")
if role=="iran":
    for entry in ports.split(","):
        m=re.fullmatch(r"(tcp|udp|both):(\d+(?:-\d+)?)(?::(\d+(?:-\d+)?))?",entry.strip())
        check(m,"Expected tcp:443:8443,both:8000-8100")
        proto,source,target=m.groups()
        print(f'[[forward]]\nprotocol = "{proto}"\nports = ["{source}"]\ntargets = ["{target or source}"]')
PY
}
if ((print)); then render; exit 0; fi
tmp=$(mktemp -d)
added_forward=0
added_conf=0
cleanup(){
 rc=$?
 trap - EXIT
 if ((rc!=0 && added_conf)); then
   systemctl disable --now "$unit" || true
   /usr/bin/grectl -c "$config" tunnel delete --confirm || echo "Check managed objects in /var/lib/grectl" >&2
   if ! compgen -G '/var/lib/grectl/gre1*.json' > /dev/null; then
     rm -f "$config"
   fi
 fi
 if ((rc!=0 && added_forward)); then
   sysctl -qw net.ipv4.ip_forward=0 || true
   rm -f "$sysfile"
 fi
 rm -rf -- "$tmp"
 exit "$rc"
}
trap cleanup EXIT
render > "$tmp/config"
if [[ $role == iran ]]; then
 ss -H -ltnp > "$tmp/listeners"
 python3 - "$tmp/config" "$tmp/listeners" <<'PY'
import re,sys
ports={int(p) for line in open(sys.argv[2]) if "sshd" in line for p in [line.split()[3].rsplit(":",1)[-1]] if p.isdigit()}
rules=open(sys.argv[1]).read().split("[[forward]]")[1:]
for rule in rules:
    if 'protocol = "udp"' in rule:
        continue
    values=list(map(int,re.search(r'ports = \["([0-9-]+)"',rule)[1].split("-")))
    if any(values[0]<=p<=values[-1] for p in ports):
        sys.exit("Refusing to forward an SSH listener")
PY
fi
if [[ -e $config ]]; then
 [[ -f $record ]] || die "Existing unmanaged gre1 configuration"
 cmp -s "$config" "$tmp/config" || die "Existing $config differs. Preserving it. See README for migration."
fi
/usr/bin/grectl -c "$tmp/config" config validate
echo "Planned gre1 configuration for $role (TCP profile=$profile BBR=$bbr)"
cat "$tmp/config"
echo "Apply GRE networking, enable grectl@gre1 and periodic resource checks."
if [[ $role == iran ]]; then echo "Enable IPv4 forwarding if necessary and install the listed NAT rules."; fi
if [[ -e $config ]] && systemctl is-active --quiet "$unit"; then
 running=$(systemctl show -p MainPID --value "$unit")
 if [[ ! /proc/$running/exe -ef /usr/bin/grectl ]]; then
   systemctl daemon-reload
   systemctl restart "$unit"
   sleep 2
   systemctl is-active --quiet "$unit"
 fi
 echo "Identical configuration already running"
 setup_performance
 /usr/bin/grectl status
 exit 0
fi
if [[ ! -e $config ]]; then
 for dev in gre1 gre1_b gre1_{2..8}; do
   if ip link show "$dev" >/dev/null 2>&1 || [[ -e /var/lib/grectl/$dev.json ]]; then die "Existing $dev requires manual review"; fi
 done
 if systemctl is-active --quiet "$unit" || systemctl is-enabled --quiet "$unit"; then die "Existing service requires manual review"; fi
fi
modprobe ip_gre || true
if [[ $backup == *:* || $peer == *:* ]]; then modprobe ip6_gre || true; fi
if grep -q '^fou_port =' "$tmp/config"; then
 modprobe sch_tbf || true
 for module in fou fou6; do
   if [[ $module == fou6 && $peer != *:* && $backup != *:* ]]; then continue; fi
   if ! modprobe "$module"; then
     for pkg in "linux-modules-extra-$(uname -r)" "linux-modules-$(uname -r)"; do
       apt-cache show "$pkg" >/dev/null 2>&1 || continue
       apt-get install -y --no-remove "$pkg" && modprobe "$module" && break
     done
     modprobe "$module" || die "FOU unavailable for running kernel"
   fi
 done
fi
/usr/bin/grectl-admin preflight "$tmp/config"
install -d -m 0700 /etc/grectl /var/lib/grectl
systemctl daemon-reload
if [[ $role == iran && $(sysctl -n net.ipv4.ip_forward) == 0 ]]; then
 [[ ! -e $sysfile ]] || die "Review $sysfile before enabling forwarding"
 echo 'net.ipv4.ip_forward = 1' > "$sysfile"
 added_forward=1
 sysctl -qw net.ipv4.ip_forward=1
fi
if [[ ! -e $config ]]; then
 install -m 0600 "$tmp/config" "$config"
 added_conf=1
fi
/usr/bin/grectl -c "$config" apply
systemctl enable --now "$unit"
sleep 2
systemctl is-active --quiet "$unit"
/usr/bin/grectl status
if ((added_conf)); then install -m 0600 "$config" "$record"; fi
if ((added_forward)); then install -m 0600 "$sysfile" "$record.forward"; fi
added_conf=0
added_forward=0
setup_performance
echo "Installed. Check sudo grectl health on both hosts once both ends are running."
