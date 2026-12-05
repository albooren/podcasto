//! Where a guest take sits on the host's timeline: `host frame = offset + ratio × guest
//! frame`.

use recorder::manifest::{ClockSample, SessionManifest};
use recorder::tracks::SAMPLE_RATE;
use serde::Serialize;

use crate::fit::{Line, fit};

const NS_PER_FRAME: f64 = 1e9 / SAMPLE_RATE as f64;
/// `yüksek` needs at least this many clock samples …
const HIGH_MIN_SAMPLES: usize = 3;
/// … and at most this much uncertainty.
const HIGH_MAX_UNCERTAINTY_MS: f64 = 10.0;
/// Clock samples spanning less of the take than this do not give a usable slope.
const MIN_SPAN_FOR_SLOPE: f64 = 0.5;
/// Assumed drift between two Macs' system clocks where no samples cover the take.
const UNCOVERED_PPM: f64 = 10.0;
/// Beyond this a placement is treated as broken timing data, not drift.
pub const MAX_DRIFT_PPM: f64 = 1000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Confidence {
    #[serde(rename = "yüksek")]
    Yuksek,
    #[serde(rename = "orta")]
    Orta,
    #[serde(rename = "düşük")]
    Dusuk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// The host's own tracks: the timeline itself.
    Reference,
    /// Clock samples from the room and capture-time anchors.
    Clock,
    /// No clock data: placed by the two Macs' wall clocks.
    WallClock,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// Host frame of the guest's first frame (negative: the guest started earlier).
    pub offset_frames: f64,
    /// Host frames per guest frame.
    pub ratio: f64,
    pub confidence: Confidence,
    /// Half the best round trip plus the worst anchor-fit residual; `None` when the
    /// placement came from wall clocks.
    pub uncertainty_ms: Option<f64>,
    pub method: Method,
}

impl Placement {
    pub fn reference() -> Placement {
        Placement {
            offset_frames: 0.0,
            ratio: 1.0,
            confidence: Confidence::Yuksek,
            uncertainty_ms: Some(0.0),
            method: Method::Reference,
        }
    }

    /// Finite and within [`MAX_DRIFT_PPM`].
    pub fn is_plausible(&self) -> bool {
        self.offset_frames.is_finite()
            && self.ratio.is_finite()
            && self.ratio > 0.0
            && self.drift_ppm().abs() <= MAX_DRIFT_PPM
    }

    /// How much faster the guest's audio clock ran than the host's, in ppm.
    pub fn drift_ppm(&self) -> f64 {
        (1.0 / self.ratio - 1.0) * 1e6
    }

    pub fn offset_ms(&self) -> f64 {
        self.offset_frames * 1000.0 / f64::from(SAMPLE_RATE)
    }
}

/// The (fractional) audio frame of this recording captured at `ns` on its Mac's clock.
pub fn frame_at(m: &SessionManifest, ns: u64) -> Option<f64> {
    let t = timeline(m)?;
    Some(((ns as i128 - t.ref_ns as i128) as f64 - t.line.a) / t.line.b)
}

/// `ns − ref_ns = line(frame)` for one recording.
struct Timeline {
    ref_ns: u64,
    line: Line,
    residual_ns: f64,
}

fn timeline(m: &SessionManifest) -> Option<Timeline> {
    let Some(first) = m.timing.first() else {
        let ref_ns = m.first_callback_host_ns?;
        return Some(Timeline {
            ref_ns,
            line: Line {
                a: 0.0,
                b: NS_PER_FRAME,
            },
            residual_ns: 0.0,
        });
    };
    let ref_ns = first.host_ns;
    let points: Vec<(f64, f64)> = m
        .timing
        .iter()
        .map(|t| (t.frame as f64, (t.host_ns as i128 - ref_ns as i128) as f64))
        .collect();
    let (line, residual_ns) = fit(&points).unwrap_or((
        Line {
            a: -(first.frame as f64) * NS_PER_FRAME,
            b: NS_PER_FRAME,
        },
        0.0,
    ));
    Some(Timeline {
        ref_ns,
        line,
        residual_ns,
    })
}

fn clock_samples(m: &SessionManifest) -> Vec<ClockSample> {
    let Some(remote) = &m.remote else {
        return Vec::new();
    };
    if !remote.clock_log.is_empty() {
        return remote.clock_log.clone();
    }
    match (remote.clock_offset_ns, remote.clock_rtt_ns, m.timing.last()) {
        (Some(offset_ns), Some(rtt_ns), Some(last)) => vec![ClockSample {
            at_ns: last.host_ns,
            offset_ns,
            rtt_ns,
        }],
        _ => Vec::new(),
    }
}

/// Places `guest` on `host`'s timeline.
pub fn place(host: &SessionManifest, guest: &SessionManifest) -> Placement {
    let (h, g) = (timeline(host), timeline(guest));
    let samples = clock_samples(guest);
    match (h, g) {
        (Some(h), Some(g)) if !samples.is_empty() => by_clock(guest, &h, &g, &samples),
        (h, g) => by_wall_clock(host, guest, h.as_ref(), g.as_ref()),
    }
}

/// Guest-clock span of the take, ns from the guest's reference.
fn take_span(m: &SessionManifest, g: &Timeline) -> (f64, f64) {
    (g.line.at(0.0), g.line.at(m.frames_written as f64))
}

fn by_clock(
    guest: &SessionManifest,
    h: &Timeline,
    g: &Timeline,
    samples: &[ClockSample],
) -> Placement {
    let best = samples.iter().map(|s| s.rtt_ns).min().unwrap_or(0);
    // Long round trips carry the most asymmetry: keep the samples near the best one.
    let good: Vec<&ClockSample> = samples
        .iter()
        .filter(|s| s.rtt_ns <= best.saturating_mul(2).max(best.saturating_add(1_000_000)))
        .collect();
    let o0 = good[0].offset_ns;
    let points: Vec<(f64, f64)> = good
        .iter()
        .map(|s| {
            (
                (s.at_ns as i128 - g.ref_ns as i128) as f64,
                (s.offset_ns as i128 - o0 as i128) as f64,
            )
        })
        .collect();
    let flat = || Line {
        a: points.iter().map(|p| p.1).sum::<f64>() / points.len() as f64,
        b: 0.0,
    };
    // How far the offset line is carried beyond (or between) its samples, and its error.
    let (start, end) = take_span(guest, g);
    let lo = points.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let hi = points.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let take = (end - start).max(1.0);
    let covered = (hi - lo) / take >= MIN_SPAN_FOR_SLOPE;
    let (offset, slope_error_ns) = match fit(&points) {
        Some((line, _)) if covered => {
            let n = points.len() as f64;
            let mx = points.iter().map(|p| p.0).sum::<f64>() / n;
            let sxx: f64 = points.iter().map(|p| (p.0 - mx).powi(2)).sum();
            let ss: f64 = points.iter().map(|p| (p.1 - line.at(p.0)).powi(2)).sum();
            let stderr = if n > 2.0 {
                (ss / (n - 2.0) / sxx).sqrt()
            } else {
                0.0
            };
            let reach = (start - mx).abs().max((end - mx).abs());
            (line, stderr * reach)
        }
        // Too short a stretch for a slope: hold the offset and allow for the system
        // clocks drifting apart over the part of the take the samples do not cover.
        _ => {
            let uncovered = (lo - start).max(0.0) + (end - hi).max(0.0);
            (flat(), UNCOVERED_PPM * 1e-6 * uncovered)
        }
    };
    // host ns − host ref = K + c + (1 + d)·(guest ns − guest ref)
    let k = (g.ref_ns as i128 - h.ref_ns as i128 + o0 as i128) as f64;
    let scale = 1.0 + offset.b;
    let offset_frames = (k + offset.a + g.line.a * scale - h.line.a) / h.line.b;
    let ratio = g.line.b * scale / h.line.b;
    let uncertainty_ms =
        (best as f64 / 2.0 + h.residual_ns.max(g.residual_ns) + slope_error_ns) / 1e6;
    let confidence =
        if covered && good.len() >= HIGH_MIN_SAMPLES && uncertainty_ms <= HIGH_MAX_UNCERTAINTY_MS {
            Confidence::Yuksek
        } else {
            Confidence::Orta
        };
    Placement {
        offset_frames,
        ratio,
        confidence,
        uncertainty_ms: Some(uncertainty_ms),
        method: Method::Clock,
    }
}

fn by_wall_clock(
    host: &SessionManifest,
    guest: &SessionManifest,
    h: Option<&Timeline>,
    g: Option<&Timeline>,
) -> Placement {
    let delta_ms = guest.started_at_unix_ms as f64 - host.started_at_unix_ms as f64;
    let ratio = match (h, g) {
        (Some(h), Some(g)) => g.line.b / h.line.b,
        _ => 1.0,
    };
    Placement {
        offset_frames: delta_ms * f64::from(SAMPLE_RATE) / 1000.0,
        ratio,
        confidence: Confidence::Dusuk,
        uncertainty_ms: None,
        method: Method::WallClock,
    }
}
