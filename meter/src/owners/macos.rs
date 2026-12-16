//! Read socket owners directly from libproc, without running a command as root.

use super::{Protocol, Table};
use std::ffi::c_void;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;

const PROC_PIDLISTFDS: i32 = 1;
const PROC_PIDFDSOCKETINFO: i32 = 3;
const PROX_FDTYPE_SOCKET: u32 = 2;
const SOCKINFO_IN: i32 = 1;
const SOCKINFO_TCP: i32 = 2;
const IPPROTO_UDP: i32 = 17;
const INI_IPV4: u8 = 1;
const INI_IPV6: u8 = 2;

unsafe extern "C" {
    fn proc_listallpids(buffer: *mut c_void, size: i32) -> i32;
    fn proc_pidinfo(pid: i32, flavor: i32, arg: u64, buffer: *mut c_void, size: i32) -> i32;
    fn proc_pidfdinfo(pid: i32, fd: i32, flavor: i32, buffer: *mut c_void, size: i32) -> i32;
    fn proc_pidpath(pid: i32, buffer: *mut c_void, size: u32) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Descriptor {
    fd: i32,
    kind: u32,
}

// Darwin sys/proc_info.h, socket_fdinfo on arm64 and x86_64. Both pri_in and
// pri_tcp start with in_sockinfo. Keep unused fields opaque and check the
// record size before reading: a different ABI must not produce bogus owners.
#[repr(C)]
#[derive(Default)]
struct SocketInfo {
    _file_info: [u64; 3],
    _vinfo_stat: [u64; 17],
    _handles: [u64; 2],
    _socket_type: i32,
    protocol: i32,
    _family: i32,
    _state: [u32; 5],
    _buffers: [u32; 12],
    kind: i32,
    _reserved: u32,
    remote_port: u32,
    local_port: u32,
    _generation: u64,
    _flags_and_flow: [u32; 2],
    version: u8,
    _ttl_and_reserved: [u8; 7],
    remote_ip: [u8; 16],
    local_ip: [u8; 16],
    // The largest variant of the protocol union (un_sockinfo) is 528 bytes.
    // Its first 64 bytes overlap the IP fields above.
    _tail: [[u8; 16]; 29],
}

pub(super) fn snapshot() -> Table {
    let mut table = Table::default();
    // SAFETY: a null buffer asks for an estimate in PIDs, not bytes.
    let count = unsafe { proc_listallpids(std::ptr::null_mut(), 0) };
    if count <= 0 {
        return table;
    }
    let mut pids = vec![0_i32; count as usize + 32];
    // SAFETY: all buffers are initialized and byte lengths never exceed their
    // writable storage. libproc does not retain pointers after these calls.
    let written = unsafe {
        proc_listallpids(
            pids.as_mut_ptr().cast(),
            size_of_val(pids.as_slice()) as i32,
        )
    };
    pids.truncate(written.max(0) as usize);
    let mut descriptors = vec![Descriptor::default(); 256];
    for pid in pids.into_iter().filter(|&pid| pid > 0) {
        let count = loop {
            // SAFETY: PROC_PIDLISTFDS writes only (i32, u32) pairs into the
            // supplied array and returns a byte count, including on short reads.
            let bytes = unsafe {
                proc_pidinfo(
                    pid,
                    PROC_PIDLISTFDS,
                    0,
                    descriptors.as_mut_ptr().cast(),
                    size_of_val(descriptors.as_slice()) as i32,
                )
            };
            let count = bytes.max(0) as usize / size_of::<Descriptor>();
            if count < descriptors.len() || descriptors.len() >= 1 << 20 {
                break count.min(descriptors.len());
            }
            descriptors.resize(descriptors.len() * 2, Descriptor::default());
        };
        let mut name = None;
        for descriptor in &descriptors[..count] {
            if descriptor.kind != PROX_FDTYPE_SOCKET {
                continue;
            }
            let mut info = SocketInfo::default();
            let size = size_of::<SocketInfo>() as i32;
            // SAFETY: SocketInfo is an initialized C-layout record of integers.
            let bytes = unsafe {
                proc_pidfdinfo(
                    pid,
                    descriptor.fd,
                    PROC_PIDFDSOCKETINFO,
                    std::ptr::from_mut(&mut info).cast(),
                    size,
                )
            };
            if bytes != size {
                continue;
            }
            for (protocol, local, remote) in info.endpoints() {
                let owner = name.get_or_insert_with(|| executable(pid));
                table.insert(protocol, local, remote, owner.as_deref());
            }
        }
    }
    table
}

fn executable(pid: i32) -> Option<String> {
    let mut bytes = [0u8; 4096];
    // SAFETY: the writable array is PROC_PIDPATHINFO_MAXSIZE bytes long.
    let size = unsafe { proc_pidpath(pid, bytes.as_mut_ptr().cast(), bytes.len() as u32) };
    let path = std::str::from_utf8(bytes.get(..size as usize)?).ok()?;
    Some(Path::new(path).file_name()?.to_str()?.to_owned())
}

impl SocketInfo {
    fn endpoints(&self) -> impl Iterator<Item = (Protocol, SocketAddr, Option<SocketAddr>)> {
        // A dual-stack UDP socket can be bound to both wildcard addresses.
        [INI_IPV4, INI_IPV6].into_iter().filter_map(|family| {
            if self.version & family == 0 || self.local_port == 0 {
                return None;
            }
            let protocol = match (self.kind, self.protocol) {
                (SOCKINFO_TCP, _) => Protocol::Tcp,
                (SOCKINFO_IN, IPPROTO_UDP) => Protocol::Udp,
                _ => return None,
            };
            let endpoint = |ip: [u8; 16], port: u32| {
                let address = if family == INI_IPV4 {
                    IpAddr::from([ip[12], ip[13], ip[14], ip[15]])
                } else {
                    IpAddr::from(ip)
                };
                SocketAddr::new(address, u16::from_be(port as u16))
            };
            let local = endpoint(self.local_ip, self.local_port);
            let peer = endpoint(self.remote_ip, self.remote_port);
            let remote = (peer.port() != 0 && !peer.ip().is_unspecified()).then_some(peer);
            if protocol == Protocol::Tcp && remote.is_none() {
                return None;
            }
            Some((protocol, local, remote))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn darwin_socket_record_layout_and_network_port_order() {
        assert_eq!(size_of::<SocketInfo>(), 792);
        assert_eq!(std::mem::offset_of!(SocketInfo, local_ip), 312);
        let mut info = SocketInfo {
            kind: SOCKINFO_TCP,
            version: INI_IPV4,
            local_port: 50000_u16.to_be().into(),
            ..SocketInfo::default()
        };
        assert!(info.endpoints().next().is_none());
        info.local_ip[12..].copy_from_slice(&[192, 168, 0, 2]);
        info.remote_ip[12..].copy_from_slice(&[8, 8, 8, 8]);
        info.remote_port = 443_u16.to_be().into();
        let (_, local, remote) = info.endpoints().next().unwrap();
        assert_eq!(local, "192.168.0.2:50000".parse().unwrap());
        assert_eq!(remote, Some("8.8.8.8:443".parse().unwrap()));
    }

    #[test]
    fn dual_stack_udp_binds_both_families_without_a_peer() {
        let info = SocketInfo {
            kind: SOCKINFO_IN,
            protocol: IPPROTO_UDP,
            version: INI_IPV4 | INI_IPV6,
            local_port: 5353_u16.to_be().into(),
            ..SocketInfo::default()
        };
        let mut rows = info.endpoints();
        assert_eq!(rows.next().unwrap().1, "0.0.0.0:5353".parse().unwrap());
        let (_, local, remote) = rows.next().unwrap();
        assert_eq!(local, "[::]:5353".parse().unwrap());
        assert_eq!(remote, None);
    }
}
