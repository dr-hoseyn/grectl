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
