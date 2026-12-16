use crate::counter::Counter;
use crate::interfaces::{self, Interface};
use crate::owners::Tracker;
use crate::packet;
use pcap::{Active, Capture, Linktype};
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};
use traffik_meter::Report;

const REFRESH_INTERFACES: Duration = Duration::from_secs(3);
const REPORT_INTERVAL: Duration = Duration::from_secs(1);
// A busy adapter must yield to other adapters and to the shutdown channel.
const PACKETS_PER_BATCH: usize = 4096;

struct Reader {
    interface: Interface,
    handle: Capture<Active>,
    link: Linktype,
    last_dropped: u32,
}

impl Reader {
    fn open(name: &str, interface: Interface) -> Result<Self, String> {
        // Leave room for both ports, VLAN tags and common IP extensions.
        // The caplen is never used as an estimate of the actual traffic.
        let mut handle = Capture::from_device(name)
            .map_err(|error| error.to_string())?
            .promisc(false)
            .snaplen(96)
            .timeout(100)
            .buffer_size(2 * 1024 * 1024)
            .open()
            .and_then(Capture::setnonblock)
            .map_err(|error| error.to_string())?;

        let link = handle.get_datalink();
        let filter = packet::filter(link)
            .ok_or_else(|| format!("Неподдерживаемый тип сетевого подключения ({})", link.0))?;
        handle
            .filter(filter, true)
            .map_err(|error| error.to_string())?;
        Ok(Self {
            interface,
            handle,
            link,
            last_dropped: 0,
        })
    }

    fn read_batch(&mut self, counter: &mut Counter) -> Result<usize, pcap::Error> {
        for processed in 0..PACKETS_PER_BATCH {
            match self.handle.next_packet() {
                Ok(packet) => {
                    // The Windows timeval uses a 32-bit seconds field.
                    #[cfg(windows)]
                    let timestamp = i64::from(packet.header.ts.tv_sec);
                    #[cfg(not(windows))]
                    let timestamp = packet.header.ts.tv_sec;
                    counter.record(
                        self.link,
                        packet.data,
                        packet.header.len,
                        timestamp,
                        &self.interface.addresses,
                    );
                }
                Err(pcap::Error::TimeoutExpired) => return Ok(processed),
                Err(error) => return Err(error),
            }
        }
        Ok(PACKETS_PER_BATCH)
    }

    fn dropped_since_report(&mut self) -> u64 {
        let Ok(stats) = self.handle.stats() else {
            return 0;
        };
        let delta = stats.dropped.saturating_sub(self.last_dropped);
        self.last_dropped = stats.dropped;
        u64::from(delta)
    }
}

#[derive(Default)]
struct Connections {
    readers: BTreeMap<String, Reader>,
    errors: Vec<String>,
    access_denied: bool,
}

impl Connections {
    fn refresh(&mut self) {
        self.errors.clear();
        self.access_denied = false;
        let interfaces = match interfaces::discover() {
            Ok(interfaces) => interfaces,
            Err(error) => {
                self.note_error("Не удалось получить список сетей", &error.to_string());
                return;
            }
        };

        self.readers.retain(|name, _| interfaces.contains_key(name));
        for (name, interface) in interfaces {
            if let Some(reader) = self.readers.get_mut(&name) {
                reader.interface = interface;
                continue;
            }

            match Reader::open(&name, interface) {
                Ok(reader) => {
                    self.readers.insert(name, reader);
                }
                Err(reason) => self.note_error(&name, &reason),
            }
        }
    }

    fn note_error(&mut self, name: &str, reason: &str) {
        let message = reason.to_lowercase();
        if message.contains("permission")
            || message.contains("not permitted")
            || message.contains("access is denied")
            || message.contains("access denied")
            || message.contains("отказано в доступе")
        {
            self.access_denied = true;
        }
        self.errors.push(format!("{name} — {reason}"));
    }

    fn poll(&mut self, counter: &mut Counter) -> usize {
        let mut processed = 0;
        self.readers
            .retain(|_, reader| match reader.read_batch(counter) {
                Ok(count) => {
                    processed += count;
                    true
                }
                Err(error) => {
                    self.errors
                        .push(format!("{} — {error}", reader.interface.label));
                    false
                }
            });
        processed
    }

    fn report(&mut self, counter: &mut Counter) -> Report {
        Report {
            interfaces: self
                .readers
                .values()
                .map(|reader| reader.interface.label.clone())
                .collect(),
            errors: self.errors.clone(),
            access_denied: self.access_denied,
            dropped: self
                .readers
                .values_mut()
                .map(Reader::dropped_since_report)
                .sum(),
            ..counter.take_report()
        }
    }
}

pub fn run(mut output: impl Write, stop: Receiver<()>) -> io::Result<()> {
    let mut connections = Connections::default();
    let mut counter = Counter::new()?;
    let mut owners = Tracker::start();
    let mut next_refresh = Instant::now();
    let mut next_report = Instant::now();
    let mut stopping = false;

    loop {
        if Instant::now() >= next_refresh && !stopping {
            connections.refresh();
            next_refresh = Instant::now() + REFRESH_INTERFACES;
        }

        let count = connections.poll(&mut counter);
        if let Some(table) = owners.poll(counter.has_flows()) {
            counter.resolve(table);
        }
        if stopping || Instant::now() >= next_report {
            if let Some(table) = owners.finish_interval() {
                counter.resolve(&table);
            }
            let report = connections.report(&mut counter);
            serde_json::to_writer(&mut output, &report)?;
            output.write_all(b"\n")?;
            output.flush()?;
            if stopping || (report.access_denied && report.interfaces.is_empty()) {
                return Ok(());
            }
            next_report = Instant::now() + REPORT_INTERVAL;
        }

        let delay = if count >= PACKETS_PER_BATCH {
            Duration::ZERO
        } else if count == 0 {
            Duration::from_millis(25)
        } else {
            Duration::from_millis(2)
        };
        stopping = !matches!(stop.recv_timeout(delay), Err(RecvTimeoutError::Timeout));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_denied_open_is_distinct_from_an_unplugged_cable() {
        let mut connections = Connections::default();
        connections.note_error("en0", "Device is not up");
        assert!(!connections.access_denied);
        connections.note_error("en0", "You don't have permission to capture on that device");
        assert!(connections.access_denied);
    }

    #[test]
    fn consecutive_reports_cannot_repeat_bytes() {
        let mut connections = Connections::default();
        let mut counter = Counter::new().unwrap();
        let mut frame = [0_u8; 20];
        frame[0] = 0x45;
        frame[3] = 42;
        frame[12..16].copy_from_slice(&[10, 0, 0, 1]);
        frame[16..20].copy_from_slice(&[8, 8, 8, 8]);
        counter.record(Linktype::RAW, &frame, 42, 100, &[[10, 0, 0, 1].into()]);
        assert_eq!(connections.report(&mut counter).samples[&100].abroad, 42);
        assert!(connections.report(&mut counter).samples.is_empty());
    }

    #[test]
    fn pcap_filter_accepts_ipv4_ipv6_and_vlan_only() {
        let capture = Capture::dead(Linktype::ETHERNET).unwrap();
        let program = capture
            .compile(packet::filter(Linktype::ETHERNET).unwrap(), true)
            .unwrap();
        let mut frame = [0; 64];
        for protocol in [0x0800_u16, 0x86dd, 0x8100, 0x88a8] {
            frame[12..14].copy_from_slice(&protocol.to_be_bytes());
            assert!(program.filter(&frame));
        }
        frame[12..14].copy_from_slice(&0x0806_u16.to_be_bytes());
        assert!(!program.filter(&frame));
    }
}
