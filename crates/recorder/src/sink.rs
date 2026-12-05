//! Real-time side of the capture pipeline: the audio callback pushes
//! interleaved frames into a lock-free ring buffer through a [`CaptureSink`].

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rtrb::{Consumer, Producer, RingBuffer};
use serde::{Deserialize, Serialize};

use crate::clock;
use crate::manifest::TimingAnchor;
use crate::tracks::SAMPLE_RATE;

/// Room for gap events between two writer passes; a full queue merges into the pending gap.
const GAP_QUEUE: usize = 64;
/// Room for timing anchors between two writer passes (one a second); extras are skipped.
const ANCHOR_QUEUE: usize = 16;

/// Frames lost to a full ring buffer, positioned on the session timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gap {
    /// Timeline frame (counting captured and dropped frames) where the loss starts.
    pub at_frame: u64,
    pub frames: u64,
}

/// Counters shared between the audio callback, the source and the writer thread.
#[derive(Debug, Default)]
pub struct SinkStats {
    /// Whole frames discarded because the ring buffer was full.
    pub dropped_frames: AtomicU64,
    /// Whole frames written into the ring buffer.
    pub frames_captured: AtomicU64,
    /// Monotonic host time of the first data callback; 0 until it happens.
    pub first_callback_ns: AtomicU64,
    /// True once any sample differs from exact digital zero.
    pub signal_seen: AtomicBool,
    /// Device-reported overruns/underruns (non-fatal glitches).
    pub xruns: AtomicU64,
    /// Whole frames the writer has put in every track (published by the writer).
    pub frames_written: AtomicU64,
    /// Gaps the writer has filled with silence so far.
    pub gaps_filled: AtomicU64,
    /// Per-channel max |sample| since the last [`SinkStats::take_peaks`], as f32 bits.
    /// Non-negative f32 values order like their bit patterns, so `fetch_max` is exact.
    peaks: Vec<AtomicU32>,
    /// Set when the source reports an unrecoverable error.
    pub failed: AtomicBool,
    failure: Mutex<Option<String>>,
}

impl SinkStats {
    /// Marks the capture as failed. Never call from the real-time data callback.
    pub fn fail(&self, message: String) {
        if let Ok(mut slot) = self.failure.lock() {
            slot.get_or_insert(message);
        }
        self.failed.store(true, Ordering::Release);
    }

    /// The first failure message reported, if any.
    pub fn failure_message(&self) -> Option<String> {
        self.failure.lock().ok().and_then(|slot| slot.clone())
    }

    /// Per-channel peak level (0.0–1.0+) since the previous call; resets the hold.
    pub fn take_peaks(&self) -> Vec<f32> {
        self.peaks
            .iter()
            .map(|p| f32::from_bits(p.swap(0, Ordering::AcqRel)))
            // A driver glitch can deliver ±inf; report it as full scale (JSON has no inf).
            .map(|peak| if peak.is_finite() { peak } else { 1.0 })
            .collect()
    }

    /// Counts a device glitch. Real-time safe.
    pub fn note_xrun(&self) {
        self.xruns.fetch_add(1, Ordering::Relaxed);
    }
}

/// Producer half used inside the audio callback. Never allocates or locks.
pub struct CaptureSink {
    channels: usize,
    producer: Producer<f32>,
    gaps: Producer<Gap>,
    pending_gap: Option<Gap>,
    timeline: u64,
    stats: Arc<SinkStats>,
    started: bool,
    anchors: Producer<TimingAnchor>,
    next_anchor: u64,
}

/// Writer-side halves: interleaved samples, the gaps between them and timing anchors.
pub struct CaptureReceiver {
    pub samples: Consumer<f32>,
    pub gaps: Consumer<Gap>,
    pub anchors: Consumer<TimingAnchor>,
}

impl CaptureSink {
    fn publish_pending_gap(&mut self) {
        if let Some(gap) = self.pending_gap
            && self.gaps.push(gap).is_ok()
        {
            self.pending_gap = None;
        }
    }

    fn record_gap(&mut self, frames: u64) {
        let at_frame = self.timeline;
        match &mut self.pending_gap {
            // Contiguous with the unpublished gap, or the queue is full: extend it.
            Some(gap) if gap.at_frame + gap.frames == at_frame || self.gaps.is_full() => {
                gap.frames += frames;
            }
            _ => {
                self.publish_pending_gap();
                self.pending_gap = Some(Gap { at_frame, frames });
            }
        }
    }

    /// Pushes as many whole frames as fit; the rest are counted and logged as a gap.
    /// The callback-entry time stands in for the capture time.
    pub fn push_interleaved(&mut self, data: &[f32]) {
        self.push_interleaved_with(data, clock::now_ns);
    }

    /// As [`Self::push_interleaved`]; `capture_ns` gives the first frame's capture time
    /// on `clock::now_ns`, and is called only when an anchor is due (about once a second).
    pub fn push_interleaved_with(&mut self, data: &[f32], capture_ns: impl FnOnce() -> u64) {
        if self.timeline >= self.next_anchor && data.len() >= self.channels {
            let anchor = TimingAnchor {
                frame: self.timeline,
                host_ns: capture_ns(),
            };
            let _ = self.anchors.push(anchor);
            self.next_anchor =
                (self.timeline / u64::from(SAMPLE_RATE) + 1) * u64::from(SAMPLE_RATE);
        }
        if !self.started {
            self.started = true;
            self.stats
                .first_callback_ns
                .store(clock::now_ns(), Ordering::Release);
        }
        if !self.stats.signal_seen.load(Ordering::Relaxed) && data.iter().any(|&x| x != 0.0) {
            self.stats.signal_seen.store(true, Ordering::Relaxed);
        }
        for (channel, peak) in self.stats.peaks.iter().enumerate() {
            let max = data
                .iter()
                .skip(channel)
                .step_by(self.channels)
                .fold(0.0f32, |m, x| m.max(x.abs()));
            peak.fetch_max(max.to_bits(), Ordering::AcqRel);
        }
        let offered = data.len() / self.channels;
        let fit = (self.producer.slots() / self.channels).min(offered);
        if fit > 0 {
            // Publish an earlier gap before the frames that follow it become visible.
            self.publish_pending_gap();
            let samples = fit * self.channels;
            if let Ok(chunk) = self.producer.write_chunk_uninit(samples) {
                chunk.fill_from_iter(data[..samples].iter().copied());
            }
            self.timeline += fit as u64;
        }
        let dropped = (offered - fit) as u64;
        if dropped > 0 {
            self.record_gap(dropped);
            self.timeline += dropped;
        }
        self.stats
            .frames_captured
            .fetch_add(fit as u64, Ordering::Relaxed);
        self.stats
            .dropped_frames
            .fetch_add(dropped, Ordering::Relaxed);
    }

    /// Number of interleaved channels per frame.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Shared counters, for sources that report errors from another thread.
    pub fn stats(&self) -> Arc<SinkStats> {
        Arc::clone(&self.stats)
    }
}

/// Creates the ring buffer for `channels` interleaved channels holding `capacity_frames` frames.
pub fn capture_channel(
    channels: usize,
    capacity_frames: usize,
) -> (CaptureSink, CaptureReceiver, Arc<SinkStats>) {
    let channels = channels.max(1);
    let (producer, samples) = RingBuffer::new(channels * capacity_frames.max(1));
    let (gap_producer, gaps) = RingBuffer::new(GAP_QUEUE);
    let (anchor_producer, anchors) = RingBuffer::new(ANCHOR_QUEUE);
    let stats = Arc::new(SinkStats {
        peaks: (0..channels).map(|_| AtomicU32::new(0)).collect(),
        ..SinkStats::default()
    });
    let sink = CaptureSink {
        channels,
        producer,
        gaps: gap_producer,
        pending_gap: None,
        timeline: 0,
        stats: Arc::clone(&stats),
        started: false,
        anchors: anchor_producer,
        next_anchor: 0,
    };
    (
        sink,
        CaptureReceiver {
            samples,
            gaps,
            anchors,
        },
        stats,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;

    #[test]
    fn overrun_counts_whole_frames() {
        let (mut sink, mut rx, stats) = capture_channel(2, 4); // 8 samples
        sink.push_interleaved(&[0.1; 12]); // 6 frames offered
        assert_eq!(stats.frames_captured.load(Relaxed), 4);
        assert_eq!(stats.dropped_frames.load(Relaxed), 2);
        let chunk = rx.samples.read_chunk(8).unwrap();
        assert_eq!(chunk.len(), 8);
        chunk.commit_all();
        assert_eq!(rx.samples.slots(), 0);
        assert_eq!(rx.gaps.slots(), 0); // gap stays pending until the next frames arrive
    }

    #[test]
    fn partial_trailing_frame_is_not_written() {
        let (mut sink, rx, stats) = capture_channel(2, 8);
        sink.push_interleaved(&[0.1; 5]);
        assert_eq!(stats.frames_captured.load(Relaxed), 2);
        assert_eq!(rx.samples.slots(), 4);
    }

    #[test]
    fn first_callback_time_set_once() {
        let (mut sink, _c, stats) = capture_channel(1, 16);
        sink.push_interleaved(&[0.0; 2]);
        let t1 = stats.first_callback_ns.load(Relaxed);
        sink.push_interleaved(&[0.0; 2]);
        assert!(t1 > 0);
        assert_eq!(stats.first_callback_ns.load(Relaxed), t1);
    }

    #[test]
    fn signal_seen_only_after_non_zero_sample() {
        let (mut sink, _c, stats) = capture_channel(1, 16);
        sink.push_interleaved(&[0.0; 4]);
        assert!(!stats.signal_seen.load(Relaxed));
        sink.push_interleaved(&[0.0, 1e-6]);
        assert!(stats.signal_seen.load(Relaxed));
    }

    #[test]
    fn peaks_track_max_abs_per_channel_and_reset() {
        let (mut sink, _rx, stats) = capture_channel(2, 16);
        sink.push_interleaved(&[0.5, -0.25, -0.75, 0.1]);
        assert_eq!(stats.take_peaks(), vec![0.75, 0.25]);
        assert_eq!(stats.take_peaks(), vec![0.0, 0.0]);
        sink.push_interleaved(&[f32::NAN, 0.3]);
        assert_eq!(stats.take_peaks(), vec![0.0, 0.3]);
        sink.push_interleaved(&[f32::INFINITY, f32::NEG_INFINITY]);
        assert_eq!(
            stats.take_peaks(),
            vec![1.0, 1.0],
            "non-finite peaks must stay JSON numbers"
        );
    }

    #[test]
    fn fail_records_message() {
        let (sink, _c, stats) = capture_channel(1, 4);
        sink.stats().fail("device unplugged".to_string());
        assert!(stats.failed.load(Relaxed));
        assert_eq!(stats.failure_message().as_deref(), Some("device unplugged"));
    }
}
