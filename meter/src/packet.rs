use pcap::Linktype;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Protocol {
    Tcp,
    Udp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Flow {
    pub protocol: Protocol,
    pub local: SocketAddr,
    pub remote: SocketAddr,
}

/// Only the outer IP packet and its TCP/UDP ports are relevant.
#[derive(Debug, PartialEq, Eq)]
pub struct Packet {
    pub source: IpAddr,
    pub destination: IpAddr,
    pub length: u64,
    ports: Option<(Protocol, u16, u16)>,
}

impl Packet {
    pub fn peer(&self, local: &[IpAddr]) -> Option<IpAddr> {
        match (
            local.contains(&self.source),
            local.contains(&self.destination),
        ) {
            (true, false) => Some(self.destination),
            (false, true) => Some(self.source),
            // A local exchange or a forwarded frame not belonging to this host.
            _ => None,
        }
    }

    pub fn flow(&self, peer: IpAddr) -> Option<Flow> {
        let (protocol, source, destination) = self.ports?;
        let src = SocketAddr::new(self.source, source);
        let dst = SocketAddr::new(self.destination, destination);
        let (local, remote) = if peer == self.destination {
            (src, dst)
        } else {
            (dst, src)
        };
        Some(Flow {
            protocol,
            local,
            remote,
        })
    }
}

pub fn filter(link: Linktype) -> Option<&'static str> {
    match link {
        Linktype::ETHERNET => {
            Some("ip or ip6 or ether proto 0x8100 or ether proto 0x88a8 or ether proto 0x9100")
        }
        // DLT_RAW on live BSD/Linux devices is 12, LINKTYPE_RAW in a file is 101.
        Linktype(12)
        | Linktype::RAW
        | Linktype::LINUX_SLL
        | Linktype::LINUX_SLL2
        | Linktype::IPV4
        | Linktype::IPV6 => Some("ip or ip6"),
        _ => None,
    }
}

pub fn decode(link: Linktype, frame: &[u8], wire_length: u32) -> Option<Packet> {
    let offset = match link {
        Linktype::ETHERNET => ethernet_offset(frame)?,
        Linktype::LINUX_SLL => 16,
        Linktype::LINUX_SLL2 => 20,
        Linktype(12) | Linktype::RAW | Linktype::IPV4 | Linktype::IPV6 => 0,
        _ => return None,
    };
    let header = frame.get(offset..)?;
    let wire_payload = wire_length.checked_sub(offset as u32)?;
    let packet = match header.first()? >> 4 {
        4 => ipv4(header, wire_payload)?,
        6 => ipv6(header, wire_payload)?,
        _ => return None,
    };
    (packet.length <= u64::from(wire_payload)).then_some(packet)
}

fn ethernet_offset(frame: &[u8]) -> Option<usize> {
    let mut offset = 14;
    let mut protocol = read_u16(frame, 12)?;
    // Accept a single VLAN tag or a provider + customer VLAN pair (Q-in-Q).
    for _ in 0..2 {
        if !matches!(protocol, 0x8100 | 0x88a8 | 0x9100) {
            break;
        }
        protocol = read_u16(frame, offset + 2)?;
        offset += 4;
    }
    let version = frame.get(offset)? >> 4;
    match (protocol, version) {
        (0x0800, 4) | (0x86dd, 6) => Some(offset),
        _ => None,
    }
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn ports(header: &[u8], length: u32, offset: usize, protocol: u8) -> Option<(Protocol, u16, u16)> {
    // Padding beyond the IP length is never part of a transport header.
    let protocol = match protocol {
        6 if offset + 20 <= length as usize => Protocol::Tcp,
        17 if offset + 8 <= length as usize => Protocol::Udp,
        _ => return None,
    };
    Some((
        protocol,
        read_u16(header, offset)?,
        read_u16(header, offset + 2)?,
    ))
}

fn ipv6_ports(header: &[u8], length: u32) -> Option<(Protocol, u16, u16)> {
    let mut next = header[6];
    let mut offset = 40;
    // Each extension consumes at least eight bytes of the bounded snapshot.
    loop {
        let size = match next {
            0 | 43 | 60 => (usize::from(*header.get(offset + 1)?) + 1) * 8,
            44 if read_u16(header, offset + 2)? & 0xfff8 == 0 => 8,
            51 => (usize::from(*header.get(offset + 1)?) + 2) * 4,
            _ => return ports(header, length, offset, next),
        };
        next = *header.get(offset)?;
        offset += size;
    }
}

fn ipv4(header: &[u8], wire_payload: u32) -> Option<Packet> {
    let header_size = u32::from(header[0] & 0x0f) * 4;
    let mut length = u32::from(read_u16(header, 2)?);
    // Segmentation offload can present a large outgoing frame without a
    // length field. Only trust that fallback for a frame over the IPv4 limit.
    if length == 0 && wire_payload > u16::MAX.into() {
        length = wire_payload;
    }
    if header_size < 20 || length < header_size {
        return None;
    }

    let source: [u8; 4] = header.get(12..16)?.try_into().ok()?;
    let destination: [u8; 4] = header.get(16..20)?.try_into().ok()?;
    Some(Packet {
        source: Ipv4Addr::from(source).into(),
        destination: Ipv4Addr::from(destination).into(),
        length: length.into(),
        // Later fragments have no TCP/UDP header. Still count their bytes.
        ports: if read_u16(header, 6)? & 0x1fff == 0 {
            ports(header, length, header_size as usize, header[9])
        } else {
            None
        },
    })
}

fn ipv6(header: &[u8], wire_payload: u32) -> Option<Packet> {
    let payload_size = u32::from(read_u16(header, 4)?);
    let length = if payload_size == 0 && wire_payload > u32::from(u16::MAX) + 40 {
        wire_payload
    } else {
        payload_size + 40
    };

    let source: [u8; 16] = header.get(8..24)?.try_into().ok()?;
    let destination: [u8; 16] = header.get(24..40)?.try_into().ok()?;
    Some(Packet {
        source: Ipv6Addr::from(source).into(),
        destination: Ipv6Addr::from(destination).into(),
        length: length.into(),
        ports: ipv6_ports(header, length),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_full_ipv4_datagram_from_a_short_snapshot() {
        let mut frame = [0; 34];
        frame[12..14].copy_from_slice(&0x0800_u16.to_be_bytes());
        frame[14] = 0x45;
        frame[16..18].copy_from_slice(&1500_u16.to_be_bytes());
        frame[26..30].copy_from_slice(&[192, 168, 0, 2]);
        frame[30..34].copy_from_slice(&[8, 8, 8, 8]);

        let packet = decode(Linktype::ETHERNET, &frame, 1514).unwrap();
        assert_eq!(packet.length, 1500);
        assert_eq!(packet.peer(&[packet.source]), Some(packet.destination));
        assert_eq!(packet.peer(&[packet.destination]), Some(packet.source));
        assert_eq!(packet.peer(&[packet.source, packet.destination]), None);
        assert_eq!(packet.peer(&[]), None);
        assert_eq!(decode(Linktype::ETHERNET, &frame, 1513), None);
    }

    #[test]
    fn skips_ethernet_padding_and_two_vlan_tags() {
        let mut frame = [0; 64];
        frame[12..14].copy_from_slice(&0x88a8_u16.to_be_bytes());
        frame[16..18].copy_from_slice(&0x8100_u16.to_be_bytes());
        frame[20..22].copy_from_slice(&0x0800_u16.to_be_bytes());
        frame[22] = 0x45;
        frame[24..26].copy_from_slice(&20_u16.to_be_bytes());

        assert_eq!(decode(Linktype::ETHERNET, &frame, 64).unwrap().length, 20);
    }

    #[test]
    fn ipv6_length_includes_the_fixed_header_and_extensions() {
        let mut frame = [0; 40];
        frame[0] = 0x60;
        frame[4..6].copy_from_slice(&1000_u16.to_be_bytes());
        frame[8..24].copy_from_slice(&"2a02:6b8::1".parse::<Ipv6Addr>().unwrap().octets());
        frame[24..40].copy_from_slice(&"2001:db8::a".parse::<Ipv6Addr>().unwrap().octets());

        let packet = decode(Linktype::RAW, &frame, 1040).unwrap();
        assert_eq!(packet.length, 1040);
        assert_eq!(packet.source, "2a02:6b8::1".parse::<IpAddr>().unwrap());
        assert_eq!(packet.destination, "2001:db8::a".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn ipv4_options_and_fragment_offsets_do_not_turn_payload_into_ports() {
        let mut frame = [0; 28];
        frame[0] = 0x46;
        frame[3] = 60;
        frame[9] = 6;
        frame[24..].copy_from_slice(&[0x12, 0x34, 0x01, 0xbb]);
        let ports = |bytes: &[u8]| decode(Linktype::RAW, bytes, 60).unwrap().ports;
        assert_eq!(ports(&frame), Some((Protocol::Tcp, 0x1234, 443)));
        assert_eq!(ports(&frame[..27]), None);
        frame[7] = 1;
        assert_eq!(ports(&frame), None);
        frame[7] = 0;
        frame[3] = 24;
        assert_eq!(ports(&frame), None);
    }

    #[test]
    fn ipv6_udp_after_extensions_only_uses_the_initial_fragment() {
        let mut frame = [0; 60];
        frame[0] = 0x60;
        frame[5] = 48;
        frame[6] = 0; // hop-by-hop, fragment, then UDP
        frame[40] = 44;
        frame[48] = 17;
        frame[51] = 1;
        frame[56..].copy_from_slice(&[0, 53, 0x12, 0x34]);
        let ports = |bytes: &[u8]| decode(Linktype::RAW, bytes, 88).unwrap().ports;
        assert_eq!(ports(&frame), Some((Protocol::Udp, 53, 0x1234)));
        for length in 40..60 {
            assert_eq!(ports(&frame[..length]), None);
        }
        frame[51] = 8;
        assert_eq!(ports(&frame), None);
        frame[6] = 41; // An encapsulated packet is not a transport header.
        assert_eq!(ports(&frame), None);
    }

    #[test]
    fn ignores_short_invalid_and_non_ip_frames() {
        for length in 0..34 {
            let mut frame = [0; 34];
            frame[12] = 8;
            frame[14] = 0x45;
            frame[17] = 20;
            assert!(decode(Linktype::ETHERNET, &frame[..length], 34).is_none());
        }
        for length in 0..40 {
            let mut frame = [0; 40];
            frame[0] = 0x60;
            assert!(decode(Linktype::RAW, &frame[..length], 40).is_none());
        }
        assert!(decode(Linktype::ETHERNET, &[0; 64], 64).is_none());
        assert!(decode(Linktype::RAW, &[0x41; 40], 20000).is_none());
    }
}
