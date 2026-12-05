//! Real-time side of the capture pipeline: the audio callback pushes
//! interleaved frames into a lock-free ring buffer through a [`CaptureSink`].

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rtrb::{Consumer, Producer, RingBuffer};

use crate::clock;

/// Counters shared between the audio callback, the source and the writer thread.
#[derive(Debug, Default)]
pub struct SinkStats {
    /// Whole frames discarded because the ring buffer was full.
    pub dropped_frames: AtomicU64,
    /// Whole frames written into the ring buffer.
    pub frames_captured: AtomicU64,
    /// Monotonic host time of the first data callback; 0 until it happens.
    pub first_callback_ns: AtomicU64,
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
}

/// Producer half used inside the audio callback. Never allocates or locks.
pub struct CaptureSink {
    channels: usize,
    producer: Producer<f32>,
    stats: Arc<SinkStats>,
    started: bool,
}

impl CaptureSink {
    /// Pushes as many whole frames as fit; the rest are counted as dropped.
    pub fn push_interleaved(&mut self, data: &[f32]) {
        if !self.started {
            self.started = true;
            self.stats
                .first_callback_ns
                .store(clock::now_ns(), Ordering::Release);
        }
        let offered = data.len() / self.channels;
        let fit = (self.producer.slots() / self.channels).min(offered);
        if fit > 0 {
            let samples = fit * self.channels;
            if let Ok(chunk) = self.producer.write_chunk_uninit(samples) {
                chunk.fill_from_iter(data[..samples].iter().copied());
            }
        }
        self.stats
            .frames_captured
            .fetch_add(fit as u64, Ordering::Relaxed);
        self.stats
            .dropped_frames
            .fetch_add((offered - fit) as u64, Ordering::Relaxed);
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
) -> (CaptureSink, Consumer<f32>, Arc<SinkStats>) {
    let channels = channels.max(1);
    let (producer, consumer) = RingBuffer::new(channels * capacity_frames.max(1));
    let stats = Arc::new(SinkStats::default());
    let sink = CaptureSink {
        channels,
        producer,
        stats: Arc::clone(&stats),
        started: false,
    };
    (sink, consumer, stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;

    #[test]
    fn overrun_counts_whole_frames() {
        let (mut sink, mut cons, stats) = capture_channel(2, 4); // 8 samples
        sink.push_interleaved(&[0.1; 12]); // 6 frames offered
        assert_eq!(stats.frames_captured.load(Relaxed), 4);
        assert_eq!(stats.dropped_frames.load(Relaxed), 2);
        let chunk = cons.read_chunk(8).unwrap();
        assert_eq!(chunk.len(), 8);
        chunk.commit_all();
        assert_eq!(cons.slots(), 0);
    }

    #[test]
    fn partial_trailing_frame_is_not_written() {
        let (mut sink, cons, stats) = capture_channel(2, 8);
        sink.push_interleaved(&[0.1; 5]);
        assert_eq!(stats.frames_captured.load(Relaxed), 2);
        assert_eq!(cons.slots(), 4);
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
    fn fail_records_message() {
        let (sink, _c, stats) = capture_channel(1, 4);
        sink.stats().fail("device unplugged".to_string());
        assert!(stats.failed.load(Relaxed));
        assert_eq!(stats.failure_message().as_deref(), Some("device unplugged"));
    }
}
