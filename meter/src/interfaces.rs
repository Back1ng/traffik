use pcap::{ConnectionStatus, Device};
use std::collections::BTreeMap;
use std::net::IpAddr;

pub struct Interface {
    pub label: String,
    pub addresses: Vec<IpAddr>,
}

#[cfg(windows)]
pub fn initialize_npcap() -> std::io::Result<()> {
    use std::ffi::{c_char, c_int, c_uint};

    // The Rust pcap bindings require UTF-8 for every adapter description.
    // Without this opt-in, even one Cyrillic name in the Windows ANSI code
    // page can make the entire adapter list unreadable.
    const PCAP_CHAR_ENC_UTF_8: c_uint = 1;
    const PCAP_ERRBUF_SIZE: usize = 256;
    #[link(name = "wpcap")]
    unsafe extern "C" {
        fn pcap_init(options: c_uint, error: *mut c_char) -> c_int;
    }

    let mut error = [0_u8; PCAP_ERRBUF_SIZE];
    // SAFETY: called once before any other pcap function or thread. The
    // buffer has the size required by the Npcap SDK and outlives the call.
    let result = unsafe { pcap_init(PCAP_CHAR_ENC_UTF_8, error.as_mut_ptr().cast()) };
    if result != 0 {
        let message = String::from_utf8_lossy(&error);
        return Err(std::io::Error::other(
            message.trim_end_matches('\0').to_owned(),
        ));
    }
    Ok(())
}

pub fn discover() -> Result<BTreeMap<String, Interface>, pcap::Error> {
    let mut interfaces = BTreeMap::new();
    for device in Device::list()? {
        if device.flags.is_loopback()
            || device.flags.connection_status == ConnectionStatus::Disconnected
            || !is_physical(&device)
        {
            continue;
        }

        let addresses: Vec<_> = device
            .addresses
            .iter()
            .map(|entry| entry.addr)
            .filter(|address| match address {
                IpAddr::V4(address) => !address.is_link_local() && !address.is_unspecified(),
                IpAddr::V6(address) => {
                    !address.is_unicast_link_local() && !address.is_unspecified()
                }
            })
            .collect();

        if addresses.is_empty() {
            continue;
        }

        let label = device
            .desc
            .filter(|description| !description.is_empty())
            .unwrap_or_else(|| device.name.clone());
        interfaces.insert(device.name, Interface { label, addresses });
    }
    Ok(interfaces)
}

#[cfg(target_os = "macos")]
fn is_physical(device: &Device) -> bool {
    // Ethernet, USB tethering and Wi-Fi have BSD names en0, en1, ...
    // Do not follow the default route: a VPN usually moves it to utun.
    device.flags.is_up() && device.flags.is_running() && mac_hardware_name(&device.name)
}

#[cfg(any(target_os = "macos", test))]
fn mac_hardware_name(name: &str) -> bool {
    name.strip_prefix("en")
        .is_some_and(|index| !index.is_empty() && index.bytes().all(|digit| digit.is_ascii_digit()))
}

#[cfg(target_os = "linux")]
fn is_physical(device: &Device) -> bool {
    // Virtual links (tun, WireGuard, Docker bridges, veth) have no hardware
    // device link in sysfs. This still works if an adapter has been renamed.
    device.flags.is_up()
        && device.flags.is_running()
        && std::path::Path::new("/sys/class/net")
            .join(&device.name)
            .join("device")
            .exists()
}

#[cfg(windows)]
fn is_physical(device: &Device) -> bool {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        ConvertInterfaceGuidToLuid, GetIfEntry2, IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211,
        IF_TYPE_WWANPP, IF_TYPE_WWANPP2, MIB_IF_ROW2,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::{IfOperStatusUp, TUNNEL_TYPE_NONE};
    use windows_sys::core::GUID;

    let Some(identifier) = npcap_identifier(&device.name) else {
        return false;
    };
    let guid = GUID::from_u128(identifier);
    let mut row = MIB_IF_ROW2::default();
    // SAFETY: both structures have the Windows ABI. These synchronous calls
    // write only to the supplied LUID and row and do not retain the pointers.
    unsafe {
        if ConvertInterfaceGuidToLuid(&guid, &mut row.InterfaceLuid) != 0
            || GetIfEntry2(&mut row) != 0
        {
            return false;
        }
    }
    let interface_flags = row.InterfaceAndOperStatusFlags._bitfield;
    // MIB_IF_ROW2 bits 0 and 1 are HardwareInterface and FilterInterface.
    interface_flags & 0b11 == 0b01
        && row.OperStatus == IfOperStatusUp
        && row.TunnelType == TUNNEL_TYPE_NONE
        && matches!(
            row.Type,
            IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211 | IF_TYPE_WWANPP | IF_TYPE_WWANPP2
        )
}

#[cfg(any(windows, test))]
fn npcap_identifier(name: &str) -> Option<u128> {
    let identifier = name
        .strip_prefix(r"\Device\NPF_{")?
        .strip_suffix('}')?
        .replace('-', "");
    if identifier.len() != 32 {
        return None;
    }
    u128::from_str_radix(&identifier, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_vpn_and_local_links_are_never_selected() {
        for name in ["en0", "en1", "en20"] {
            assert!(mac_hardware_name(name));
        }
        for name in [
            "utun0", "utun225", "tun2", "tap0", "bridge0", "awdl0", "lo0", "llw0", "en", "en0.1",
        ] {
            assert!(!mac_hardware_name(name), "{name}");
        }
    }

    #[test]
    fn npcap_links_are_matched_by_adapter_guid() {
        assert_eq!(
            npcap_identifier(r"\Device\NPF_{12345678-0123-4567-89ab-cdefABCDEF01}"),
            Some(0x12345678_0123_4567_89ab_cdefabcdef01)
        );
        assert_eq!(npcap_identifier(r"\Device\NPF_Loopback"), None);
        assert_eq!(npcap_identifier("VPN"), None);
    }
}
