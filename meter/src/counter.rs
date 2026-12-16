use crate::country::{Countries, Region};
use crate::owners::{Owner, Table};
use crate::packet;
use pcap::Linktype;
use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use traffik_meter::{Report, Traffic};

// Bound temporary storage even if every packet has a different address.
const MAX_FLOWS: usize = 32_768;

pub struct Counter {
    countries: Countries,
    samples: BTreeMap<i64, Traffic>,
    flows: HashMap<(i64, packet::Flow), Traffic>,
    applications: BTreeMap<i64, BTreeMap<String, Traffic>>,
}

impl Counter {
    pub fn new() -> std::io::Result<Self> {
        Ok(Self {
            countries: Countries::load()?,
            samples: BTreeMap::new(),
            flows: HashMap::new(),
            applications: BTreeMap::new(),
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

        let mut increment = Traffic::default();
        match region {
            Region::Russia => increment.russia = packet.length,
            Region::Abroad => increment.abroad = packet.length,
            Region::Unknown => increment.unknown = packet.length,
        }
        *self.samples.entry(timestamp).or_default() += increment;
        if let Some(flow) = packet.flow(peer) {
            let key = (timestamp, flow);
            if self.flows.len() < MAX_FLOWS || self.flows.contains_key(&key) {
                *self.flows.entry(key).or_default() += increment;
            }
        }
    }

    pub fn has_flows(&self) -> bool {
        !self.flows.is_empty()
    }

    pub fn resolve(&mut self, owners: &Table) {
        self.flows.retain(|&(timestamp, flow), traffic| {
            let name = match owners.lookup(flow.protocol, flow.local, flow.remote) {
                Owner::Missing => return true,
                // Retrying after one of two owners closes the socket could
                // incorrectly assign both programs' bytes to the survivor.
                Owner::Ambiguous => return false,
                Owner::Known(name) => name,
            };
            let apps = self.applications.entry(timestamp).or_default();
            *apps.entry(name.to_owned()).or_default() += *traffic;
            false
        });
    }

    pub fn take_report(&mut self) -> Report {
        // Unresolved flows remain in the totals. Never carry a port into a
        // later report where it may already have a different owner.
        self.flows.clear();
        Report {
            samples: std::mem::take(&mut self.samples),
            applications: std::mem::take(&mut self.applications),
            ..Report::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use packet::Protocol::{Tcp, Udp};

    fn datagram(source: [u8; 4], destination: [u8; 4], length: u16) -> [u8; 20] {
        let mut frame = [0; 20];
        frame[0] = 0x45;
        frame[2..4].copy_from_slice(&length.to_be_bytes());
        frame[12..16].copy_from_slice(&source);
        frame[16..20].copy_from_slice(&destination);
        frame
    }

    #[test]
    fn groups_both_directions_by_executable_with_no_duplicate_bytes_or_addresses() {
        let mut counter = Counter::new().unwrap();
        let local = [192, 168, 0, 2];
        let russian = [77, 88, 8, 8];
        let foreign = [8, 8, 8, 8];
        let mut table = Table::default();
        let endpoint = (local, 50000).into();
        table.insert(Tcp, endpoint, Some((russian, 443).into()), Some("Браузер"));
        table.insert(Tcp, endpoint, Some((foreign, 443).into()), Some("Браузер"));
        table.insert(Udp, endpoint, None, Some("dns"));

        for (source, destination, protocol, length, time) in [
            (russian, local, 6, 1200, 3599),
            (local, russian, 6, 80, 3599),
            (local, foreign, 6, 90, 3599),
            (foreign, local, 17, 60, 3599),
            (local, foreign, 1, 48, 3599),
            (local, foreign, 6, 150, 3600),
        ] {
            let mut frame = datagram(source, destination, length).to_vec();
            frame[9] = protocol;
            let ports: [u16; 2] = if source == local {
                [50000, 443]
            } else {
                [443, 50000]
            };
            frame.extend(ports.into_iter().flat_map(u16::to_be_bytes));
            counter.record(Linktype::RAW, &frame, length.into(), time, &[local.into()]);
        }
        counter.resolve(&Table::default());
        counter.resolve(&table);
        counter.resolve(&table);
        let report = counter.take_report();
        let apps = &report.applications[&3599];
        assert_eq!(
            apps["Браузер"],
            Traffic {
                russia: 1280,
                abroad: 90,
                unknown: 0
            }
        );
        assert_eq!(apps["dns"].abroad, 60);
        assert_eq!(report.samples[&3599].abroad, 198);
        assert_eq!(report.applications[&3600]["Браузер"].abroad, 150);
        assert!(counter.take_report().applications.is_empty());
        let json = serde_json::to_string(&report).unwrap();
        assert!(!json.contains("192.168.") && !json.contains("77.88.") && !json.contains("50000"));
        assert_eq!(
            serde_json::from_str::<Report>(&json).unwrap().applications,
            report.applications
        );
    }

    #[test]
    fn a_shared_udp_port_cannot_be_reassigned_to_the_surviving_program() {
        let mut counter = Counter::new().unwrap();
        let local = [10, 0, 0, 2];
        let mut frame = datagram(local, [8, 8, 8, 8], 60).to_vec();
        frame[9] = 17;
        frame.extend([0x12, 0x34, 0, 53]);
        counter.record(Linktype::RAW, &frame, 60, 1, &[local.into()]);
        let mut shared = Table::default();
        let endpoint = (local, 0x1234).into();
        shared.insert(Udp, endpoint, None, Some("one"));
        shared.insert(Udp, endpoint, None, Some("two"));
        counter.resolve(&shared);
        let mut single = Table::default();
        single.insert(Udp, endpoint, None, Some("two"));
        counter.resolve(&single);
        let report = counter.take_report();
        assert_eq!(report.samples[&1].abroad, 60);
        assert!(report.applications.is_empty());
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
