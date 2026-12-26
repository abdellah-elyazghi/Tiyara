//! Local TCP / UDP ports and connections with their owner, from `iphlpapi`.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::*;
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Only this PC can reach it.
    Local,
    Lan,
    /// Listening on every network card.
    AllInterfaces,
    /// Connected to an Internet address.
    External,
}

#[derive(Clone, Debug)]
pub struct Socket {
    pub udp: bool,
    pub local: IpAddr,
    pub port: u16,
    pub remote: Option<(IpAddr, u16)>,
    pub state: &'static str,
    pub pid: u32,
}

impl Socket {
    pub fn listening(&self) -> bool {
        self.remote.is_none()
    }

    pub fn scope(&self) -> Scope {
        match self.remote {
            Some((ip, _)) if is_loopback(ip) => Scope::Local,
            Some((ip, _)) if is_private(ip) => Scope::Lan,
            Some(_) => Scope::External,
            None if self.local.is_unspecified() => Scope::AllInterfaces,
            None if is_loopback(self.local) => Scope::Local,
            None => Scope::Lan,
        }
    }
}

fn plain(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v) => v.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

pub fn is_loopback(ip: IpAddr) -> bool {
    plain(ip).is_loopback()
}

pub fn is_private(ip: IpAddr) -> bool {
    match plain(ip) {
        IpAddr::V4(v) => {
            let o = v.octets();
            // 100.64/10 is the range used by Tailscale.
            v.is_private()
                || v.is_link_local()
                || v.is_loopback()
                || v.is_unspecified()
                || v.is_multicast()
                || (o[0] == 100 && (64..128).contains(&o[1]))
        }
        IpAddr::V6(v) => {
            let s = v.segments()[0];
            v.is_loopback() || v.is_unspecified() || v.is_multicast() || s & 0xfe00 == 0xfc00 || s & 0xffc0 == 0xfe80
        }
    }
}

/// Calls a "size first" API until the buffer is large enough.
fn table(call: impl Fn(*mut core::ffi::c_void, *mut u32) -> u32) -> Vec<u32> {
    let mut size = 32 * 1024u32;
    for _ in 0..6 {
        let mut buf = vec![0u32; size.div_ceil(4) as usize + 256];
        size = (buf.len() * 4) as u32;
        match call(buf.as_mut_ptr().cast(), &mut size) {
            NO_ERROR => return buf,
            ERROR_INSUFFICIENT_BUFFER => {}
            _ => break,
        }
    }
    vec![0]
}

/// Rows of `T` after the count that starts every such table.
fn rows<T: Copy>(buf: &[u32]) -> Vec<T> {
    let fit = (buf.len() * 4 - 4) / size_of::<T>();
    let count = (buf[0] as usize).min(fit);
    let first = unsafe { buf.as_ptr().add(1).cast::<T>() };
    // SAFETY: `count` rows fit in the buffer filled by Windows.
    (0..count).map(|i| unsafe { first.add(i).read_unaligned() }).collect()
}

fn v4(raw: u32) -> IpAddr {
    IpAddr::V4(Ipv4Addr::from(raw.to_ne_bytes()))
}

fn v6(raw: [u8; 16]) -> IpAddr {
    IpAddr::V6(Ipv6Addr::from(raw))
}

fn port(raw: u32) -> u16 {
    u16::from_be(raw as u16)
}

fn tcp(local: IpAddr, lport: u32, remote: IpAddr, rport: u32, state: u32, pid: u32) -> Socket {
    const NAMES: [&str; 13] = [
        "",
        "CLOSED",
        "LISTEN",
        "SYN_SENT",
        "SYN_RCVD",
        "ESTABLISHED",
        "FIN_WAIT1",
        "FIN_WAIT2",
        "CLOSE_WAIT",
        "CLOSING",
        "LAST_ACK",
        "TIME_WAIT",
        "DELETE_TCB",
    ];
    Socket {
        udp: false,
        local,
        port: port(lport),
        remote: (state != 2).then(|| (remote, port(rport))),
        state: NAMES.get(state as usize).copied().unwrap_or(""),
        pid,
    }
}

pub fn list() -> Vec<Socket> {
    let tcp_table = |family: u16| table(|b, s| unsafe { GetExtendedTcpTable(b, s, 0, family.into(), TCP_TABLE_OWNER_PID_ALL, 0) });
    let udp_table = |family: u16| table(|b, s| unsafe { GetExtendedUdpTable(b, s, 0, family.into(), UDP_TABLE_OWNER_PID, 0) });
    let udp = |local, raw, pid| Socket { udp: true, local, port: port(raw), remote: None, state: "", pid };
    let mut out = Vec::new();
    out.extend(
        rows::<MIB_TCPROW_OWNER_PID>(&tcp_table(AF_INET))
            .into_iter()
            .map(|r| tcp(v4(r.dwLocalAddr), r.dwLocalPort, v4(r.dwRemoteAddr), r.dwRemotePort, r.dwState, r.dwOwningPid)),
    );
    out.extend(
        rows::<MIB_TCP6ROW_OWNER_PID>(&tcp_table(AF_INET6))
            .into_iter()
            .map(|r| tcp(v6(r.ucLocalAddr), r.dwLocalPort, v6(r.ucRemoteAddr), r.dwRemotePort, r.dwState, r.dwOwningPid)),
    );
    out.extend(rows::<MIB_UDPROW_OWNER_PID>(&udp_table(AF_INET)).into_iter().map(|r| udp(v4(r.dwLocalAddr), r.dwLocalPort, r.dwOwningPid)));
    out.extend(
        rows::<MIB_UDP6ROW_OWNER_PID>(&udp_table(AF_INET6)).into_iter().map(|r| udp(v6(r.ucLocalAddr), r.dwLocalPort, r.dwOwningPid)),
    );
    out.sort_by_key(|s| (!s.listening(), s.udp, s.port, s.pid));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_own_listener() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let found = list().into_iter().find(|s| s.port == port && !s.udp).expect("own port");
        // Wine does not know the owner and reports 0.
        assert!(found.pid == std::process::id() || found.pid == 0);
        assert!(found.listening());
        assert_eq!(found.scope(), Scope::Local);
    }

    #[test]
    fn address_classes() {
        for ip in ["192.168.1.4", "10.0.0.1", "172.20.0.1", "100.100.1.1", "fe80::1", "fd00::1", "::ffff:10.0.0.1"] {
            assert!(is_private(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "172.32.0.1", "100.200.1.1", "2606:4700::1"] {
            assert!(!is_private(ip.parse().unwrap()), "{ip}");
        }
    }
}
