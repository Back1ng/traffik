//! Resolve short-lived connection metadata inside the counter. Only names and
//! aggregated traffic leave this process.

use crate::packet::Protocol;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

#[cfg_attr(windows, path = "owners/windows.rs")]
#[cfg_attr(target_os = "linux", path = "owners/linux.rs")]
#[cfg_attr(target_os = "macos", path = "owners/macos.rs")]
mod platform;

#[derive(Debug, PartialEq, Eq)]
pub enum Owner<'a> {
    Known(&'a str),
    Ambiguous,
    Missing,
}

#[derive(Default)]
pub struct Table {
    // A present key with no owner is ambiguous. It must never fall through
    // to a less specific socket that happens to have the same local port.
    sockets: HashMap<(Protocol, SocketAddr, Option<SocketAddr>), Option<String>>,
}

impl Table {
    pub fn insert(
        &mut self,
        protocol: Protocol,
        local: SocketAddr,
        remote: Option<SocketAddr>,
        name: Option<&str>,
    ) {
        let canonical = |addr: SocketAddr| SocketAddr::new(addr.ip().to_canonical(), addr.port());
        let name = name.filter(|s| !s.trim().is_empty());
        self.sockets
            .entry((protocol, canonical(local), remote.map(canonical)))
            .and_modify(|owner| {
                if owner.as_deref() != name {
                    *owner = None;
                }
            })
            .or_insert_with(|| name.map(str::to_owned));
    }

    pub fn lookup(&self, protocol: Protocol, local: SocketAddr, remote: SocketAddr) -> Owner<'_> {
        let mut owner = self.sockets.get(&(protocol, local, Some(remote)));
        if owner.is_none() && protocol == Protocol::Udp {
            // Unconnected UDP sockets may bind to one interface or to all of
            // them. Keep IPv4 and IPv6 namespaces separate for wildcard binds.
            let any = match local.ip() {
                IpAddr::V4(_) => SocketAddr::from((Ipv4Addr::UNSPECIFIED, local.port())),
                IpAddr::V6(_) => SocketAddr::from((Ipv6Addr::UNSPECIFIED, local.port())),
            };
            owner = self
                .sockets
                .get(&(protocol, local, None))
                .or_else(|| self.sockets.get(&(protocol, any, None)));
        }
        match owner {
            Some(Some(name)) => Owner::Known(name),
            Some(None) => Owner::Ambiguous,
            None => Owner::Missing,
        }
    }
}

/// Never block packet capture on a system-wide process or socket enumeration.
/// Start a scan on traffic, then rate-limit repeated requests during transfers.
pub struct Tracker {
    requests: SyncSender<()>,
    updates: Receiver<(Instant, Table)>,
    latest: Option<Table>,
    since: Instant,
}

impl Tracker {
    pub fn start() -> Self {
        let (requests, work) = mpsc::sync_channel(0);
        let (results, updates) = mpsc::sync_channel(1);
        thread::spawn(move || {
            while work.recv().is_ok() {
                let snapshot = (Instant::now(), platform::snapshot());
                if results.send(snapshot).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(if cfg!(windows) { 450 } else { 900 }));
            }
        });
        Self {
            requests,
            updates,
            latest: None,
            since: Instant::now(),
        }
    }

    pub fn poll(&mut self, active: bool) -> Option<&Table> {
        if active {
            let _ = self.requests.try_send(());
        }
        let (started, table) = self.updates.try_recv().ok()?;
        if started < self.since {
            return None;
        }
        self.latest = Some(table);
        self.latest.as_ref()
    }

    pub fn finish_interval(&mut self) -> Option<Table> {
        self.since = Instant::now();
        self.latest.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Owner::{Ambiguous, Known, Missing};
    use Protocol::{Tcp, Udp};
    use std::net::{TcpListener, TcpStream, UdpSocket};

    #[test]
    fn finds_the_local_process_for_live_tcp_and_udp_sockets() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let remote = listener.local_addr().unwrap();
        let tcp = TcpStream::connect(remote).unwrap();
        let (_accepted, _) = listener.accept().unwrap();
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let owners = platform::snapshot();
        let executable = std::env::current_exe().unwrap();
        let expected = Known(executable.file_name().unwrap().to_str().unwrap());
        assert_eq!(
            owners.lookup(Tcp, tcp.local_addr().unwrap(), remote),
            expected
        );
        assert_eq!(
            owners.lookup(Udp, udp.local_addr().unwrap(), remote),
            expected
        );
    }

    #[test]
    fn late_results_cannot_attribute_a_new_intervals_packets() {
        let (requests, _work) = mpsc::sync_channel(0);
        let (results, updates) = mpsc::sync_channel(1);
        let mut tracker = Tracker {
            requests,
            updates,
            latest: None,
            since: Instant::now(),
        };
        results.send((Instant::now(), Table::default())).unwrap();
        assert!(tracker.poll(false).is_some());
        assert!(tracker.finish_interval().is_some());
        let stale = tracker.since - Duration::from_secs(1);
        results.send((stale, Table::default())).unwrap();
        assert!(tracker.poll(false).is_none());
        assert!(tracker.finish_interval().is_none());
    }

    #[test]
    fn tcp_needs_both_endpoints_and_udp_matches_a_bound_address() {
        let mut owners = Table::default();
        let local = "10.1.2.3:4000".parse().unwrap();
        let remote = "8.8.8.8:443".parse().unwrap();
        let other = "8.8.8.8:53".parse().unwrap();
        owners.insert(Tcp, local, Some(remote), Some("browser"));
        owners.insert(Udp, "0.0.0.0:4000".parse().unwrap(), None, Some("music"));
        assert_eq!(owners.lookup(Tcp, local, remote), Known("browser"));
        assert_eq!(owners.lookup(Tcp, local, other), Missing);
        assert_eq!(owners.lookup(Udp, local, remote), Known("music"));
        owners.insert(Udp, local, Some(other), Some("dns"));
        assert_eq!(owners.lookup(Udp, local, other), Known("dns"));
        owners.insert(Udp, local, Some(other), None);
        assert_eq!(owners.lookup(Udp, local, other), Ambiguous);
        owners.insert(Udp, local, None, Some("one"));
        owners.insert(Udp, local, None, Some("two"));
        owners.insert(Udp, local, None, Some("one"));
        assert_eq!(owners.lookup(Udp, local, remote), Ambiguous);
    }

    #[test]
    fn mapped_ipv4_and_ipv6_wildcards_respect_address_families() {
        let mut owners = Table::default();
        let local = "[::ffff:10.1.2.3]:4000".parse().unwrap();
        let remote = "[::ffff:8.8.8.8]:53".parse().unwrap();
        owners.insert(Tcp, local, Some(remote), Some("dns"));
        owners.insert(Udp, "[::]:4000".parse().unwrap(), None, Some("ipv6"));
        let local = "10.1.2.3:4000".parse().unwrap();
        let remote = "8.8.8.8:53".parse().unwrap();
        assert_eq!(owners.lookup(Tcp, local, remote), Known("dns"));
        assert_eq!(owners.lookup(Udp, local, remote), Missing);
        assert_eq!(
            owners.lookup(
                Udp,
                "[2001:db8::1]:4000".parse().unwrap(),
                "[2001:db8::2]:53".parse().unwrap()
            ),
            Known("ipv6")
        );
    }
}
