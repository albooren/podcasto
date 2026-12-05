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

fn crossings(samples: &[i32]) -> usize {
    samples
        .windows(2)
        .filter(|w| (w[0] < 0) != (w[1] < 0))
        .count()
}

#[test]
fn records_only_the_chosen_channels() {
    let tmp = temp_dir();
    let out = tmp.path().join("s");
    let cfg = RecordConfig {
        channels: vec![3, 1],
        ..config(out.clone(), &["Sen", "loop L", "Deniz", "loop R"])
    };
    let rec = Recorder::start(Box::new(SyntheticSource::new(4)), cfg).unwrap();
    assert_eq!(rec.channels(), 4, "meters still cover every input channel");
    thread::sleep(Duration::from_millis(500));
    let summary = rec.stop().unwrap();

    let mut names: Vec<String> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".wav"))
        .collect();
    names.sort();
    assert_eq!(names, ["track-01-sen.wav", "track-03-deniz.wav"]);
    let first = read_track(&out, "track-01-sen.wav");
    let third = read_track(&out, "track-03-deniz.wav");
    assert_eq!(first.len() as u64, summary.frames_written);
    assert_eq!(third.len(), first.len());
    // Channel 1 is a 220 Hz tone, channel 3 a 660 Hz one: each file holds its own channel.
    let ratio = crossings(&third) as f64 / crossings(&first) as f64;
    assert!((ratio - 3.0).abs() < 0.2, "ratio {ratio}");

    let m = SessionManifest::read(&out).unwrap();
    let tracks: Vec<(u16, &str)> = m
        .tracks
        .iter()
        .map(|t| (t.index, t.label.as_str()))
        .collect();
    assert_eq!(tracks, [(1, "Sen"), (3, "Deniz")]);
}

#[test]
fn chosen_channel_must_exist() {
    let tmp = temp_dir();
    let out = tmp.path().join("s");
    let cfg = RecordConfig {
        channels: vec![1, 5],
        ..config(out.clone(), &[])
    };
    let err = Recorder::start(Box::new(SyntheticSource::new(4)), cfg)
        .err()
        .unwrap();
    assert!(
        matches!(
            err,
            RecorderError::NoSuchChannel {
                channel: 5,
                channels: 4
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

// ---- final-review fixes ----

use recorder::sink::SinkStats;

/// Hook run on the source thread before the script, with the shared counters.
type BeforeHook = Box<dyn FnOnce(&SinkStats) + Send>;

/// Fixture: replays a scripted list of (interleaved block, pause) pushes, then idles until stopped.
struct ScriptedSource {
    channels: u16,
    script: Vec<(Vec<f32>, Duration)>,
    before: Option<BeforeHook>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl ScriptedSource {
    fn new(channels: u16, script: Vec<(Vec<f32>, Duration)>) -> ScriptedSource {
        ScriptedSource {
            channels,
            script,
            before: None,
            stop: Arc::new(AtomicBool::new(false)),
            handle: None,
        }
    }
}

impl AudioSource for ScriptedSource {
    fn device_name(&self) -> String {
        "Scripted fixture".to_string()
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn start(&mut self, mut sink: CaptureSink) -> Result<(), RecorderError> {
        let stop = Arc::clone(&self.stop);
        let script = std::mem::take(&mut self.script);
        let before = self.before.take();
        self.handle = Some(thread::spawn(move || {
            if let Some(f) = before {
                f(&sink.stats());
            }
            for (block, pause) in script {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                sink.push_interleaved(&block);
                thread::sleep(pause);
            }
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

fn wait_until_stopped(rec: &Recorder, max: Duration) {
    let deadline = Instant::now() + max;
    while rec.is_running() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn digital_silence_fails_with_permission_hint() {
    let tmp = temp_dir();
    let out = tmp.path().join("silent");
    let script = (0..40)
        .map(|_| (vec![0.0; 480], Duration::from_millis(5)))
        .collect();
    let cfg = RecordConfig {
        silence_timeout: Some(Duration::from_millis(300)),
        ..config(out.clone(), &[])
    };
    let rec = Recorder::start(Box::new(ScriptedSource::new(1, script)), cfg).unwrap();
    wait_until_stopped(&rec, Duration::from_secs(3));
    let summary = rec.stop().unwrap();
    assert_eq!(summary.state, SessionState::Failed);
    let reason = summary.stop_reason.unwrap();
    assert!(reason.contains("digital silence"), "{reason}");
    assert!(reason.contains("Microphone"), "{reason}");
}

#[test]
fn silence_allowed_when_watchdog_disabled() {
    let tmp = temp_dir();
    let out = tmp.path().join("silent ok");
    let script = (0..40)
        .map(|_| (vec![0.0; 480], Duration::from_millis(5)))
        .collect();
    let cfg = RecordConfig {
        silence_timeout: None,
        ..config(out, &[])
    };
    let rec = Recorder::start(Box::new(ScriptedSource::new(1, script)), cfg).unwrap();
    thread::sleep(Duration::from_millis(400));
    assert_eq!(rec.stop().unwrap().state, SessionState::Finished);
}

#[test]
fn dropped_frames_are_padded_with_silence_and_logged() {
    let tmp = temp_dir();
    let out = tmp.path().join("overrun");
    // Ring holds 480 frames; a 2000-frame burst overflows by 1520 frames at timeline frame 480.
    let script = vec![
        (vec![0.25; 2000], Duration::from_millis(100)),
        (vec![0.5; 480], Duration::from_millis(10)),
    ];
    let cfg = RecordConfig {
        ring_seconds: 0.01,
        ..config(out.clone(), &[])
    };
    let rec = Recorder::start(Box::new(ScriptedSource::new(1, script)), cfg).unwrap();
    thread::sleep(Duration::from_millis(300));
    let summary = rec.stop().unwrap();
    assert_eq!(summary.dropped_frames, 1520);
    let s = read_track(&out, "track-01-ch1.wav");
    assert_eq!(s.len(), 2480);
    assert!(s[..480].iter().all(|&x| x == 2_097_152));
    assert!(s[480..2000].iter().all(|&x| x == 0));
    assert!(s[2000..].iter().all(|&x| x == 4_194_304));
    let m = SessionManifest::read(&out).unwrap();
    assert_eq!(m.gaps.len(), 1);
    assert_eq!((m.gaps[0].at_frame, m.gaps[0].frames), (480, 1520));
}

#[test]
fn xruns_are_counted_in_manifest() {
    let tmp = temp_dir();
    let out = tmp.path().join("xrun");
    let mut source = ScriptedSource::new(1, vec![(vec![0.1; 480], Duration::from_millis(10))]);
    source.before = Some(Box::new(|stats: &SinkStats| {
        stats.note_xrun();
        stats.note_xrun();
    }));
    let rec = Recorder::start(Box::new(source), config(out.clone(), &[])).unwrap();
    thread::sleep(Duration::from_millis(100));
    let summary = rec.stop().unwrap();
    assert_eq!(summary.state, SessionState::Finished);
    assert_eq!(SessionManifest::read(&out).unwrap().xruns, 2);
}

#[test]
fn size_limit_stops_cleanly_with_reason() {
    let tmp = temp_dir();
    let out = tmp.path().join("limit");
    let cfg = RecordConfig {
        max_frames: 4_801, // not a multiple of the 480-frame block, so overshoot is visible
        ..config(out.clone(), &[])
    };
    let rec = Recorder::start(Box::new(SyntheticSource::new(1)), cfg).unwrap();
    wait_until_stopped(&rec, Duration::from_secs(3));
    assert!(!rec.is_running());
    let summary = rec.stop().unwrap();
    assert_eq!(summary.state, SessionState::Finished);
    assert_eq!(summary.frames_written, 4_801);
    assert!(summary.stop_reason.unwrap().contains("4 GiB"));
    assert_eq!(read_track(&out, "track-01-ch1.wav").len(), 4_801);
}

#[cfg(unix)]
fn set_mode(dir: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(unix)]
#[test]
fn manifest_checkpoint_failure_does_not_stop_audio() {
    let tmp = temp_dir();
    let out = tmp.path().join("ro checkpoint");
    let cfg = RecordConfig {
        flush_interval: Duration::from_millis(100),
        ..config(out.clone(), &[])
    };
    let rec = Recorder::start(Box::new(SyntheticSource::new(1)), cfg).unwrap();
    set_mode(&out, 0o555); // session.json.tmp can no longer be created
    thread::sleep(Duration::from_millis(500));
    let running = rec.is_running();
    set_mode(&out, 0o755);
    assert!(
        running,
        "recording stopped because the manifest could not be written"
    );
    let summary = rec.stop().unwrap();
    assert_eq!(summary.state, SessionState::Finished);
    assert_eq!(
        SessionManifest::read(&out).unwrap().state,
        SessionState::Finished
    );
}

#[cfg(unix)]
#[test]
fn final_manifest_failure_still_returns_summary() {
    let tmp = temp_dir();
    let out = tmp.path().join("ro final");
    let rec = Recorder::start(Box::new(SyntheticSource::new(1)), config(out.clone(), &[])).unwrap();
    thread::sleep(Duration::from_millis(200));
    set_mode(&out, 0o555);
    let result = rec.stop();
    set_mode(&out, 0o755);
    let summary = result.expect("summary must survive a manifest write failure");
    assert_eq!(summary.state, SessionState::Finished);
    assert!(summary.manifest_error.is_some());
    assert!(read_track(&out, "track-01-ch1.wav").len() > 4800);
}

// ---- deferred minors ----

/// Fixture: a device that refuses to start its stream.
struct RefusingSource;

impl AudioSource for RefusingSource {
    fn device_name(&self) -> String {
        "Refusing fixture".to_string()
    }
    fn channels(&self) -> u16 {
        2
    }
    fn start(&mut self, _sink: CaptureSink) -> Result<(), RecorderError> {
        Err(RecorderError::Audio("stream could not start".to_string()))
    }
    fn stop(&mut self) {}
}

#[test]
fn failed_start_removes_created_session_dir() {
    let tmp = temp_dir();
    let out = tmp.path().join("never started");
    assert!(Recorder::start(Box::new(RefusingSource), config(out.clone(), &[])).is_err());
    assert!(!out.exists(), "session dir left behind");
}

#[test]
fn failed_start_empties_existing_dir_for_retry() {
    let tmp = temp_dir();
    let out = tmp.path().join("retry");
    std::fs::create_dir(&out).unwrap();
    assert!(Recorder::start(Box::new(RefusingSource), config(out.clone(), &[])).is_err());
    assert!(out.exists());
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
    let rec = Recorder::start(Box::new(SyntheticSource::new(1)), config(out, &[])).unwrap();
    rec.stop().unwrap();
}

#[test]
fn slow_writer_keeps_timeline_intact() {
    let tmp = temp_dir();
    let out = tmp.path().join("slow writer");
    // The writer wakes every 5 ms; 480 frames arrive every 1 ms into a 240-frame ring,
    // so it cannot keep up. A final small block after a pause publishes the last gap.
    let mut script: Vec<(Vec<f32>, Duration)> = (0..60)
        .map(|_| (vec![0.1; 480], Duration::from_millis(1)))
        .collect();
    script.last_mut().unwrap().1 = Duration::from_millis(60);
    script.push((vec![0.1; 100], Duration::from_millis(10)));
    let cfg = RecordConfig {
        ring_seconds: 0.005,
        ..config(out.clone(), &[])
    };
    let rec = Recorder::start(Box::new(ScriptedSource::new(1, script)), cfg).unwrap();
    thread::sleep(Duration::from_millis(400));
    let summary = rec.stop().unwrap();

    assert!(
        summary.dropped_frames > 0,
        "writer kept up; test is not exercising overrun"
    );
    let samples = read_track(&out, "track-01-ch1.wav");
    assert_eq!(samples.len() as u64, 60 * 480 + 100);
    let zeros = samples.iter().filter(|&&s| s == 0).count() as u64;
    assert_eq!(zeros, summary.dropped_frames);
    assert!(samples.iter().all(|&s| s == 0 || s == 838_861));
    let m = SessionManifest::read(&out).unwrap();
    assert_eq!(
        m.gaps.iter().map(|g| g.frames).sum::<u64>(),
        summary.dropped_frames
    );
}

// ---- studio app: status snapshot ----

#[test]
fn status_reports_levels_and_progress() {
    let tmp = temp_dir();
    let out = tmp.path().join("status");
    let rec = Recorder::start(Box::new(SyntheticSource::new(2)), config(out.clone(), &[])).unwrap();
    thread::sleep(Duration::from_millis(300));
    let status = rec.status();
    assert!(status.running);
    assert_eq!(rec.channels(), 2);
    assert_eq!(rec.dir(), out.as_path());
    assert!(status.timeline_frames >= 9_600, "{status:?}");
    assert_eq!(status.levels.len(), 2);
    for level in &status.levels {
        assert!((level - 0.5).abs() < 0.01, "{status:?}");
    }
    assert!(status.failure.is_none());
    rec.stop().unwrap();
}

#[test]
fn status_after_self_stop_is_not_running() {
    let tmp = temp_dir();
    let out = tmp.path().join("self stop");
    let cfg = RecordConfig {
        max_frames: 4_801,
        ..config(out, &[])
    };
    let rec = Recorder::start(Box::new(SyntheticSource::new(1)), cfg).unwrap();
    wait_until_stopped(&rec, Duration::from_secs(3));
    let status = rec.status();
    assert!(!status.running);
    assert_eq!(status.frames_written, 4_801);
    assert!(status.failure.is_none());
    assert_eq!(rec.stop().unwrap().frames_written, 4_801);
}

// ---- studio app: markers ----

#[test]
fn markers_are_saved_with_position() {
    let tmp = temp_dir();
    let out = tmp.path().join("markers");
    let cfg = RecordConfig {
        title: Some("Bölüm 42".to_string()),
        ..config(out.clone(), &[])
    };
    let rec = Recorder::start(Box::new(SyntheticSource::new(1)), cfg).unwrap();
    thread::sleep(Duration::from_millis(200));
    let (index, marker) = rec.add_marker("");
    assert_eq!(index, 0);
    assert!(marker.at_frame > 0);
    rec.set_marker_label(0, "Güzel an").unwrap();
    thread::sleep(Duration::from_millis(100));
    let summary = rec.stop().unwrap();
    let m = SessionManifest::read(&out).unwrap();
    assert_eq!(m.title.as_deref(), Some("Bölüm 42"));
    assert_eq!(m.markers.len(), 1);
    assert_eq!(m.markers[0].label, "Güzel an");
    assert_eq!(m.markers[0].at_frame, marker.at_frame);
    assert!(m.markers[0].at_frame <= summary.frames_written);
}

#[test]
fn markers_reach_checkpoint() {
    let tmp = temp_dir();
    let out = tmp.path().join("marker checkpoint");
    let cfg = RecordConfig {
        flush_interval: Duration::from_millis(100),
        ..config(out.clone(), &[])
    };
    let rec = Recorder::start(Box::new(SyntheticSource::new(1)), cfg).unwrap();
    rec.add_marker("Kes: telefon çaldı");
    thread::sleep(Duration::from_millis(300));
    let mid = SessionManifest::read(&out).unwrap();
    assert_eq!(mid.state, SessionState::Recording);
    assert_eq!(mid.markers.len(), 1);
    rec.stop().unwrap();
}

#[test]
fn set_marker_label_rejects_unknown_index() {
    let tmp = temp_dir();
    let rec = Recorder::start(
        Box::new(SyntheticSource::new(1)),
        config(tmp.path().join("no marker"), &[]),
    )
    .unwrap();
    let err = rec.set_marker_label(3, "x").unwrap_err();
    assert!(matches!(err, RecorderError::NoSuchMarker(3)), "{err}");
    rec.stop().unwrap();
}

// ---- remote guests: sync data in session.json ----

#[test]
fn remote_info_and_clock_are_saved() {
    let tmp = temp_dir();
    let out = tmp.path().join("guest");
    let cfg = RecordConfig {
        remote: Some(recorder::manifest::RemoteInfo {
            room_id: "room1".into(),
            participant_id: 3,
            host_start_ns: 777,
            clock_offset_ns: None,
            clock_rtt_ns: None,
            clock_log: Vec::new(),
        }),
        ..config(out.clone(), &[])
    };
    let rec = Recorder::start(Box::new(SyntheticSource::new(1)), cfg).unwrap();
    rec.set_remote_clock(-1_500, 2_000);
    thread::sleep(Duration::from_millis(100));
    rec.stop().unwrap();
    let remote = SessionManifest::read(&out).unwrap().remote.unwrap();
    assert_eq!(remote.room_id, "room1");
    assert_eq!(remote.participant_id, 3);
    assert_eq!(remote.host_start_ns, 777);
    assert_eq!(remote.clock_offset_ns, Some(-1_500));
    assert_eq!(remote.clock_rtt_ns, Some(2_000));
}

#[test]
fn anchors_are_logged_once_a_second() {
    let tmp = temp_dir();
    let out = tmp.path().join("timing");
    let rec = Recorder::start(Box::new(SyntheticSource::new(1)), config(out.clone(), &[])).unwrap();
    thread::sleep(Duration::from_millis(3200));
    rec.stop().unwrap();
    let m = SessionManifest::read(&out).unwrap();
    assert!((3..=4).contains(&m.timing.len()), "{:?}", m.timing);
    for w in m.timing.windows(2) {
        assert!(
            w[1].frame > w[0].frame && w[1].host_ns > w[0].host_ns,
            "{w:?}"
        );
        let rate = (w[1].frame - w[0].frame) as f64 / ((w[1].host_ns - w[0].host_ns) as f64 / 1e9);
        assert!((40_000.0..56_000.0).contains(&rate), "{rate}");
    }
}

#[test]
fn clock_samples_are_logged_when_the_estimate_changes() {
    use recorder::manifest::RemoteInfo;
    let tmp = temp_dir();
    let out = tmp.path().join("clock");
    let cfg = RecordConfig {
        remote: Some(RemoteInfo {
            room_id: "r".into(),
            participant_id: 1,
            host_start_ns: 1,
            clock_offset_ns: None,
            clock_rtt_ns: None,
            clock_log: Vec::new(),
        }),
        ..config(out.clone(), &[])
    };
    let rec = Recorder::start(Box::new(SyntheticSource::new(1)), cfg).unwrap();
    rec.set_remote_clock(5_000, 900);
    rec.set_remote_clock(5_000, 900);
    rec.set_remote_clock(6_000, 800);
    thread::sleep(Duration::from_millis(200));
    rec.stop().unwrap();
    let log = SessionManifest::read(&out)
        .unwrap()
        .remote
        .unwrap()
        .clock_log;
    assert_eq!(
        log.iter()
            .map(|s| (s.offset_ns, s.rtt_ns))
            .collect::<Vec<_>>(),
        vec![(5_000, 900), (6_000, 800)]
    );
    assert!(log[0].at_ns > 0 && log[1].at_ns >= log[0].at_ns);
}

#[test]
fn an_unchanged_clock_estimate_is_logged_again_every_ten_seconds() {
    use recorder::manifest::RemoteInfo;
    let tmp = temp_dir();
    let out = tmp.path().join("relog");
    let cfg = RecordConfig {
        remote: Some(RemoteInfo {
            room_id: "r".into(),
            participant_id: 1,
            host_start_ns: 1,
            clock_offset_ns: None,
            clock_rtt_ns: None,
            clock_log: Vec::new(),
        }),
        ..config(out.clone(), &[])
    };
    let rec = Recorder::start(Box::new(SyntheticSource::new(1)), cfg).unwrap();
    let t = 1_000_000_000_000u64;
    rec.set_remote_clock_at(t, 7_000, 500);
    rec.set_remote_clock_at(t + 5_000_000_000, 7_000, 500);
    rec.set_remote_clock_at(t + 11_000_000_000, 7_000, 500);
    thread::sleep(Duration::from_millis(200));
    rec.stop().unwrap();
    let log = SessionManifest::read(&out)
        .unwrap()
        .remote
        .unwrap()
        .clock_log;
    assert_eq!(
        log.iter().map(|s| s.at_ns).collect::<Vec<_>>(),
        vec![t, t + 11_000_000_000]
    );
}

#[test]
fn promised_video_is_recorded_in_the_manifest() {
    let tmp = temp_dir();
    let out = tmp.path().join("video");
    let cfg = RecordConfig {
        video: true,
        ..config(out.clone(), &[])
    };
    let rec = Recorder::start(Box::new(SyntheticSource::new(1)), cfg).unwrap();
    rec.stop().unwrap();
    assert!(SessionManifest::read(&out).unwrap().video);
    let plain = tmp.path().join("plain");
    Recorder::start(
        Box::new(SyntheticSource::new(1)),
        config(plain.clone(), &[]),
    )
    .unwrap()
    .stop()
    .unwrap();
    assert!(!SessionManifest::read(&plain).unwrap().video);
}
