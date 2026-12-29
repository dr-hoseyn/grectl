#!/usr/bin/env bash
# Single-host bootstrap. Pass "iran" or "foreign". Missing settings use /dev/tty.
set -Eeuo pipefail
umask 077
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
role=${1:-}
case "$role" in
 iran|foreign|tune) shift;;
 *) echo 'Usage: setup.sh iran|foreign|tune [--profile auto|balanced|throughput] [--no-bbr] [--peer IP] [--local IP] [--backup IP] [--backup-local IP] [--ports tcp:443:8443,both:8000-8100] [--ssh-port N] [--print]' >&2; exit 2;;
esac
profile=auto bbr=on
peer= local_ip= backup= backup_local= ports= ssh_port= print=0
while (($#)); do
 case "$1" in
 --profile) profile=$2;;
 --no-bbr) bbr=off; shift; continue;;
 --print) print=1; shift; continue;;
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
 command -v apt-get >/dev/null || die 'Debian or Ubuntu required'
 export DEBIAN_FRONTEND=noninteractive
 apt-get update -qq </dev/null
 apt-get install -y --no-install-recommends ca-certificates curl iproute2 nftables iputils-ping kmod python3 procps util-linux </dev/null
 exec 9>/run/grectl-install.lock
 flock -n 9 || die 'Another setup is running'
fi
ask(){ printf '%s' "$1" >/dev/tty; IFS= read -r "$2" </dev/tty; }
base=https://github.com/dr-hoseyn/grectl/releases/download/v0.2.1
fetch(){ curl -fsSL --proto '=https' --proto-redir '=https' --retry 3 "$base/$1" -o "$tmp/$1"; }
setup_performance(){
 local helper=/usr/local/bin/grectl-tune svc=/etc/systemd/system/grectl-performance.service
 fetch tune.py
 (cd "$tmp" && echo '1cc660710eacd74c49ac7dda34f4ae55914de186f9e440a1dba17bec65777b47  tune.py' | sha256sum --strict -c -)
 cat > "$tmp/performance.service" <<'PERF'
[Unit]
Description=grectl host TCP defaults and receive steering
After=systemd-sysctl.service grectl@gre1.service
PartOf=grectl@gre1.service
ConditionPathExists=/var/lib/grectl/performance.profile

[Service]
Type=oneshot
ExecStart=/usr/local/bin/grectl-tune boot
RemainAfterExit=yes
UMask=0077

[Install]
WantedBy=multi-user.target
PERF
 local refresh=/etc/systemd/system/grectl-refresh.service timer=/etc/systemd/system/grectl-refresh.timer
 cat > "$tmp/refresh" <<'REFRESH'
[Unit]
Description=Adapt grectl TCP limits to available host resources
ConditionPathExists=/var/lib/grectl/performance.profile
After=grectl-performance.service

[Service]
Type=oneshot
ExecStart=/usr/local/bin/grectl-tune refresh
UMask=0077
REFRESH
 cat > "$tmp/timer" <<'TIMER'
[Unit]
Description=Recheck grectl resource budget every five minutes

[Timer]
OnActiveSec=5min
OnUnitActiveSec=5min

[Install]
WantedBy=timers.target
TIMER
 if [[ -e $refresh ]] && ! cmp -s "$tmp/refresh" "$refresh"; then die "Preserving existing $refresh"; fi
 if [[ -e $timer ]] && ! cmp -s "$tmp/timer" "$timer"; then die "Preserving existing $timer"; fi
 if [[ -e $helper ]] && ! cmp -s "$tmp/tune.py" "$helper"; then die "Preserving existing $helper"; fi
 if [[ -e $svc ]] && ! cmp -s "$tmp/performance.service" "$svc"; then die "Preserving existing $svc"; fi
 install -m 0755 "$tmp/tune.py" "$helper"
 install -m 0644 "$tmp/performance.service" "$svc"
 install -m 0644 "$tmp/refresh" "$refresh"
 install -m 0644 "$tmp/timer" "$timer"
 systemctl daemon-reload
 systemctl enable grectl-performance.service
 if [[ $bbr == on ]]; then "$helper" install-bbr </dev/null; fi
 "$helper" "$profile" "$bbr"
 systemctl enable --now grectl-refresh.timer
 "$helper" status
}
if [[ $role == tune ]]; then
 [[ -x /usr/local/bin/grectl && -f /etc/grectl/gre1.toml ]] || die 'Install grectl first'
 tmp=$(mktemp -d)
 trap 'rm -rf -- "$tmp"' EXIT
 setup_performance
 exit 0
fi
if [[ -z $peer ]]; then
 ask 'Other server primary IPv4: ' peer
 ask 'Other server backup IPv4 or IPv6 (Enter to skip): ' backup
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
 python3 - "$role" "$local_ip" "$peer" "$backup_local" "$backup" "$ports" "$ssh_port" <<'PY'
import ipaddress as ip, json, re, subprocess, sys
role, local, peer, bl, br, ports, ssh = sys.argv[1:]
def check(ok, message):
    if not ok:
        sys.exit(message)
def pair(a, b, primary=False):
    remote = ip.ip_address(b)
    check(not primary or remote.version==4, "Primary peer must be IPv4")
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
i=1 if role=="iran" else 2
def write_pair(a,b,n):
    print(f'local = "{a}"\nremote = "{b}"\ninner = "10.77.{n}.{i}"\npeer = "10.77.{n}.{3-i}"')
print('name = "gre1"')
main = pair(local,peer,True)
write_pair(*main,0)
if role=="iran":
    check(ssh.isdecimal() and 0<int(ssh)<65536,"Invalid SSH port")
    print(f'management_ports = [{int(ssh)}]')
else:
    check(not ports,"Only the ingress host accepts port rules")
if br:
    other = pair(bl,br)
    check(other!=main,"Backup must differ from primary")
    print("[backup]")
    write_pair(*other,1)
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
config=/etc/grectl/gre1.toml
sysfile=/etc/sysctl.d/91-grectl-gre1.conf
unit=grectl@gre1.service
added_forward=0
added_conf=0
cleanup(){
 rc=$?
 trap - EXIT
 if ((rc!=0 && added_conf)); then
   systemctl disable --now "$unit" || true
   /usr/local/bin/grectl -c "$config" tunnel delete --confirm || echo "Check managed objects in /var/lib/grectl" >&2
   if [[ ! -e /var/lib/grectl/gre1.json && ! -e /var/lib/grectl/gre1_b.json ]]; then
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
 cmp -s "$config" "$tmp/config" || die "Existing $config differs. Preserving it. See README for migration."
fi
fetch grectl-linux-x86_64
fetch grectl-linux-x86_64.sha256
(cd "$tmp" && sha256sum --strict -c grectl-linux-x86_64.sha256)
chmod 700 "$tmp/grectl-linux-x86_64"
"$tmp/grectl-linux-x86_64" -c "$tmp/config" config validate
if [[ -e $config ]] && systemctl is-active --quiet "$unit"; then
 echo "Identical configuration already running"
 setup_performance
 /usr/local/bin/grectl status
 exit 0
fi
if [[ ! -e $config ]]; then
 for dev in gre1 gre1_b; do
   if ip link show "$dev" >/dev/null 2>&1 || [[ -e /var/lib/grectl/$dev.json ]]; then die "Existing $dev requires manual review"; fi
 done
 if systemctl is-active --quiet "$unit" || systemctl is-enabled --quiet "$unit"; then die "Existing service requires manual review"; fi
fi
modprobe ip_gre || true
if [[ $backup == *:* ]]; then modprobe ip6_gre || true; fi
install -d -m 0700 /etc/grectl /var/lib/grectl
install -d -m 0755 /usr/local/bin
if [[ -f /usr/local/bin/grectl ]] && ! cmp -s "$tmp/grectl-linux-x86_64" /usr/local/bin/grectl; then
 die 'Another grectl binary exists. Follow the upgrade instructions.'
fi
cat > "$tmp/unit" <<'UNIT'
[Unit]
Description=GRE tunnel manager for %i
Wants=network-online.target
After=network-online.target nftables.service
ConditionPathExists=/etc/grectl/%i.toml

[Service]
Type=simple
ExecStartPre=/usr/local/bin/grectl -c /etc/grectl/%i.toml config validate
ExecStart=/usr/local/bin/grectl -c /etc/grectl/%i.toml run
ExecReload=/bin/kill -HUP $MAINPID
Restart=on-failure
RestartSec=10
StateDirectory=grectl
StateDirectoryMode=0700
UMask=0077
CapabilityBoundingSet=CAP_NET_ADMIN CAP_NET_RAW
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
ProtectKernelTunables=yes
ProtectControlGroups=yes
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK
LockPersonality=yes

[Install]
WantedBy=multi-user.target
UNIT
unitfile=/etc/systemd/system/grectl@.service
if [[ -f $unitfile ]] && ! cmp -s "$tmp/unit" "$unitfile"; then die 'Existing customized unit preserved'; fi
if [[ ! -e /usr/local/bin/grectl ]]; then install -m 0755 "$tmp/grectl-linux-x86_64" /usr/local/bin/grectl; fi
install -m 0644 "$tmp/unit" "$unitfile"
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
/usr/local/bin/grectl -c "$config" apply
systemctl enable --now "$unit"
sleep 2
systemctl is-active --quiet "$unit"
/usr/local/bin/grectl status
added_conf=0
added_forward=0
setup_performance
echo "Installed. Check sudo grectl health on both hosts once both ends are running."
