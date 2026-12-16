use super::{Protocol, Table};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, INVALID_HANDLE_VALUE, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
    MIB_UDP6ROW_OWNER_PID, MIB_UDPROW_OWNER_PID, TCP_TABLE_OWNER_PID_CONNECTIONS,
    UDP_TABLE_OWNER_PID,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

// One enumeration per snapshot avoids opening processes for individual sockets.
fn process_names() -> HashMap<u32, String> {
    let mut names = HashMap::new();
    // SAFETY: the snapshot belongs to us and is closed by OwnedHandle. The
    // OS fills the initialized entry synchronously and never keeps its pointer.
    unsafe {
        let handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if handle == INVALID_HANDLE_VALUE {
            return names;
        }
        let handle = OwnedHandle::from_raw_handle(handle);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = Process32FirstW(handle.as_raw_handle(), &mut entry);
        while found != 0 {
            // PID 0 in an owner table means there is no known owner.
            if entry.th32ProcessID != 0 {
                let filename = entry.szExeFile.split(|&ch| ch == 0).next().unwrap();
                if !filename.is_empty() {
                    names.insert(entry.th32ProcessID, String::from_utf16_lossy(filename));
                }
            }
            found = Process32NextW(handle.as_raw_handle(), &mut entry);
        }
    }
    names
}

fn read_table(protocol: Protocol, family: u16) -> Vec<u32> {
    // Most tables fit on the first call. Allow for growth between attempts.
    let mut buffer = vec![0_u32; 2048];
    for _ in 0..3 {
        let mut bytes = size_of_val(buffer.as_slice()) as u32;
        let ptr = buffer.as_mut_ptr().cast();
        // SAFETY: the buffer is DWORD-aligned and holds exactly 'bytes' bytes.
        // Neither call retains the pointers after returning.
        let result = unsafe {
            match protocol {
                Protocol::Tcp => GetExtendedTcpTable(
                    ptr,
                    &mut bytes,
                    0,
                    family.into(),
                    TCP_TABLE_OWNER_PID_CONNECTIONS,
                    0,
                ),
                Protocol::Udp => {
                    GetExtendedUdpTable(ptr, &mut bytes, 0, family.into(), UDP_TABLE_OWNER_PID, 0)
                }
            }
        };
        match result {
            NO_ERROR => return buffer,
            ERROR_INSUFFICIENT_BUFFER => buffer.resize((bytes as usize).div_ceil(4), 0),
            _ => break,
        }
    }
    Vec::new()
}

// SAFETY: T must be the corresponding MIB_*ROW_OWNER_PID type. Each such
// table starts with a DWORD count, followed by DWORD-aligned integer fields.
unsafe fn rows<T>(buffer: &[u32]) -> &[T] {
    let Some((&count, data)) = buffer.split_first() else {
        return &[];
    };
    // SAFETY: the four row types contain only u8 and u32; all bit patterns
    // are valid. Check the row count against the actual allocation.
    let (_, rows, _) = unsafe { data.align_to::<T>() };
    rows.get(..count as usize).unwrap_or_default()
}

fn v4(address: u32, port: u32) -> SocketAddr {
    (address.to_ne_bytes(), u16::from_be(port as u16)).into()
}

fn v6(address: [u8; 16], port: u32) -> SocketAddr {
    SocketAddr::new(
        IpAddr::from(address).to_canonical(),
        u16::from_be(port as u16),
    )
}

pub(super) fn snapshot() -> Table {
    let mut table = Table::default();
    let names = process_names();
    let name = |pid: u32| names.get(&pid).map(String::as_str);
    // SAFETY: each row type matches the family and table class requested.
    unsafe {
        for row in rows::<MIB_TCPROW_OWNER_PID>(&read_table(Protocol::Tcp, AF_INET)) {
            table.insert(
                Protocol::Tcp,
                v4(row.dwLocalAddr, row.dwLocalPort),
                Some(v4(row.dwRemoteAddr, row.dwRemotePort)),
                name(row.dwOwningPid),
            );
        }
        for row in rows::<MIB_TCP6ROW_OWNER_PID>(&read_table(Protocol::Tcp, AF_INET6)) {
            table.insert(
                Protocol::Tcp,
                v6(row.ucLocalAddr, row.dwLocalPort),
                Some(v6(row.ucRemoteAddr, row.dwRemotePort)),
                name(row.dwOwningPid),
            );
        }
        for row in rows::<MIB_UDPROW_OWNER_PID>(&read_table(Protocol::Udp, AF_INET)) {
            table.insert(
                Protocol::Udp,
                v4(row.dwLocalAddr, row.dwLocalPort),
                None,
                name(row.dwOwningPid),
            );
        }
        for row in rows::<MIB_UDP6ROW_OWNER_PID>(&read_table(Protocol::Udp, AF_INET6)) {
            table.insert(
                Protocol::Udp,
                v6(row.ucLocalAddr, row.dwLocalPort),
                None,
                name(row.dwOwningPid),
            );
        }
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv6Addr;

    #[test]
    fn decodes_network_byte_order_and_mapped_addresses() {
        let address = u32::from_ne_bytes([192, 0, 2, 1]);
        let port = u32::from(443_u16.to_be());
        let expected = "192.0.2.1:443".parse::<SocketAddr>().unwrap();
        assert_eq!(v4(address, port), expected);
        let mapped = "::ffff:192.0.2.1".parse::<Ipv6Addr>().unwrap();
        assert_eq!(v6(mapped.octets(), port), expected);
        assert_eq!(
            v6(Ipv6Addr::LOCALHOST.octets(), port),
            "[::1]:443".parse().unwrap()
        );
    }
}
