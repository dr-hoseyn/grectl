// Read-only RTNETLINK notifications wake reconciliation. Periodic audits
// cover packet loss, nft changes, and kernels without multicast access.
#[cfg(target_os = "linux")]
pub struct Events(netlink_sys::Socket);
#[cfg(target_os = "linux")]
impl Events {
    pub fn open() -> Option<Self> {
        use netlink_sys::{protocols::NETLINK_ROUTE, Socket, SocketAddr};
        let mut sock = Socket::new(NETLINK_ROUTE).ok()?;
        // RTMGRP_LINK | IPV4_IFADDR | IPV4_ROUTE | IPV6_IFADDR | IPV6_ROUTE
        sock.bind(&SocketAddr::new(0, 1 | 0x10 | 0x40 | 0x100 | 0x400))
            .ok()?;
        sock.set_non_blocking(true).ok()?;
        Some(Self(sock))
    }
    pub fn changed(&self) -> bool {
        let mut any = false;
        for _ in 0..64 {
            match self.0.recv_from_full() {
                Ok((_, addr)) => any |= addr.port_number() == 0,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => return true,
            }
        }
        any
    }
}
#[cfg(not(target_os = "linux"))]
pub struct Events;
#[cfg(not(target_os = "linux"))]
impl Events {
    pub fn open() -> Option<Self> {
        None
    }
    pub fn changed(&self) -> bool {
        false
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LinkStats {
    pub ifindex: u32,
    pub bytes: [u64; 2],
    pub drops: [u64; 2],
}

impl LinkStats {
    pub fn follows(self, old: Self) -> bool {
        self.ifindex == old.ifindex
            && (0..2).all(|i| self.bytes[i] >= old.bytes[i] && self.drops[i] >= old.drops[i])
    }
}

// RTM_GETLINK by IFLA_IFNAME. Parse only the kernel reply and IFLA_STATS64.
// A failed or unsupported request falls back to sysfs.
#[cfg(target_os = "linux")]
pub fn counters(name: &str) -> Option<LinkStats> {
    use netlink_sys::{protocols::NETLINK_ROUTE, Socket, SocketAddr};
    let mut sock = Socket::new(NETLINK_ROUTE).ok()?;
    sock.bind_auto().ok()?;
    sock.set_non_blocking(true).ok()?;
    let attr = 5 + name.len();
    let size = (32 + attr + 3) & !3;
    let mut req = vec![0u8; size];
    req[0..4].copy_from_slice(&(size as u32).to_ne_bytes());
    req[4..6].copy_from_slice(&18u16.to_ne_bytes());
    req[6..8].copy_from_slice(&1u16.to_ne_bytes());
    req[8..12].copy_from_slice(&1u32.to_ne_bytes());
    req[32..34].copy_from_slice(&(attr as u16).to_ne_bytes());
    req[34..36].copy_from_slice(&3u16.to_ne_bytes());
    req[36..36 + name.len()].copy_from_slice(name.as_bytes());
    sock.send_to(&req, &SocketAddr::new(0, 0), 0).ok()?;
    let (data, addr) = sock.recv_from_full().ok()?;
    if addr.port_number() != 0
        || data.len() < 32
        || data[4..6] != 16u16.to_ne_bytes()
        || data[8..12] != 1u32.to_ne_bytes()
    {
        return None;
    }
    let ifindex = u32::from_ne_bytes(data[20..24].try_into().ok()?);
    if ifindex == 0 {
        return None;
    }
    let mut rest = data.get(32..)?;
    while rest.len() >= 4 {
        let len = u16::from_ne_bytes(rest[..2].try_into().ok()?) as usize;
        if len < 4 || len > rest.len() {
            return None;
        }
        if rest[2..4] == 23u16.to_ne_bytes() && len >= 68 {
            let mut out = [0; 4];
            for (dest, k) in out.iter_mut().zip([2, 3, 6, 7]) {
                let offset = 4 + 8 * k;
                *dest = u64::from_ne_bytes(rest[offset..offset + 8].try_into().ok()?);
            }
            return Some(LinkStats {
                ifindex,
                bytes: [out[0], out[1]],
                drops: [out[2], out[3]],
            });
        }
        rest = rest.get((len + 3) & !3..)?;
    }
    None
}
#[cfg(not(target_os = "linux"))]
pub fn counters(_: &str) -> Option<LinkStats> {
    None
}
#[cfg(all(test, target_os = "linux"))]
#[test]
fn kernel_stats() {
    let actual = counters("lo").unwrap();
    let expected = std::fs::read_to_string("/sys/class/net/lo/ifindex").unwrap();
    assert_eq!(actual.ifindex, expected.trim().parse::<u32>().unwrap());
    assert!(counters("no.such.link").is_none());
}
