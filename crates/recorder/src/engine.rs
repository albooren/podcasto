//! The recording engine: a writer thread drains the ring buffer into track files,
//! flushes headers and the manifest periodically, and finalizes on stop or failure.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::RecorderError;
use crate::manifest::{
    ClockSample, MANIFEST_FILE, MAX_ANCHORS, MAX_CLOCK_SAMPLES, Marker, RemoteInfo,
    SessionManifest, SessionState, push_bounded,
};
use crate::sink::{CaptureReceiver, SinkStats, capture_channel};
use crate::source::AudioSource;
use crate::tracks::{BIT_DEPTH, MAX_WAV_FRAMES, SAMPLE_RATE, TrackSet, TrackSpec, track_file_name};

/// Stop reason when the WAV size limit is reached.
pub const SIZE_LIMIT_REASON: &str =
    "track size limit reached (4 GiB WAV, about 8 h 17 min at 48 kHz / 24-bit)";
/// Failure reason when the source delivers only exact zeros.
pub const SILENCE_REASON: &str = "no audio signal: every sample has been digital silence; the input may be muted or blocked (check System Settings → Privacy & Security → Microphone)";

/// How and where to record.
#[derive(Debug, Clone)]
pub struct RecordConfig {
    pub out_dir: PathBuf,
    /// Episode title, stored in `session.json`.
    pub title: Option<String>,
    /// Set when recording as a guest in a host's room.
    pub remote: Option<RemoteInfo>,
    /// One label per channel; empty means `ch1..chN`.
    pub labels: Vec<String>,
    /// Input channels to record (1-based, any order); empty records every channel.
    pub channels: Vec<u16>,
    /// Ring buffer length between the audio callback and the writer.
    pub ring_seconds: f32,
    /// How often track headers and the manifest are brought up to date on disk.
    pub flush_interval: Duration,
    /// Fail if nothing but exact digital zero arrives for this long; `None` disables the check.
    pub silence_timeout: Option<Duration>,
    /// Stop cleanly once every track holds this many frames.
    pub max_frames: u64,
    /// The app also records video for this take (its `video.json` will follow).
    pub video: bool,
}

impl Default for RecordConfig {
    fn default() -> Self {
        RecordConfig {
            out_dir: PathBuf::new(),
            title: None,
            remote: None,
            labels: Vec::new(),
            channels: Vec::new(),
            ring_seconds: 2.0,
            flush_interval: Duration::from_secs(1),
            silence_timeout: Some(Duration::from_secs(3)),
            max_frames: MAX_WAV_FRAMES,
            video: false,
        }
    }
}

/// Result of a finished recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionSummary {
    pub dir: PathBuf,
    pub frames_written: u64,
    pub dropped_frames: u64,
    pub state: SessionState,
    pub stop_reason: Option<String>,
    /// Set when the final `session.json` could not be written; the tracks are still complete.
    pub manifest_error: Option<String>,
}

/// What a running (or self-stopped) recording looks like right now.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecorderStatus {
    /// False once the writer has stopped on its own (failure, size limit).
    pub running: bool,
    /// Frames since the start, captured and dropped: the session clock.
    pub timeline_frames: u64,
    pub frames_written: u64,
    pub dropped_frames: u64,
    pub xruns: u64,
    pub gaps: u64,
    /// Peak level per channel since the previous status call (1.0 = full scale).
    pub levels: Vec<f32>,
    pub failure: Option<String>,
}

/// The room's clock estimate: the latest value and the changes not yet in the manifest.
#[derive(Default)]
struct RemoteClock {
    latest: Option<(i64, u64)>,
    logged_at: u64,
    pending: Vec<ClockSample>,
}

/// An unchanged estimate is logged again after this long, so a quiet, stable link still
/// leaves samples across the whole take for the merge's offset line.
const CLOCK_RELOG_NS: u64 = 10_000_000_000;

/// A running recording.
pub struct Recorder {
    channels: u16,
    dir: PathBuf,
    markers: Arc<Mutex<Vec<Marker>>>,
    remote_clock: Arc<Mutex<RemoteClock>>,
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

fn track_specs(
    labels: &[String],
    channels: u16,
    chosen: &[u16],
) -> Result<Vec<TrackSpec>, RecorderError> {
    if let Some(&channel) = chosen.iter().find(|&&c| c == 0 || c > channels) {
        return Err(RecorderError::NoSuchChannel { channel, channels });
    }
    let channels_usize = usize::from(channels);
    if !labels.is_empty() && labels.len() != channels_usize {
        return Err(RecorderError::LabelCount {
            labels: labels.len(),
            channels: channels_usize,
        });
    }
    Ok((1..=channels)
        .filter(|index| chosen.is_empty() || chosen.contains(index))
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

/// Why [`Recorder::start`] failed, and whether the files it created hold no audio.
struct StartFailure {
    error: RecorderError,
    discard_files: bool,
}

impl From<RecorderError> for StartFailure {
    fn from(error: RecorderError) -> Self {
        StartFailure {
            error,
            discard_files: true,
        }
    }
}

/// Removes what a failed start created, so the same output directory can be retried.
/// Best effort: the start error is what the caller needs, a leftover file is harmless.
fn remove_session_files(dir: &Path, track_files: &[String], created_dir: bool) {
    for name in track_files
        .iter()
        .map(String::as_str)
        .chain([MANIFEST_FILE, "session.json.tmp"])
    {
        let _ = std::fs::remove_file(dir.join(name));
    }
    if created_dir {
        let _ = std::fs::remove_dir(dir); // only succeeds if nothing else is in it
    }
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl Recorder {
    /// Validates the config, creates the session directory and files, and starts capturing.
    /// If capture cannot start, the files it created are removed again.
    pub fn start(
        source: Box<dyn AudioSource>,
        cfg: RecordConfig,
    ) -> Result<Recorder, RecorderError> {
        let specs = track_specs(&cfg.labels, source.channels(), &cfg.channels)?;
        let created_dir = !cfg.out_dir.exists();
        ensure_empty_dir(&cfg.out_dir)?;
        let dir = cfg.out_dir.clone();
        let names: Vec<String> = specs.iter().map(|s| s.file_name.clone()).collect();
        Self::start_in_dir(source, cfg, specs).map_err(|failure| {
            if failure.discard_files {
                remove_session_files(&dir, &names, created_dir);
            }
            failure.error
        })
    }

    fn start_in_dir(
        mut source: Box<dyn AudioSource>,
        cfg: RecordConfig,
        specs: Vec<TrackSpec>,
    ) -> Result<Recorder, StartFailure> {
        let channels = source.channels();
        let tracks = TrackSet::create_for_input(&cfg.out_dir, &specs, usize::from(channels))?;
        let manifest = SessionManifest {
            format_version: 1,
            title: cfg.title.clone(),
            device: source.device_name(),
            sample_rate: SAMPLE_RATE,
            bit_depth: BIT_DEPTH,
            tracks: specs,
            started_at_unix_ms: unix_ms(),
            first_callback_host_ns: None,
            frames_written: 0,
            dropped_frames: 0,
            gaps: Vec::new(),
            xruns: 0,
            markers: Vec::new(),
            remote: cfg.remote.clone(),
            video: cfg.video,
            timing: Vec::new(),
            state: SessionState::Recording,
            stop_reason: None,
        };
        manifest.write_atomic(&cfg.out_dir)?;

        let ring_frames = (cfg.ring_seconds.max(0.005) * SAMPLE_RATE as f32) as usize;
        let (sink, receiver, stats) = capture_channel(usize::from(channels), ring_frames);
        let stop = Arc::new(AtomicBool::new(false));
        let markers = Arc::new(Mutex::new(Vec::new()));
        let remote_clock = Arc::new(Mutex::new(RemoteClock::default()));
        let writer = {
            let job = WriterJob {
                dir: cfg.out_dir.clone(),
                channels: usize::from(channels),
                flush_interval: cfg.flush_interval,
                silence_frames: cfg
                    .silence_timeout
                    .map(|t| (t.as_secs_f64() * f64::from(SAMPLE_RATE)) as u64),
                max_frames: cfg.max_frames,
                limit_reached: false,
                receiver,
                tracks,
                manifest,
                stats: Arc::clone(&stats),
                stop: Arc::clone(&stop),
                markers: Arc::clone(&markers),
                remote_clock: Arc::clone(&remote_clock),
                anchor_stride: u64::from(SAMPLE_RATE),
            };
            thread::Builder::new()
                .name("podcasto-writer".to_string())
                .spawn(move || job.run())
                .map_err(RecorderError::from)?
        };
        if let Err(error) = source.start(sink) {
            stop.store(true, Ordering::Release);
            stats.fail(error.to_string());
            let captured = writer
                .join()
                .ok()
                .and_then(Result::ok)
                .is_some_and(|s| s.frames_written > 0);
            return Err(StartFailure {
                error,
                discard_files: !captured,
            });
        }
        Ok(Recorder {
            channels,
            dir: cfg.out_dir.clone(),
            markers,
            remote_clock,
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

    /// A snapshot for meters and health displays. Reading resets the level hold.
    pub fn status(&self) -> RecorderStatus {
        let captured = self.stats.frames_captured.load(Ordering::Relaxed);
        let dropped = self.stats.dropped_frames.load(Ordering::Relaxed);
        RecorderStatus {
            running: self.is_running(),
            timeline_frames: captured + dropped,
            frames_written: self.stats.frames_written.load(Ordering::Acquire),
            dropped_frames: dropped,
            xruns: self.stats.xruns.load(Ordering::Relaxed),
            gaps: self.stats.gaps_filled.load(Ordering::Relaxed),
            levels: self.stats.take_peaks(),
            failure: self.stats.failure_message(),
        }
    }

    /// Flags the current moment; saved in `session.json` at the next checkpoint.
    /// Returns the marker's index (for [`Recorder::set_marker_label`]) and the marker.
    pub fn add_marker(&self, label: &str) -> (usize, Marker) {
        let marker = Marker {
            at_frame: self.status_position(),
            label: label.to_string(),
        };
        let mut markers = self.lock_markers();
        markers.push(marker.clone());
        (markers.len() - 1, marker)
    }

    /// Latest host clock offset and its round trip; saved at the next checkpoint. Each
    /// change is also logged with this Mac's time, for the merge's drift estimate.
    pub fn set_remote_clock(&self, offset_ns: i64, rtt_ns: u64) {
        self.set_remote_clock_at(crate::clock::now_ns(), offset_ns, rtt_ns);
    }

    /// [`Self::set_remote_clock`] at a given time on this Mac's clock.
    pub fn set_remote_clock_at(&self, at_ns: u64, offset_ns: i64, rtt_ns: u64) {
        let mut clock = self.remote_clock.lock().unwrap_or_else(|e| e.into_inner());
        let changed = clock.latest != Some((offset_ns, rtt_ns));
        if changed || at_ns.saturating_sub(clock.logged_at) >= CLOCK_RELOG_NS {
            clock.latest = Some((offset_ns, rtt_ns));
            clock.logged_at = at_ns;
            clock.pending.push(ClockSample {
                at_ns,
                offset_ns,
                rtt_ns,
            });
        }
    }

    /// Renames the marker at `index` (in the order they were added).
    pub fn set_marker_label(&self, index: usize, label: &str) -> Result<(), RecorderError> {
        let mut markers = self.lock_markers();
        let marker = markers
            .get_mut(index)
            .ok_or(RecorderError::NoSuchMarker(index))?;
        marker.label = label.to_string();
        Ok(())
    }

    fn lock_markers(&self) -> std::sync::MutexGuard<'_, Vec<Marker>> {
        // A panic while holding this lock leaves plain data behind; keep using it.
        self.markers.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn status_position(&self) -> u64 {
        self.stats.frames_captured.load(Ordering::Relaxed)
            + self.stats.dropped_frames.load(Ordering::Relaxed)
    }

    /// Input channels being recorded (one track each).
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// The session directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// False once the writer has stopped on its own (failure, size limit or panic).
    pub fn is_running(&self) -> bool {
        !self.writer.is_finished()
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
    silence_frames: Option<u64>,
    max_frames: u64,
    limit_reached: bool,
    receiver: CaptureReceiver,
    tracks: TrackSet,
    manifest: SessionManifest,
    stats: Arc<SinkStats>,
    stop: Arc<AtomicBool>,
    markers: Arc<Mutex<Vec<Marker>>>,
    remote_clock: Arc<Mutex<RemoteClock>>,
    /// Least frames between two kept anchors; doubles each time the log is thinned.
    anchor_stride: u64,
}

impl WriterJob {
    fn take_anchors(&mut self) {
        while let Ok(anchor) = self.receiver.anchors.pop() {
            if self
                .manifest
                .timing
                .last()
                .is_some_and(|last| anchor.frame < last.frame + self.anchor_stride)
            {
                continue;
            }
            if self.manifest.timing.len() >= MAX_ANCHORS {
                self.anchor_stride *= 2;
            }
            push_bounded(&mut self.manifest.timing, anchor, MAX_ANCHORS);
        }
    }

    fn room(&self) -> u64 {
        self.max_frames.saturating_sub(self.tracks.frames_written())
    }

    /// Writes up to `frames` frames from the ring buffer; returns how many were written.
    fn write_from_ring(&mut self, frames: usize) -> Result<usize, RecorderError> {
        let samples = frames * self.channels;
        let chunk = self
            .receiver
            .samples
            .read_chunk(samples)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        // The ring holds whole frames and its capacity is a multiple of the channel
        // count, so both slices start and end on frame boundaries.
        let (first, second) = chunk.as_slices();
        self.tracks.write_interleaved(first)?;
        self.tracks.write_interleaved(second)?;
        chunk.commit_all();
        Ok(frames)
    }

    /// Moves every whole frame in the ring buffer into the tracks, inserting silence where
    /// frames were dropped so the timeline stays intact.
    fn drain(&mut self) -> Result<(), RecorderError> {
        loop {
            // Read the sample count before peeking gaps: a gap is published before the
            // frames that follow it, so any frame seen here has its preceding gap visible.
            let available = (self.receiver.samples.slots() / self.channels) as u64;
            let position = self.tracks.frames_written();
            if self.room() == 0 {
                self.limit_reached = available > 0 || !self.receiver.gaps.is_empty();
                return Ok(());
            }
            if let Ok(gap) = self.receiver.gaps.peek().copied()
                && gap.at_frame <= position
            {
                let frames = gap.frames.min(self.room());
                self.tracks.write_silence(frames)?;
                self.manifest.gaps.push(crate::sink::Gap {
                    at_frame: position,
                    frames,
                });
                let _ = self.receiver.gaps.pop();
                continue;
            }
            let until_gap = self
                .receiver
                .gaps
                .peek()
                .map_or(u64::MAX, |g| g.at_frame - position);
            let frames = available.min(until_gap).min(self.room());
            if frames == 0 {
                return Ok(());
            }
            self.write_from_ring(frames as usize)?;
        }
    }

    fn sync_manifest(&mut self) {
        let first = self.stats.first_callback_ns.load(Ordering::Acquire);
        self.manifest.first_callback_host_ns = (first != 0).then_some(first);
        self.manifest.frames_written = self.tracks.frames_written();
        self.manifest.dropped_frames = self.stats.dropped_frames.load(Ordering::Relaxed);
        self.manifest.xruns = self.stats.xruns.load(Ordering::Relaxed);
        self.manifest.markers = self
            .markers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        self.take_anchors();
        let (latest, pending) = {
            let mut clock = self.remote_clock.lock().unwrap_or_else(|e| e.into_inner());
            (clock.latest, std::mem::take(&mut clock.pending))
        };
        if let Some(remote) = self.manifest.remote.as_mut() {
            if let Some((offset, rtt)) = latest {
                remote.clock_offset_ns = Some(offset);
                remote.clock_rtt_ns = Some(rtt);
            }
            for sample in pending {
                push_bounded(&mut remote.clock_log, sample, MAX_CLOCK_SAMPLES);
            }
        }
    }

    fn publish_progress(&self) {
        self.stats
            .frames_written
            .store(self.tracks.frames_written(), Ordering::Release);
        self.stats
            .gaps_filled
            .store(self.manifest.gaps.len() as u64, Ordering::Relaxed);
    }

    /// Track headers must reach disk; a manifest write failure is retried next time.
    fn checkpoint(&mut self) -> Result<(), RecorderError> {
        self.tracks.flush()?;
        self.sync_manifest();
        let _ = self.manifest.write_atomic(&self.dir);
        Ok(())
    }

    fn silence_timed_out(&self) -> bool {
        self.silence_frames.is_some_and(|limit| {
            !self.stats.signal_seen.load(Ordering::Relaxed)
                && self.stats.frames_captured.load(Ordering::Relaxed) >= limit
        })
    }

    fn record_loop(&mut self) -> Result<(), RecorderError> {
        let mut last_flush = Instant::now();
        loop {
            let stopping =
                self.stop.load(Ordering::Acquire) || self.stats.failed.load(Ordering::Acquire);
            self.drain()?;
            self.publish_progress();
            if stopping || self.limit_reached {
                return Ok(());
            }
            if self.silence_timed_out() {
                self.stats.fail(SILENCE_REASON.to_string());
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
        self.publish_progress();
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
        let stop_reason =
            failure.or_else(|| self.limit_reached.then(|| SIZE_LIMIT_REASON.to_string()));
        self.manifest.stop_reason = stop_reason.clone();
        let manifest_error = self.manifest.write_atomic(&self.dir).err().map(|e| {
            let _ = std::fs::remove_file(self.dir.join("session.json.tmp"));
            e.to_string()
        });
        Ok(SessionSummary {
            dir: self.dir,
            frames_written: self.manifest.frames_written,
            dropped_frames: self.manifest.dropped_frames,
            state: self.manifest.state,
            stop_reason,
            manifest_error,
        })
    }
}
