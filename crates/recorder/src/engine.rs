//! The recording engine: a writer thread drains the ring buffer into track files,
//! flushes headers and the manifest periodically, and finalizes on stop or failure.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rtrb::Consumer;

use crate::RecorderError;
use crate::manifest::{SessionManifest, SessionState};
use crate::sink::{SinkStats, capture_channel};
use crate::source::AudioSource;
use crate::tracks::{BIT_DEPTH, SAMPLE_RATE, TrackSet, TrackSpec, track_file_name};

/// How and where to record.
#[derive(Debug, Clone)]
pub struct RecordConfig {
    pub out_dir: PathBuf,
    /// One label per channel; empty means `ch1..chN`.
    pub labels: Vec<String>,
    /// Ring buffer length between the audio callback and the writer.
    pub ring_seconds: f32,
    /// How often track headers and the manifest are brought up to date on disk.
    pub flush_interval: Duration,
}

impl Default for RecordConfig {
    fn default() -> Self {
        RecordConfig {
            out_dir: PathBuf::new(),
            labels: Vec::new(),
            ring_seconds: 2.0,
            flush_interval: Duration::from_secs(1),
        }
    }
}

/// Result of a finished recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    pub dir: PathBuf,
    pub frames_written: u64,
    pub dropped_frames: u64,
    pub state: SessionState,
    pub stop_reason: Option<String>,
}

/// A running recording.
pub struct Recorder {
    source: Box<dyn AudioSource>,
    stop: Arc<AtomicBool>,
    stats: Arc<SinkStats>,
    writer: JoinHandle<Result<SessionSummary, RecorderError>>,
}

fn ensure_empty_dir(dir: &Path) -> Result<(), RecorderError> {
    if dir.exists() {
        if std::fs::read_dir(dir)?.next().is_some() {
            return Err(RecorderError::OutputDirNotEmpty(dir.to_path_buf()));
        }
    } else {
        std::fs::create_dir_all(dir)?;
    }
    Ok(())
}

fn track_specs(labels: &[String], channels: u16) -> Result<Vec<TrackSpec>, RecorderError> {
    let channels_usize = usize::from(channels);
    if !labels.is_empty() && labels.len() != channels_usize {
        return Err(RecorderError::LabelCount {
            labels: labels.len(),
            channels: channels_usize,
        });
    }
    Ok((1..=channels)
        .map(|index| {
            let label = labels
                .get(usize::from(index) - 1)
                .cloned()
                .unwrap_or_else(|| format!("ch{index}"));
            TrackSpec {
                index,
                file_name: track_file_name(index, &label),
                label,
            }
        })
        .collect())
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl Recorder {
    /// Validates the config, creates the session directory and files, and starts capturing.
    pub fn start(
        mut source: Box<dyn AudioSource>,
        cfg: RecordConfig,
    ) -> Result<Recorder, RecorderError> {
        let channels = source.channels();
        let specs = track_specs(&cfg.labels, channels)?;
        ensure_empty_dir(&cfg.out_dir)?;
        let tracks = TrackSet::create(&cfg.out_dir, &specs)?;
        let manifest = SessionManifest {
            format_version: 1,
            device: source.device_name(),
            sample_rate: SAMPLE_RATE,
            bit_depth: BIT_DEPTH,
            tracks: specs,
            started_at_unix_ms: unix_ms(),
            first_callback_host_ns: None,
            frames_written: 0,
            dropped_frames: 0,
            state: SessionState::Recording,
            stop_reason: None,
        };
        manifest.write_atomic(&cfg.out_dir)?;

        let ring_frames = (cfg.ring_seconds.max(0.1) * SAMPLE_RATE as f32) as usize;
        let (sink, consumer, stats) = capture_channel(usize::from(channels), ring_frames);
        let stop = Arc::new(AtomicBool::new(false));
        let writer = {
            let job = WriterJob {
                dir: cfg.out_dir.clone(),
                channels: usize::from(channels),
                flush_interval: cfg.flush_interval,
                consumer,
                tracks,
                manifest,
                stats: Arc::clone(&stats),
                stop: Arc::clone(&stop),
            };
            thread::Builder::new()
                .name("podcasto-writer".to_string())
                .spawn(move || job.run())?
        };
        if let Err(e) = source.start(sink) {
            stop.store(true, Ordering::Release);
            stats.fail(e.to_string());
            let _ = writer.join();
            return Err(e);
        }
        Ok(Recorder {
            source,
            stop,
            stats,
            writer,
        })
    }

    /// True once the source or the writer reported an unrecoverable error.
    pub fn is_failed(&self) -> bool {
        self.stats.failed.load(Ordering::Acquire)
    }

    /// Stops the source, drains everything captured, finalizes files and the manifest.
    pub fn stop(mut self) -> Result<SessionSummary, RecorderError> {
        self.source.stop();
        self.stop.store(true, Ordering::Release);
        match self.writer.join() {
            Ok(result) => result,
            Err(_) => Err(RecorderError::Io(std::io::Error::other(
                "writer thread panicked",
            ))),
        }
    }
}

struct WriterJob {
    dir: PathBuf,
    channels: usize,
    flush_interval: Duration,
    consumer: Consumer<f32>,
    tracks: TrackSet,
    manifest: SessionManifest,
    stats: Arc<SinkStats>,
    stop: Arc<AtomicBool>,
}

impl WriterJob {
    /// Moves every whole frame currently in the ring buffer into the track files.
    fn drain(&mut self) -> Result<(), RecorderError> {
        let available = self.consumer.slots();
        let whole = available - available % self.channels;
        if whole == 0 {
            return Ok(());
        }
        let chunk = self
            .consumer
            .read_chunk(whole)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        // The ring holds whole frames and its capacity is a multiple of the channel
        // count, so both slices start and end on frame boundaries.
        let (first, second) = chunk.as_slices();
        self.tracks.write_interleaved(first)?;
        self.tracks.write_interleaved(second)?;
        chunk.commit_all();
        Ok(())
    }

    fn sync_manifest(&mut self) {
        let first = self.stats.first_callback_ns.load(Ordering::Acquire);
        self.manifest.first_callback_host_ns = (first != 0).then_some(first);
        self.manifest.frames_written = self.tracks.frames_written();
        self.manifest.dropped_frames = self.stats.dropped_frames.load(Ordering::Relaxed);
    }

    fn checkpoint(&mut self) -> Result<(), RecorderError> {
        self.tracks.flush()?;
        self.sync_manifest();
        self.manifest.write_atomic(&self.dir)
    }

    fn record_loop(&mut self) -> Result<(), RecorderError> {
        let mut last_flush = Instant::now();
        loop {
            let stopping =
                self.stop.load(Ordering::Acquire) || self.stats.failed.load(Ordering::Acquire);
            self.drain()?;
            if stopping {
                return Ok(());
            }
            if last_flush.elapsed() >= self.flush_interval {
                self.checkpoint()?;
                last_flush = Instant::now();
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn run(mut self) -> Result<SessionSummary, RecorderError> {
        let loop_result = self.record_loop();
        if let Err(e) = &loop_result {
            self.stats.fail(e.to_string());
        }
        self.sync_manifest();
        let finalize_result = self.tracks.finalize();
        if let Err(e) = &finalize_result {
            self.stats.fail(e.to_string());
        }
        let failure = self.stats.failure_message();
        self.manifest.state = if failure.is_some() {
            SessionState::Failed
        } else {
            SessionState::Finished
        };
        self.manifest.stop_reason = failure.clone();
        self.manifest.write_atomic(&self.dir)?;
        Ok(SessionSummary {
            dir: self.dir,
            frames_written: self.manifest.frames_written,
            dropped_frames: self.manifest.dropped_frames,
            state: self.manifest.state,
            stop_reason: failure,
        })
    }
}
