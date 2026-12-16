//! Join the current network namespace's socket table with /proc/<pid>/fd.
//! Read links only: never open a file descriptor belonging to another process.

use super::{Protocol, Table};
use std::collections::HashMap;
use std::fs;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;

struct Socket {
    protocol: Protocol,
    local: SocketAddr,
    remote: Option<SocketAddr>,
    seen: bool,
}

pub(super) fn snapshot() -> Table {
    let mut table = Table::default();
    let mut sockets = HashMap::new();
    for (path, protocol) in [
        ("/proc/net/tcp", Protocol::Tcp),
        ("/proc/net/tcp6", Protocol::Tcp),
        ("/proc/net/udp", Protocol::Udp),
        ("/proc/net/udp6", Protocol::Udp),
    ] {
        if let Ok(data) = fs::read_to_string(path) {
            sockets.extend(
                data.lines()
                    .skip(1)
                    .filter_map(|line| socket(line, protocol)),
            );
        }
    }
    if sockets.is_empty() {
        return table;
    }

    let Ok(processes) = fs::read_dir("/proc") else {
        return table;
    };
    for process in processes.flatten() {
        if !process
            .file_name()
            .as_encoded_bytes()
            .iter()
            .all(u8::is_ascii_digit)
        {
            continue;
        }
        let Ok(descriptors) = fs::read_dir(process.path().join("fd")) else {
            continue;
        };
        let mut name = None;
        for fd in descriptors.flatten() {
            let Some(socket) = socket_inode(&fd.path()).and_then(|id| sockets.get_mut(&id)) else {
                continue;
            };
            // One socket may be shared by several processes. Let Table handle
            // conflicting owners instead of accepting the first one we see.
            let owner = name.get_or_insert_with(|| executable(&process.path()));
            table.insert(
                socket.protocol,
                socket.local,
                socket.remote,
                owner.as_deref(),
            );
            socket.seen = true;
        }
    }
    // Inaccessible sockets must also participate in resolving shared ports.
    for socket in sockets.values().filter(|socket| !socket.seen) {
        table.insert(socket.protocol, socket.local, socket.remote, None);
    }
    table
}

fn executable(process: &Path) -> Option<String> {
    let path = fs::read_link(process.join("exe")).ok()?;
    let name = path.file_name()?.to_str()?;
    Some(name.strip_suffix(" (deleted)").unwrap_or(name).to_owned())
}

fn socket_inode(fd: &Path) -> Option<u64> {
    fs::read_link(fd)
        .ok()?
        .to_str()?
        .strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

fn socket(line: &str, protocol: Protocol) -> Option<(u64, Socket)> {
    let mut fields = line.split_ascii_whitespace();
    let local = endpoint(fields.nth(1)?)?;
    let peer = endpoint(fields.next()?)?;
    let inode = fields.nth(6)?.parse().ok()?;
    let remote = (peer.port() != 0 && !peer.ip().is_unspecified()).then_some(peer);
    if inode == 0 || local.port() == 0 || (protocol == Protocol::Tcp && remote.is_none()) {
        return None;
    }
    Some((
        inode,
        Socket {
            protocol,
            local,
            remote,
            seen: false,
        },
    ))
}

fn endpoint(field: &str) -> Option<SocketAddr> {
    let (address, port) = field.split_once(':')?;
    // Linux prints IPs as one or four native-endian 32-bit words.
    let word = |text: &str| u32::from_str_radix(text, 16).ok().map(u32::to_ne_bytes);
    let ip = match address.len() {
        8 => IpAddr::from(word(address)?),
        32 => {
            let mut bytes = [0; 16];
            for (index, chunk) in bytes.chunks_exact_mut(4).enumerate() {
                let start = index * 8;
                chunk.copy_from_slice(&word(address.get(start..start + 8)?)?);
            }
            IpAddr::from(bytes)
        }
        _ => return None,
    };
    Some(SocketAddr::new(ip, u16::from_str_radix(port, 16).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_tcp_endpoints_and_inode_in_native_word_order() {
        let row = format!(
            "  7: {:08X}:D122 08080808:01BB 01 0:0 0:0 0 1000 0 54321 1",
            u32::from_ne_bytes([192, 168, 0, 1])
        );
        let (inode, entry) = socket(&row, Protocol::Tcp).unwrap();
        assert_eq!(inode, 54321);
        assert_eq!(entry.local, "192.168.0.1:53538".parse().unwrap());
        assert_eq!(entry.remote, Some("8.8.8.8:443".parse().unwrap()));
        let v6 = format!(
            "{:08X}0000000000000000{:08X}:0035",
            u32::from_ne_bytes([0x20, 1, 0xd, 0xb8]),
            u32::from_ne_bytes([0, 0, 0, 1])
        );
        assert_eq!(endpoint(&v6), Some("[2001:db8::1]:53".parse().unwrap()));
    }

    #[test]
    fn accepts_unconnected_udp_but_ignores_tcp_listeners_and_closed_sockets() {
        let row = "1: 00000000:1234 00000000:0000 07 0:0 0:0 0 1000 0 42";
        let (_, entry) = socket(row, Protocol::Udp).unwrap();
        assert_eq!(entry.local, "0.0.0.0:4660".parse().unwrap());
        assert_eq!(entry.remote, None);
        assert!(socket(row, Protocol::Tcp).is_none());
        assert!(socket(&row.replace("42", "0"), Protocol::Udp).is_none());
        assert!(socket("1: 00000000:1234", Protocol::Udp).is_none());
    }
}
