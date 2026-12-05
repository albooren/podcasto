//! Where samples come from: a live device or the built-in test tone.

use std::f32::consts::TAU;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::RecorderError;
use crate::clock;
use crate::sink::CaptureSink;
use crate::tracks::SAMPLE_RATE;

/// A capture source at the session rate (48 kHz) delivering interleaved f32 frames.
pub trait AudioSource {
    fn device_name(&self) -> String;
    fn channels(&self) -> u16;
    /// Starts delivering frames into `sink`. Failures after start go to `SinkStats::fail`.
    fn start(&mut self, sink: CaptureSink) -> Result<(), RecorderError>;
    /// Stops delivery; returns once no more frames will be pushed.
    fn stop(&mut self);
}

const BLOCK_FRAMES: usize = 480;

/// Built-in test tone: channel `c` plays a sine at `220 * (c + 1)` Hz, amplitude 0.5,
/// paced in real time by the monotonic clock. Exercises the whole pipeline without a microphone.
pub struct SyntheticSource {
    channels: u16,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl SyntheticSource {
    pub fn new(channels: u16) -> SyntheticSource {
        SyntheticSource {
            channels: channels.max(1),
            stop: Arc::new(AtomicBool::new(false)),
            handle: None,
        }
    }
}

fn fill_block(block: &mut [f32], channels: usize, phases: &mut [f32]) {
    for frame in block.chunks_exact_mut(channels) {
        for (c, sample) in frame.iter_mut().enumerate() {
            *sample = 0.5 * phases[c].sin();
            let step = TAU * 220.0 * (c as f32 + 1.0) / SAMPLE_RATE as f32;
            phases[c] = (phases[c] + step) % TAU;
        }
    }
}

impl AudioSource for SyntheticSource {
    fn device_name(&self) -> String {
        format!("Test tone ({} ch)", self.channels)
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn start(&mut self, mut sink: CaptureSink) -> Result<(), RecorderError> {
        let channels = usize::from(self.channels);
        let stop = Arc::clone(&self.stop);
        self.handle = Some(thread::spawn(move || {
            let mut block = vec![0.0f32; BLOCK_FRAMES * channels];
            let mut phases = vec![0.0f32; channels];
            let start = clock::now_ns();
            let mut produced: u64 = 0;
            while !stop.load(Ordering::Acquire) {
                let elapsed = clock::now_ns() - start;
                let due =
                    u64::try_from(u128::from(elapsed) * u128::from(SAMPLE_RATE) / 1_000_000_000)
                        .unwrap_or(u64::MAX);
                while produced + BLOCK_FRAMES as u64 <= due {
                    fill_block(&mut block, channels, &mut phases);
                    sink.push_interleaved(&block);
                    produced += BLOCK_FRAMES as u64;
                }
                thread::sleep(Duration::from_millis(2));
            }
        }));
        Ok(())
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
