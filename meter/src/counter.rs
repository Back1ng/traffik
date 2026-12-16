use crate::country::{Countries, Region};
use crate::packet;
use pcap::Linktype;
use std::collections::BTreeMap;
use std::net::IpAddr;
use traffik_meter::Traffic;

pub struct Counter {
    pub countries: Countries,
    pub samples: BTreeMap<i64, Traffic>,
}

impl Counter {
    pub fn new() -> std::io::Result<Self> {
        Ok(Self {
            countries: Countries::load()?,
            samples: BTreeMap::new(),
        })
    }

    pub fn record(
        &mut self,
        link: Linktype,
        frame: &[u8],
        wire_length: u32,
        timestamp: i64,
        local: &[IpAddr],
    ) {
        let Some(packet) = packet::decode(link, frame, wire_length) else {
            return;
        };
        let Some(peer) = packet.peer(local) else {
            return;
        };
        let Some(region) = self.countries.lookup(peer) else {
            return;
        };

        let totals = self.samples.entry(timestamp).or_default();
        match region {
            Region::Russia => totals.russia += packet.length,
            Region::Abroad => totals.abroad += packet.length,
            Region::Unknown => totals.unknown += packet.length,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn datagram(source: [u8; 4], destination: [u8; 4], length: u16) -> [u8; 20] {
        let mut frame = [0; 20];
        frame[0] = 0x45;
        frame[2..4].copy_from_slice(&length.to_be_bytes());
        frame[12..16].copy_from_slice(&source);
        frame[16..20].copy_from_slice(&destination);
        frame
    }

    #[test]
    fn adds_both_directions_once_by_the_remote_country_and_capture_time() {
        let mut counter = Counter::new().unwrap();
        let local = [192, 168, 0, 2];
        let russian = [77, 88, 8, 8];
        let foreign = [8, 8, 8, 8];
        let addresses = [IpAddr::from(local)];

        for (source, destination, length) in [
            (russian, local, 1200),
            (local, russian, 50),
            (local, foreign, 70),
            (foreign, local, 900),
            (local, [10, 10, 10, 2], 100),
            (foreign, russian, 100),
        ] {
            let frame = datagram(source, destination, length);
            counter.record(Linktype::RAW, &frame, length.into(), 3599, &addresses);
        }
        let next_hour = datagram(local, foreign, 130);
        counter.record(Linktype::RAW, &next_hour, 130, 3600, &addresses);

        assert_eq!(
            counter.samples[&3599],
            Traffic {
                russia: 1250,
                abroad: 970,
                unknown: 0
            }
        );
        assert_eq!(counter.samples[&3600].abroad, 130);
    }

    #[test]
    fn accounts_only_the_outer_ip_of_a_tunnel() {
        let mut counter = Counter::new().unwrap();
        let local = [10, 0, 0, 2];
        let mut frame = datagram(local, [77, 88, 8, 8], 120).to_vec();
        frame[9] = 4; // IPv4-in-IPv4, foreign destination inside a Russian tunnel
        frame.extend(datagram([10, 8, 0, 2], [8, 8, 8, 8], 100));

        counter.record(Linktype::RAW, &frame, 120, 1, &[IpAddr::from(local)]);
        assert_eq!(
            counter.samples[&1],
            Traffic {
                russia: 120,
                abroad: 0,
                unknown: 0
            }
        );
    }
}
