//! The only data exchanged between the system counter and the desktop window.
//! No URLs, IP addresses, packet contents or application names cross this boundary.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ops::AddAssign;

pub const GEO_EDITION: &str = include_str!("../../data/edition.txt");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Traffic {
    pub russia: u64,
    pub abroad: u64,
    pub unknown: u64,
}

impl AddAssign for Traffic {
    fn add_assign(&mut self, increment: Self) {
        self.russia += increment.russia;
        self.abroad += increment.abroad;
        self.unknown += increment.unknown;
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// Increments since the previous report, keyed by the packet's Unix second.
    /// Keep both sides of an hour boundary even if the OS buffers packets.
    pub samples: BTreeMap<i64, Traffic>,
    pub interfaces: Vec<String>,
    pub access_denied: bool,
    pub errors: Vec<String>,
    pub dropped: u64,
}
