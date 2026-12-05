//! Engine tests: real pipeline, test-tone source, and a fixture source that fails mid-recording.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use recorder::RecorderError;
use recorder::engine::{RecordConfig, Recorder};
use recorder::manifest::{SessionManifest, SessionState};
use recorder::sink::CaptureSink;
use recorder::source::{AudioSource, SyntheticSource};

fn temp_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("podcasto test ")
        .tempdir()
        .unwrap()
}

fn config(out_dir: PathBuf, labels: &[&str]) -> RecordConfig {
    RecordConfig {
        out_dir,
        labels: labels.iter().map(|s| s.to_string()).collect(),
        ..RecordConfig::default()
    }
}

fn read_track(dir: &Path, name: &str) -> Vec<i32> {
    hound::WavReader::open(dir.join(name))
        .unwrap()
        .into_samples::<i32>()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn records_synthetic_for_one_second() {
    let tmp = temp_dir();
    let out = tmp.path().join("session one");
    let rec = Recorder::start(Box::new(SyntheticSource::new(2)), config(out.clone(), &[])).unwrap();
    thread::sleep(Duration::from_secs(1));
    let summary = rec.stop().unwrap();

    assert_eq!(summary.state, SessionState::Finished);
    assert_eq!(summary.dropped_frames, 0);
    assert!(
        (47_040..=48_960).contains(&summary.frames_written),
        "{}",
        summary.frames_written
    );
    let ch1 = read_track(&out, "track-01-ch1.wav");
    let ch2 = read_track(&out, "track-02-ch2.wav");
    assert_eq!(ch1.len() as u64, summary.frames_written);
    assert_eq!(ch2.len(), ch1.len());
    let peak = ch1.iter().map(|s| s.abs()).max().unwrap();
    assert!(peak > (0.4 * 8_388_607.0) as i32, "peak {peak}");

    let m = SessionManifest::read(&out).unwrap();
    assert_eq!(m.state, SessionState::Finished);
    assert_eq!(m.frames_written, summary.frames_written);
    assert!(m.first_callback_host_ns.is_some());
    assert_eq!(m.device, "Test tone (2 ch)");
}

#[test]
fn refuses_non_empty_output_dir() {
    let tmp = temp_dir();
    let out = tmp.path().join("existing");
    std::fs::create_dir(&out).unwrap();
    std::fs::write(out.join("keep.txt"), b"keep").unwrap();
    let err = Recorder::start(Box::new(SyntheticSource::new(1)), config(out.clone(), &[]))
        .err()
        .unwrap();
    assert!(matches!(err, RecorderError::OutputDirNotEmpty(_)), "{err}");
    assert_eq!(std::fs::read(out.join("keep.txt")).unwrap(), b"keep");
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1);
}

#[test]
fn accepts_existing_empty_output_dir() {
    let tmp = temp_dir();
    let out = tmp.path().join("empty");
    std::fs::create_dir(&out).unwrap();
    let rec = Recorder::start(Box::new(SyntheticSource::new(1)), config(out, &[])).unwrap();
    assert_eq!(rec.stop().unwrap().state, SessionState::Finished);
}

#[test]
fn labels_must_match_channels() {
    let tmp = temp_dir();
    let out = tmp.path().join("s");
    let err = Recorder::start(
        Box::new(SyntheticSource::new(2)),
        config(out.clone(), &["a", "b", "c"]),
    )
    .err()
    .unwrap();
    assert!(
        matches!(
            err,
            RecorderError::LabelCount {
                labels: 3,
                channels: 2
            }
        ),
        "{err}"
    );
    assert!(!out.exists());
}

/// Fixture: delivers 0.3 s of audio, then reports a device failure like an unplugged USB mic.
struct FailingSource {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl AudioSource for FailingSource {
    fn device_name(&self) -> String {
        "Failing fixture".to_string()
    }
    fn channels(&self) -> u16 {
        1
    }
    fn start(&mut self, mut sink: CaptureSink) -> Result<(), RecorderError> {
        let stop = Arc::clone(&self.stop);
        self.handle = Some(thread::spawn(move || {
            for _ in 0..30 {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                sink.push_interleaved(&[0.25; 480]);
                thread::sleep(Duration::from_millis(10));
            }
            sink.stats().fail("device unplugged".to_string());
        }));
        Ok(())
    }
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[test]
fn source_error_finalizes_files() {
    let tmp = temp_dir();
    let out = tmp.path().join("failing");
    let source = FailingSource {
        stop: Arc::new(AtomicBool::new(false)),
        handle: None,
    };
    let rec = Recorder::start(Box::new(source), config(out.clone(), &["mic"])).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !rec.is_failed() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(rec.is_failed());
    let summary = rec.stop().unwrap();
    assert_eq!(summary.state, SessionState::Failed);
    assert_eq!(summary.stop_reason.as_deref(), Some("device unplugged"));
    assert_eq!(read_track(&out, "track-01-mic.wav").len(), 14_400);
    let m = SessionManifest::read(&out).unwrap();
    assert_eq!(m.state, SessionState::Failed);
    assert_eq!(m.stop_reason.as_deref(), Some("device unplugged"));
}
