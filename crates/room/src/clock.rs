//! Host/guest clock offset from ping/pong samples (NTP style).

use std::collections::VecDeque;

const SAMPLES: usize = 32;

/// `remote = local + offset_ns`, measured with a round trip of `rtt_ns`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Offset {
    pub offset_ns: i64,
    pub rtt_ns: u64,
}

/// Keeps recent samples and trusts the one with the shortest round trip: queueing delay
/// only ever adds to RTT, so the fastest exchange is the least distorted.
#[derive(Debug, Default, Clone)]
pub struct OffsetEstimator {
    samples: VecDeque<Offset>,
}

impl OffsetEstimator {
    /// `t0`: local send time, `t1`: remote clock when it answered, `t2`: local receive time.
    pub fn add(&mut self, t0: u64, t1: u64, t2: u64) {
        if t2 < t0 {
            return;
        }
        let rtt = t2 - t0;
        let midpoint = i128::from(t0) + i128::from(rtt / 2);
        let offset =
            (i128::from(t1) - midpoint).clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
        if self.samples.len() == SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(Offset {
            offset_ns: offset,
            rtt_ns: rtt,
        });
    }

    pub fn estimate(&self) -> Option<Offset> {
        self.samples.iter().min_by_key(|s| s.rtt_ns).copied()
    }
}
