use flate2::read::GzDecoder;
use std::io::{self, Read};
use std::net::IpAddr;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Region {
    Russia,
    Abroad,
    Unknown,
}

pub struct Countries {
    ipv4: Vec<(u32, Region)>,
    ipv6: Vec<(u128, Region)>,
}

impl Countries {
    pub fn load() -> io::Result<Self> {
        let compressed = include_bytes!("../../data/countries.csv.gz");
        let mut text = String::new();
        GzDecoder::new(compressed.as_slice()).read_to_string(&mut text)?;

        let mut ipv4 = Vec::new();
        let mut ipv6 = Vec::new();
        for boundary in text.lines() {
            let (last_address, code) =
                boundary.split_once(',').ok_or(io::ErrorKind::InvalidData)?;
            let region = match code {
                "RU" => Region::Russia,
                "OTHER" => Region::Abroad,
                "ZZ" => Region::Unknown,
                _ => return Err(io::ErrorKind::InvalidData.into()),
            };
            match last_address.parse() {
                Ok(IpAddr::V4(address)) => ipv4.push((u32::from(address), region)),
                Ok(IpAddr::V6(address)) => ipv6.push((u128::from(address), region)),
                Err(_) => return Err(io::ErrorKind::InvalidData.into()),
            }
        }

        if ipv4.last().map(|entry| entry.0) != Some(u32::MAX)
            || ipv6.last().map(|entry| entry.0) != Some(u128::MAX)
            || !ipv4.windows(2).all(|pair| pair[0].0 < pair[1].0)
            || !ipv6.windows(2).all(|pair| pair[0].0 < pair[1].0)
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Self { ipv4, ipv6 })
    }

    pub fn lookup(&self, peer: IpAddr) -> Option<Region> {
        // Non-public peers are excluded entirely. An unknown country on a
        // public address is a separate result and must not inflate "abroad".
        if !is_public(peer) {
            return None;
        }

        // Each table ends with the maximum address of its family. The first
        // inclusive upper bound >= the address is therefore always present.
        match peer {
            IpAddr::V4(address) => {
                let index = self
                    .ipv4
                    .partition_point(|(end, _)| *end < u32::from(address));
                Some(self.ipv4[index].1)
            }
            IpAddr::V6(address) => {
                let index = self
                    .ipv6
                    .partition_point(|(end, _)| *end < u128::from(address));
                Some(self.ipv6[index].1)
            }
        }
    }
}

fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            let [first, second, third, fourth] = address.octets();
            !(address.is_private()
                || address.is_loopback()
                || address.is_link_local()
                || address.is_documentation()
                || first == 0
                || first >= 224
                || (first == 100 && (64..=127).contains(&second))
                || (first == 198 && matches!(second, 18 | 19))
                || ([first, second, third] == [192, 0, 0] && !matches!(fourth, 9 | 10)))
        }
        IpAddr::V6(address) => {
            let [first, second, third, ..] = address.segments();
            // Global unicast, plus the well-known NAT64 prefix. DB-IP can
            // return ZZ for translated addresses, which we keep as unknown.
            if address.octets()[..12] == [0, 0x64, 0xff, 0x9b, 0, 0, 0, 0, 0, 0, 0, 0] {
                return true;
            }
            (0x2000..=0x3fff).contains(&first)
                && !(first == 0x2001 && second == 0xdb8)
                && !(first == 0x2001 && second == 2 && third == 0)
                && !(first == 0x3fff && second < 0x1000)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_offline_index_classifies_both_families() {
        let countries = Countries::load().unwrap();
        for (address, region) in [
            ("77.88.8.8", Region::Russia),
            ("8.8.8.8", Region::Abroad),
            ("2a02:6b8::feed:0ff", Region::Russia),
            ("2001:4860:4860::8888", Region::Abroad),
            ("64:ff9b::808:808", Region::Unknown),
        ] {
            assert_eq!(
                countries.lookup(address.parse().unwrap()),
                Some(region),
                "{address}"
            );
        }
    }

    #[test]
    fn both_ends_of_a_range_are_inclusive() {
        let countries = Countries::load().unwrap();
        let boundary = countries
            .ipv4
            .windows(2)
            .find(|pair| pair[0].1 == Region::Russia && pair[1].1 == Region::Abroad)
            .unwrap()[0]
            .0;
        assert_eq!(
            countries.lookup(std::net::Ipv4Addr::from(boundary).into()),
            Some(Region::Russia)
        );
        assert_eq!(
            countries.lookup(std::net::Ipv4Addr::from(boundary + 1).into()),
            Some(Region::Abroad)
        );
    }

    #[test]
    fn local_multicast_reserved_and_documentation_addresses_are_excluded() {
        for address in [
            "0.0.0.0",
            "10.2.3.4",
            "100.64.0.1",
            "100.127.255.255",
            "127.0.0.1",
            "169.254.1.2",
            "172.16.1.1",
            "192.168.1.1",
            "198.18.1.1",
            "192.0.2.1",
            "224.0.0.251",
            "255.255.255.255",
            "::",
            "::1",
            "fc00::3",
            "fd12::5",
            "fe80::2",
            "ff02::1",
            "2001:db8::1",
            "3fff:fff::1",
        ] {
            assert!(!is_public(address.parse().unwrap()), "{address}");
        }
        for address in [
            "100.63.255.255",
            "100.128.0.1",
            "172.32.0.1",
            "2606:4700::1111",
        ] {
            assert!(is_public(address.parse().unwrap()), "{address}");
        }
    }
}
