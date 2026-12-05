//! Merge on synthetic sessions: known offsets and drift, the package's shape, problems.

use std::fs;
use std::path::Path;

use merge::align::{Confidence, Method, place};
use merge::fit::fit;
use merge::loudness::gain_for;
use merge::resample::render;
use merge::{Options, merge};
use recorder::manifest::{
    ClockSample, Marker, RemoteInfo, SessionManifest, SessionState, TimingAnchor,
};
use recorder::tracks::TrackSpec;

const T0: u64 = 5_000_000_000_000;
const G0: u64 = 9_000_000_000_000;

fn manifest(name: &str, frames: u64, timing: Vec<TimingAnchor>) -> SessionManifest {
    SessionManifest {
        format_version: 1,
        title: Some("Bölüm".into()),
        device: "test".into(),
        sample_rate: 48_000,
        bit_depth: 24,
        tracks: vec![TrackSpec {
            index: 1,
            label: name.into(),
            file_name: format!("track-01-{}.wav", name.to_lowercase()),
        }],
        started_at_unix_ms: 1_000_000,
        first_callback_host_ns: timing.first().map(|a| a.host_ns),
        frames_written: frames,
        dropped_frames: 0,
        gaps: Vec::new(),
        xruns: 0,
        markers: Vec::new(),
        remote: None,
        timing,
        video: false,
        state: SessionState::Finished,
        stop_reason: None,
    }
}

/// Anchors once a second for a device running `ppm` fast against its Mac's clock.
fn anchors(start_ns: u64, seconds: u64, ppm: f64) -> Vec<TimingAnchor> {
    (0..=seconds)
        .map(|k| TimingAnchor {
            frame: k * 48_000,
            host_ns: start_ns + (k as f64 * 1e9 / (1.0 + ppm * 1e-6)).round() as u64,
        })
        .collect()
}

/// A guest whose first frame is at host time T0 + `start_s`.
fn guest(frames: u64, start_s: f64, ppm: f64, samples: usize, rtt_ns: u64) -> SessionManifest {
    let offset = T0 as i64 + (start_s * 1e9) as i64 - G0 as i64;
    let mut m = manifest("Deniz", frames, anchors(G0, frames / 48_000, ppm));
    m.remote = Some(RemoteInfo {
        room_id: "r".into(),
        participant_id: 1,
        host_start_ns: T0,
        clock_offset_ns: Some(offset),
        clock_rtt_ns: Some(rtt_ns),
        clock_log: (0..samples as u64)
            .map(|i| ClockSample {
                // Spread over the take, as a guest that stays connected would log them.
                at_ns: G0 + i * frames * 1_000_000_000 / 48_000 / samples.max(1) as u64,
                offset_ns: offset,
                rtt_ns,
            })
            .collect(),
    });
    m
}

fn write_wav(path: &Path, samples: &[f32]) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 48_000,
        bits_per_sample: 24,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for s in samples {
        w.write_sample((s * 8_388_607.0).round() as i32).unwrap();
    }
    w.finalize().unwrap();
}

fn read_wav(path: &Path) -> Vec<f32> {
    hound::WavReader::open(path)
        .unwrap()
        .into_samples::<i32>()
        .map(|s| s.unwrap() as f32 / 8_388_608.0)
        .collect()
}

fn session(root: &Path, host: &SessionManifest, host_audio: &[f32]) {
    fs::create_dir_all(root).unwrap();
    host.write_atomic(root).unwrap();
    write_wav(&root.join(&host.tracks[0].file_name), host_audio);
}

fn add_guest(root: &Path, folder: &str, m: &SessionManifest, audio: &[f32]) {
    let dir = root.join("konuklar").join(folder);
    fs::create_dir_all(&dir).unwrap();
    m.write_atomic(&dir).unwrap();
    write_wav(&dir.join(&m.tracks[0].file_name), audio);
}

#[test]
fn fit_recovers_a_line() {
    let points: Vec<(f64, f64)> = (0..10).map(|x| (x as f64, 5.0 + 2.0 * x as f64)).collect();
    let (line, residual) = fit(&points).unwrap();
    assert!((line.a - 5.0).abs() < 1e-9 && (line.b - 2.0).abs() < 1e-9);
    assert!(residual < 1e-9);
    assert!(fit(&points[..1]).is_none());
}

#[test]
fn place_known_offset_and_drift() {
    let host = manifest("Sen", 10 * 48_000, anchors(T0, 10, 0.0));
    let g = guest(10 * 48_000, 1.5, 50.0, 5, 2_000_000);
    let p = place(&host, &g);
    assert_eq!(p.method, Method::Clock);
    assert!((p.offset_frames - 72_000.0).abs() < 1.0, "{p:?}");
    assert!((p.drift_ppm() - 50.0).abs() < 0.5, "{p:?}");
    assert_eq!(p.confidence, Confidence::Yuksek);
    assert!((p.uncertainty_ms.unwrap() - 1.0).abs() < 0.01, "{p:?}");
}

#[test]
fn few_samples_or_slow_link_is_medium_confidence() {
    let host = manifest("Sen", 10 * 48_000, anchors(T0, 10, 0.0));
    let p = place(&host, &guest(10 * 48_000, 1.5, 0.0, 2, 2_000_000));
    assert_eq!(p.confidence, Confidence::Orta);
    let p = place(&host, &guest(10 * 48_000, 1.5, 0.0, 5, 40_000_000));
    assert_eq!(p.confidence, Confidence::Orta);
}

#[test]
fn guest_without_clock_uses_wall_clock_and_low_confidence() {
    let host = manifest("Sen", 10 * 48_000, anchors(T0, 10, 0.0));
    let mut g = guest(10 * 48_000, 1.5, 0.0, 0, 0);
    let remote = g.remote.as_mut().unwrap();
    remote.clock_offset_ns = None;
    remote.clock_rtt_ns = None;
    g.started_at_unix_ms = host.started_at_unix_ms + 2_000;
    let p = place(&host, &g);
    assert_eq!(
        (p.method, p.confidence),
        (Method::WallClock, Confidence::Dusuk)
    );
    assert!((p.offset_frames - 96_000.0).abs() < 1.0, "{p:?}");
    assert!(p.uncertainty_ms.is_none());
}

#[test]
fn resample_identity_is_exact() {
    let x: Vec<f32> = (0..1000).map(|i| (i as f32 * 0.37).sin()).collect();
    assert_eq!(render(&x, 0.0, 1.0, 1000), x);
    let shifted = render(&x, 3.0, 1.0, 1000);
    assert_eq!(&shifted[..3], &[0.0; 3]);
    assert_eq!(&shifted[3..], &x[..997]);
}

#[test]
fn resample_shifted_sine_matches() {
    let f = 1000.0 / 48_000.0;
    let x: Vec<f32> = (0..48_000)
        .map(|i| (2.0 * std::f64::consts::PI * f * i as f64).sin() as f32)
        .collect();
    let (offset, ratio) = (10.25, 1.0001);
    let y = render(&x, offset, ratio, 48_000);
    let mut worst = 0.0f64;
    for (n, v) in y.iter().enumerate().skip(64).take(47_000) {
        let u = (n as f64 - offset) / ratio;
        let want = (2.0 * std::f64::consts::PI * f * u).sin();
        worst = worst.max((*v as f64 - want).abs());
    }
    assert!(worst < 1e-3, "{worst}");
}

#[test]
fn mixdown_limited_by_true_peak() {
    let mut mix: Vec<f32> = (0..96_000)
        .map(|i| 0.01 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48_000.0).sin())
        .collect();
    mix[50_000] = 1.0;
    let g = gain_for(-16.0, -1.0, &mix);
    assert!(g.limited_by_peak, "{g:?}");
    assert!(g.true_peak_after_db.unwrap() <= -0.9, "{g:?}");
    let quiet: Vec<f32> = (0..96_000)
        .map(|i| 0.1 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48_000.0).sin())
        .collect();
    let g = gain_for(-16.0, -1.0, &quiet);
    assert!(!g.limited_by_peak, "{g:?}");
    assert!((g.lufs_after.unwrap() + 16.0).abs() < 0.1, "{g:?}");
}

#[test]
fn merge_writes_equal_length_package() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("2026-12-05 Bölüm");
    let mut host = manifest("Sen", 96_000, anchors(T0, 2, 0.0));
    host.markers = vec![Marker {
        at_frame: 48_000,
        label: "giriş".into(),
    }];
    session(&root, &host, &vec![0.1; 96_000]);
    add_guest(
        &root,
        "01 Deniz",
        &guest(48_000, 0.5, 0.0, 3, 1_000_000),
        &vec![0.5; 48_000],
    );

    let report = merge(&root, &Options::default()).unwrap();
    let out = root.join("teslim");
    assert_eq!(report.sources.len(), 2, "{report:?}");
    assert!(report.problems.is_empty(), "{report:?}");
    let g = &report.sources[1];
    assert_eq!(
        (g.person.as_str(), g.file.as_str()),
        ("Deniz", "02 Deniz.wav")
    );
    assert!((g.offset_ms - 500.0).abs() < 0.05, "{g:?}");
    for file in ["01 Sen.wav", "02 Deniz.wav", "karisim.wav"] {
        assert_eq!(read_wav(&out.join(file)).len(), 96_000, "{file}");
    }
    let deniz = read_wav(&out.join("02 Deniz.wav"));
    assert!(deniz[..23_900].iter().all(|s| s.abs() < 1e-3));
    assert!(deniz[24_100..71_900].iter().all(|s| (s - 0.5).abs() < 1e-3));
    assert!(deniz[72_100..].iter().all(|s| s.abs() < 1e-3));
    assert_eq!(
        read_wav(&out.join("01 Sen.wav")),
        read_wav(&root.join("track-01-sen.wav"))
    );
    let labels = fs::read_to_string(out.join("isaretler.txt")).unwrap();
    assert_eq!(labels, "1.000000\t1.000000\tgiriş\n");
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("birlestirme.json")).unwrap()).unwrap();
    assert_eq!(json["sources"][1]["confidence"], "yüksek");
}

#[test]
fn negative_offset_is_trimmed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    session(
        &root,
        &manifest("Sen", 48_000, anchors(T0, 1, 0.0)),
        &vec![0.0; 48_000],
    );
    let ramp: Vec<f32> = (0..96_000).map(|i| i as f32 / 200_000.0).collect();
    add_guest(
        &root,
        "01 Deniz",
        &guest(96_000, -0.5, 0.0, 3, 1_000_000),
        &ramp,
    );
    merge(&root, &Options::default()).unwrap();
    let deniz = read_wav(&root.join("teslim").join("02 Deniz.wav"));
    assert_eq!(deniz.len(), 48_000);
    assert!(
        (deniz[100] - ramp[24_100]).abs() < 1e-4,
        "{} vs {}",
        deniz[100],
        ramp[24_100]
    );
}

#[test]
fn unfinished_guest_is_listed_as_problem() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    session(
        &root,
        &manifest("Sen", 48_000, anchors(T0, 1, 0.0)),
        &vec![0.0; 48_000],
    );
    let mut g = guest(48_000, 0.0, 0.0, 3, 1_000_000);
    g.state = SessionState::Recording;
    add_guest(&root, "02 Ali", &g, &vec![0.0; 48_000]);
    fs::create_dir_all(root.join("konuklar").join("03 Ece")).unwrap();
    let report = merge(&root, &Options::default()).unwrap();
    assert_eq!(report.sources.len(), 1);
    assert_eq!(report.problems.len(), 2, "{:?}", report.problems);
    assert!(report.problems.iter().any(|p| p.contains("Ali")));
    assert!(report.problems.iter().any(|p| p.contains("Ece")));
}

#[test]
fn rerun_replaces_package_and_refuses_a_take_still_recording() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    let mut host = manifest("Sen", 48_000, anchors(T0, 1, 0.0));
    session(&root, &host, &vec![0.0; 48_000]);
    merge(&root, &Options::default()).unwrap();
    fs::write(root.join("teslim").join("eski.txt"), b"x").unwrap();
    merge(&root, &Options::default()).unwrap();
    assert!(!root.join("teslim").join("eski.txt").exists());
    assert!(!root.join("teslim.part").exists());
    host.state = SessionState::Recording;
    host.write_atomic(&root).unwrap();
    assert!(merge(&root, &Options::default()).is_err());
}

#[test]
fn clock_samples_from_only_the_start_of_a_long_take_are_not_high_confidence() {
    let host = manifest("Sen", 3600 * 48_000, anchors(T0, 3600, 0.0));
    let mut g = guest(3600 * 48_000, 1.5, 0.0, 5, 1_000_000);
    let log = &mut g.remote.as_mut().unwrap().clock_log;
    for (i, s) in log.iter_mut().enumerate() {
        s.at_ns = G0 + i as u64 * 10_000_000_000;
        s.offset_ns += [300_000, -300_000, 300_000, -300_000, 300_000][i];
    }
    let p = place(&host, &g);
    assert_eq!(p.confidence, Confidence::Orta, "{p:?}");
    assert!(p.uncertainty_ms.unwrap() >= 10.0, "{p:?}");
}

#[test]
fn truncated_guest_file_is_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    session(
        &root,
        &manifest("Sen", 48_000, anchors(T0, 1, 0.0)),
        &vec![0.0; 48_000],
    );
    let g = guest(48_000, 0.0, 0.0, 3, 1_000_000);
    add_guest(&root, "01 Deniz", &g, &vec![0.5; 48_000]);
    let wav = root
        .join("konuklar")
        .join("01 Deniz")
        .join(&g.tracks[0].file_name);
    let bytes = fs::read(&wav).unwrap();
    fs::write(&wav, &bytes[..bytes.len() / 2]).unwrap();
    let report = merge(&root, &Options::default()).unwrap();
    assert!(
        report.problems.iter().any(|p| p.contains("Deniz")),
        "{:?}",
        report.problems
    );
}

#[test]
fn guest_track_names_cannot_leave_the_guest_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    session(
        &root,
        &manifest("Sen", 48_000, anchors(T0, 1, 0.0)),
        &vec![0.0; 48_000],
    );
    let mut g = guest(48_000, 0.0, 0.0, 3, 1_000_000);
    g.tracks[0].file_name = "../../track-01-sen.wav".into();
    let dir = root.join("konuklar").join("01 Deniz");
    fs::create_dir_all(&dir).unwrap();
    g.write_atomic(&dir).unwrap();
    let report = merge(&root, &Options::default()).unwrap();
    assert_eq!(report.sources.len(), 1, "{report:?}");
    assert!(
        report.problems.iter().any(|p| p.contains("Deniz")),
        "{:?}",
        report.problems
    );
}

#[test]
fn guest_far_outside_the_take_is_reported_not_rendered() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    let host = manifest("Sen", 48_000, anchors(T0, 1, 0.0));
    session(&root, &host, &vec![0.0; 48_000]);
    let mut g = guest(48_000, 0.0, 0.0, 0, 0);
    let remote = g.remote.as_mut().unwrap();
    remote.clock_offset_ns = None;
    remote.clock_rtt_ns = None;
    g.started_at_unix_ms = host.started_at_unix_ms + 10 * 3600 * 1000;
    add_guest(&root, "01 Deniz", &g, &vec![0.5; 48_000]);
    let report = merge(&root, &Options::default()).unwrap();
    assert_eq!(report.sources.len(), 1, "{report:?}");
    assert!(
        report.problems.iter().any(|p| p.contains("Deniz")),
        "{:?}",
        report.problems
    );
}

#[test]
fn large_negative_offset_skips_ahead_correctly() {
    let x: Vec<f32> = (0..2_000_000).map(|i| (i % 1000) as f32 / 1000.0).collect();
    let y = render(&x, -1_900_000.5, 1.0, 1000);
    assert!(
        (y[500] - (x[1_900_500] + x[1_900_501]) / 2.0).abs() < 0.02,
        "{}",
        y[500]
    );
}

fn video_json(dir: &Path, first_ns: u64, frames: u64, state: &str) {
    let json = serde_json::json!({
        "camera": "FaceTime", "width": 1920, "height": 1080, "fps": 30.0, "codec": "hevc",
        "state": state, "reason": null, "deleted_segments": 0,
        "segments": [{ "file": "video-01-000.mov", "first_frame_ns": first_ns,
                       "last_frame_ns": first_ns + (frames - 1) * 33_333_333, "frames": frames, "dropped": 0 }]
    });
    fs::write(dir.join("video.json"), serde_json::to_vec(&json).unwrap()).unwrap();
    fs::write(dir.join("video-01-000.mov"), b"not really a movie").unwrap();
}

fn video_take(root: &Path) -> SessionManifest {
    let mut host = manifest("Sen", 10 * 48_000, anchors(T0, 10, 0.0));
    host.video = true;
    session(root, &host, &vec![0.1; 10 * 48_000]);
    video_json(root, T0 + 2_000_000_000, 90, "finished");
    let mut g = guest(10 * 48_000, 1.5, 0.0, 5, 1_000_000);
    g.video = true;
    add_guest(root, "01 Deniz", &g, &vec![0.2; 10 * 48_000]);
    video_json(&root.join("konuklar/01 Deniz"), G0, 150, "finished");
    host
}

fn times(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    for attr in ["offset=\"", "duration=\"", "start=\""] {
        for part in xml.split(attr).skip(1) {
            out.push(part.split('"').next().unwrap().to_string());
        }
    }
    out
}

#[test]
fn video_segments_land_on_the_host_timeline() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s ş");
    video_take(&root);
    let report = merge(&root, &Options::default()).unwrap();
    let starts: Vec<(String, f64)> = report
        .video
        .iter()
        .map(|v| (v.person.clone(), v.start_s))
        .collect();
    assert_eq!(starts.len(), 2, "{report:?}");
    assert!(
        (starts[0].1 - 2.0).abs() < 0.001 && starts[0].0 == "Sen",
        "{starts:?}"
    );
    assert!(
        (starts[1].1 - 1.5).abs() < 0.001 && starts[1].0 == "Deniz",
        "{starts:?}"
    );
    let xml = fs::read_to_string(root.join("teslim/proje.fcpxml")).unwrap();
    assert!(xml.contains("offset=\"60/30s\""), "{xml}");
    assert!(xml.contains("offset=\"45/30s\""), "{xml}");
    assert!(xml.contains("duration=\"90/30s\""), "{xml}");
    for t in times(&xml) {
        assert!(
            t == "0s" || t.ends_with("/30s") && t[..t.len() - 4].parse::<u64>().is_ok(),
            "{t}"
        );
    }
    assert!(
        xml.contains("konuklar/01%20Deniz/video-01-000.mov"),
        "{xml}"
    );
    assert!(xml.contains("s%20%C5%9F/teslim/01%20Sen.wav"), "{xml}");
    if Path::new("/usr/bin/xmllint").exists() {
        let ok = std::process::Command::new("/usr/bin/xmllint")
            .args(["--noout"])
            .arg(root.join("teslim/proje.fcpxml"))
            .status()
            .unwrap();
        assert!(ok.success());
    }
}

#[test]
fn promised_video_that_never_came_is_listed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    video_take(&root);
    fs::remove_file(root.join("konuklar/01 Deniz/video.json")).unwrap();
    let report = merge(&root, &Options::default()).unwrap();
    assert!(
        report
            .problems
            .iter()
            .any(|p| p == "Deniz: görüntü henüz gelmedi; zaman çizgisine girmedi."),
        "{:?}",
        report.problems
    );
    assert_eq!(report.video.len(), 1);
}

#[test]
fn stopped_video_says_why() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    video_take(&root);
    let dir = root.join("konuklar/01 Deniz");
    fs::write(
        dir.join("video.json"),
        r#"{"camera":"","width":0,"height":0,"fps":0,"codec":"h264","state":"stopped","reason":"Kamera izni yok.","deleted_segments":0,"segments":[]}"#,
    )
    .unwrap();
    let report = merge(&root, &Options::default()).unwrap();
    assert!(
        report
            .problems
            .iter()
            .any(|p| p == "Deniz: görüntü kaydı yok ya da yarım: Kamera izni yok."),
        "{:?}",
        report.problems
    );
}

#[test]
fn single_camera_take_has_no_program() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    let mut host = manifest("Sen", 10 * 48_000, anchors(T0, 10, 0.0));
    host.video = true;
    session(&root, &host, &vec![0.1; 10 * 48_000]);
    camera_json(&root, 1, T0, 90);
    let report = merge(&root, &Options::default()).unwrap();
    assert!(report.program.is_none());
    assert!(!root.join("teslim/gecisler.txt").exists());
    let xml = fs::read_to_string(root.join("teslim/proje.fcpxml")).unwrap();
    assert_eq!(xml.matches("<project ").count(), 1);
}

#[test]
fn audio_only_take_still_gets_a_timeline() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    session(
        &root,
        &manifest("Sen", 48_000, anchors(T0, 1, 0.0)),
        &vec![0.0; 48_000],
    );
    let report = merge(&root, &Options::default()).unwrap();
    assert!(report.video.is_empty());
    let xml = fs::read_to_string(root.join("teslim/proje.fcpxml")).unwrap();
    assert!(
        xml.contains("01%20Sen.wav") && !xml.contains("hasVideo"),
        "{xml}"
    );
}

#[test]
fn video_starting_before_the_take_is_trimmed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    video_take(&root);
    video_json(&root, T0 - 1_000_000_000, 90, "finished");
    merge(&root, &Options::default()).unwrap();
    let xml = fs::read_to_string(root.join("teslim/proje.fcpxml")).unwrap();
    assert!(
        xml.contains("start=\"30/30s\" duration=\"60/30s\""),
        "{xml}"
    );
}

#[test]
fn video_awaiting_the_guests_keep_or_delete_answer_is_left_out() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    video_take(&root);
    video_json(&root.join("konuklar/01 Deniz"), G0, 150, "withdrawing");
    let report = merge(&root, &Options::default()).unwrap();
    assert!(
        report.video.iter().all(|v| v.person != "Deniz"),
        "{:?}",
        report.video
    );
    assert!(
        report.problems.iter().any(|p| p
            == "Deniz: görüntüyü saklama ya da silme kararı verilmemiş; zaman çizgisine girmedi."),
        "{:?}",
        report.problems
    );
    let xml = fs::read_to_string(root.join("teslim/proje.fcpxml")).unwrap();
    assert!(!xml.contains("Deniz/video-01-000.mov"), "{xml}");
}

#[test]
fn dropped_frames_do_not_shorten_a_clip() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    video_take(&root);
    // 60 frames written over 3 s (30 dropped): the clip still spans 3 s.
    let json = serde_json::json!({
        "camera": "C", "width": 1920, "height": 1080, "fps": 30.0, "state": "finished",
        "segments": [{ "file": "video-01-000.mov", "first_frame_ns": T0 + 2_000_000_000u64,
                       "last_frame_ns": T0 + 2_000_000_000u64 + 89 * 33_333_333, "frames": 60, "dropped": 30 }]
    });
    fs::write(root.join("video.json"), serde_json::to_vec(&json).unwrap()).unwrap();
    merge(&root, &Options::default()).unwrap();
    let xml = fs::read_to_string(root.join("teslim/proje.fcpxml")).unwrap();
    assert!(
        xml.contains("offset=\"60/30s\" name=\"Sen video-01-000.mov\" duration=\"90/30s\""),
        "{xml}"
    );
}

#[test]
fn absurd_fps_does_not_set_the_grid() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    video_take(&root);
    let path = root.join("video.json");
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace("30.0", "1000000000.0");
    fs::write(&path, text).unwrap();
    merge(&root, &Options::default()).unwrap();
    let xml = fs::read_to_string(root.join("teslim/proje.fcpxml")).unwrap();
    assert!(
        xml.contains("frameDuration=\"1/120s\"") || xml.contains("frameDuration=\"1/30s\""),
        "{xml}"
    );
    assert!(!xml.contains("1000000000"), "{xml}");
}

fn camera_json(dir: &Path, camera: u32, first_ns: u64, frames: u64) {
    let seg = format!("video-{camera:02}-000.mov");
    let json = serde_json::json!({
        "camera": format!("Kamera {camera}"), "width": 1920, "height": 1080, "fps": 30.0, "state": "finished",
        "segments": [{ "file": seg, "first_frame_ns": first_ns,
                       "last_frame_ns": first_ns + (frames - 1) * 33_333_333, "frames": frames, "dropped": 0 }]
    });
    let name = if camera == 1 {
        "video.json".to_string()
    } else {
        format!("video-{camera:02}.json")
    };
    fs::write(dir.join(name), serde_json::to_vec(&json).unwrap()).unwrap();
    fs::write(dir.join(seg), b"movie").unwrap();
}

#[test]
fn several_cameras_of_one_mac_each_get_a_lane() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    let mut host = manifest("Sen", 10 * 48_000, anchors(T0, 10, 0.0));
    host.video = true;
    session(&root, &host, &vec![0.1; 10 * 48_000]);
    camera_json(&root, 1, T0 + 1_000_000_000, 90);
    camera_json(&root, 2, T0 + 1_000_000_000, 90);
    fs::write(
        root.join("duzen.json"),
        r#"{"people":[{"track":1,"name":"Sen","camera":1}],
            "cameras":[{"index":1,"name":"FaceTime","role":"close","person":"Sen","offset_ms":0},
                       {"index":2,"name":"Sony","role":"wide","person":null,"offset_ms":40}]}"#,
    )
    .unwrap();
    let report = merge(&root, &Options::default()).unwrap();
    let lanes: Vec<(String, u32, f64)> = report
        .video
        .iter()
        .map(|v| (v.label.clone(), v.index, v.start_s))
        .collect();
    assert_eq!(lanes.len(), 2, "{lanes:?}");
    assert_eq!((lanes[0].0.as_str(), lanes[0].1), ("Sen · yakın", 1));
    assert_eq!((lanes[1].0.as_str(), lanes[1].1), ("Genel plan", 2));
    assert!(
        (lanes[0].2 - 1.0).abs() < 1e-3 && (lanes[1].2 - 0.96).abs() < 1e-3,
        "{lanes:?}"
    );
    let xml = fs::read_to_string(root.join("teslim/proje.fcpxml")).unwrap();
    assert!(
        xml.contains("video-02-000.mov") && xml.contains("name=\"Genel plan"),
        "{xml}"
    );
}

#[test]
fn second_camera_without_a_layout_is_numbered() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    let mut host = manifest("Sen", 10 * 48_000, anchors(T0, 10, 0.0));
    host.video = true;
    session(&root, &host, &vec![0.1; 10 * 48_000]);
    camera_json(&root, 1, T0, 30);
    camera_json(&root, 2, T0, 30);
    let report = merge(&root, &Options::default()).unwrap();
    let labels: Vec<&str> = report.video.iter().map(|v| v.label.as_str()).collect();
    assert_eq!(labels, ["Sen", "Sen 2"]);
}

mod program_cut {
    use merge::program::{Shot, activity, cut, levels, speech};

    const W: f64 = 0.05;
    const ALL: &dyn Fn(usize, usize) -> bool = &|_, _| true;

    fn sine(len_s: f64, amp: f32) -> Vec<f32> {
        (0..(len_s * 48_000.0) as usize)
            .map(|i| amp * (i as f32 * 2.0 * std::f32::consts::PI * 220.0 / 48_000.0).sin())
            .collect()
    }

    /// Activity that is on in the given [from, to) seconds ranges, for `total` seconds.
    fn on(total: f64, ranges: &[(f64, f64)]) -> Vec<bool> {
        (0..(total / W).round() as usize)
            .map(|i| {
                let t = i as f64 * W;
                ranges.iter().any(|(a, b)| t >= *a - 1e-9 && t < *b - 1e-9)
            })
            .collect()
    }

    fn cams(shots: &[Shot]) -> Vec<usize> {
        shots.iter().map(|s| s.camera).collect()
    }

    #[test]
    fn speech_detection_ignores_hum_and_short_noises() {
        let mut x = sine(10.0, 0.001);
        for (from, to) in [(1.0, 1.5), (4.0, 7.0)] {
            let (a, b) = ((from * 48_000.0) as usize, (to * 48_000.0) as usize);
            for (i, v) in x.iter_mut().enumerate().take(b).skip(a) {
                *v += 0.3 * (i as f32 * 0.05).sin();
            }
        }
        let a = activity(&x, 48_000);
        let active: Vec<f64> = a
            .iter()
            .enumerate()
            .filter(|(_, v)| **v)
            .map(|(i, _)| i as f64 * W)
            .collect();
        assert!(!active.is_empty());
        assert!(active.iter().all(|t| (3.95..7.0).contains(t)), "{active:?}");
        assert!(active.len() >= 55, "{}", active.len());
        assert!(
            activity(&sine(10.0, 0.001), 48_000).iter().all(|v| !v),
            "steady hum is not speech"
        );
    }

    #[test]
    fn cut_follows_the_speaker_with_the_minimum_shot() {
        let a = on(12.0, &[(0.0, 5.0)]);
        let b = on(12.0, &[(5.0, 9.0)]);
        let shots = cut(&[a, b], W, &[Some(0), Some(1)], Some(2), ALL);
        assert_eq!(cams(&shots), [0, 1, 2], "{shots:?}");
        assert!(
            (shots[1].start_s - 5.0).abs() < 1e-6 && (shots[2].start_s - 11.0).abs() < 1e-6,
            "{shots:?}"
        );
        assert!((shots[2].end_s - 12.0).abs() < 1e-6);
        // A one-second reply right after a cut waits for the shortest shot.
        let a = on(12.0, &[(0.0, 3.0), (4.0, 12.0)]);
        let b = on(12.0, &[(3.0, 4.0)]);
        let shots = cut(&[a, b], W, &[Some(0), Some(1)], Some(2), ALL);
        assert!(
            shots
                .iter()
                .all(|s| s.end_s - s.start_s >= 2.5 - 1e-6 || s.end_s >= 12.0 - 1e-6),
            "{shots:?}"
        );
    }

    #[test]
    fn overlap_longer_than_a_second_goes_wide() {
        let a = on(10.0, &[(0.0, 6.0)]);
        let b = on(10.0, &[(3.0, 6.0)]);
        let shots = cut(&[a, b], W, &[Some(0), Some(1)], Some(2), ALL);
        assert_eq!(cams(&shots), [0, 2], "{shots:?}");
        assert!((shots[1].start_s - 4.05).abs() < 0.051, "{shots:?}");
    }

    #[test]
    fn silence_goes_wide_after_two_seconds() {
        let a = on(10.0, &[(0.0, 3.0)]);
        let shots = cut(&[a, on(10.0, &[])], W, &[Some(0), Some(1)], Some(2), ALL);
        assert_eq!(cams(&shots), [0, 2], "{shots:?}");
        assert!((shots[1].start_s - 5.0).abs() < 1e-6, "{shots:?}");
    }

    #[test]
    fn no_wide_camera_stays_on_the_last_speaker() {
        let a = on(12.0, &[(0.0, 3.0)]);
        let b = on(12.0, &[(4.0, 8.0)]);
        let shots = cut(&[a, b], W, &[Some(0), Some(1)], None, ALL);
        assert_eq!(cams(&shots), [0, 1], "{shots:?}");
    }

    #[test]
    fn steady_hum_above_minus_fifty_is_not_speech() {
        for amp in [0.0056f32, 0.01, 0.02] {
            assert!(
                activity(&sine(10.0, amp), 48_000).iter().all(|v| !v),
                "hum at {amp}"
            );
        }
    }

    #[test]
    fn bleed_of_the_other_speaker_is_not_speech() {
        let a = sine(55.0, 0.0)
            .iter()
            .enumerate()
            .map(|(i, _)| {
                if i < 40 * 48_000 {
                    0.14 * (i as f32 * 0.05).sin()
                } else {
                    0.0
                }
            })
            .collect::<Vec<f32>>();
        let b: Vec<f32> = a.iter().map(|x| x * 0.08).collect();
        let act = speech(&[
            levels(a.iter().copied(), 48_000),
            levels(b.iter().copied(), 48_000),
        ]);
        assert!(act[1].iter().all(|v| !v), "B only hears A");
        assert!(act[0].iter().filter(|v| **v).count() > 700);
        let shots = cut(&act, W, &[Some(0), Some(1)], Some(2), ALL);
        assert_eq!(cams(&shots)[0], 0, "{shots:?}");
    }

    #[test]
    fn a_camera_without_footage_is_not_cut_to() {
        // B's close camera stopped at 4 s: B's turn shows the wide shot, not black.
        let a = on(14.0, &[(0.0, 5.0)]);
        let b = on(14.0, &[(5.0, 14.0)]);
        let covered = |lane: usize, w: usize| lane != 1 || (w as f64) * W < 4.0;
        let shots = cut(&[a, b], W, &[Some(0), Some(1)], Some(2), &covered);
        assert_eq!(cams(&shots), [0, 2], "{shots:?}");
        // The current camera running out switches at once, before the shortest shot.
        let a = on(10.0, &[(0.0, 10.0)]);
        let covered = |lane: usize, w: usize| lane != 0 || (w as f64) * W < 1.0;
        let shots = cut(&[a], W, &[Some(0)], Some(1), &covered);
        assert_eq!(cams(&shots), [0, 1], "{shots:?}");
        assert!((shots[1].start_s - 1.0).abs() < 1e-6, "{shots:?}");
    }

    #[test]
    fn person_without_a_camera_shows_the_wide_shot() {
        let a = on(10.0, &[(0.0, 10.0)]);
        let shots = cut(&[a], W, &[None], Some(0), ALL);
        assert_eq!(cams(&shots), [0]);
        assert!(cut(&[on(10.0, &[(0.0, 10.0)])], W, &[None], None, ALL).is_empty());
    }
}

#[test]
fn program_project_and_cut_list_are_written() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    let mut host = manifest("Sen", 12 * 48_000, anchors(T0, 12, 0.0));
    host.video = true;
    host.tracks.push(TrackSpec {
        index: 2,
        label: "Deniz".into(),
        file_name: "track-02-deniz.wav".into(),
    });
    let speech = |from: f64, to: f64| -> Vec<f32> {
        (0..12 * 48_000)
            .map(|i| {
                let t = i as f64 / 48_000.0;
                if t >= from && t < to {
                    0.3 * (i as f32 * 0.05).sin()
                } else {
                    0.0
                }
            })
            .collect()
    };
    session(&root, &host, &speech(0.0, 5.0));
    write_wav(&root.join("track-02-deniz.wav"), &speech(5.0, 9.0));
    for cam in 1..=3 {
        camera_json(&root, cam, T0, 360);
    }
    fs::write(
        root.join("duzen.json"),
        r#"{"people":[{"track":1,"name":"Sen","camera":1},{"track":2,"name":"Deniz","camera":2}],
            "cameras":[{"index":1,"role":"close","person":"Sen"},{"index":2,"role":"close","person":"Deniz"},
                       {"index":3,"role":"wide"}]}"#,
    )
    .unwrap();
    let report = merge(&root, &Options::default()).unwrap();
    let program = report.program.expect("program");
    assert_eq!(program.cuts, 2, "{program:?}");
    let xml = fs::read_to_string(root.join("teslim/proje.fcpxml")).unwrap();
    assert_eq!(xml.matches("<project ").count(), 2, "{xml}");
    assert!(
        xml.contains("<project name=\"Program (otomatik)\">"),
        "{xml}"
    );
    let list = fs::read_to_string(root.join("teslim/gecisler.txt")).unwrap();
    assert_eq!(
        list.lines().collect::<Vec<_>>(),
        [
            "00:00:00.000\tSen · yakın",
            "00:00:05.000\tDeniz · yakın",
            "00:00:11.000\tGenel plan"
        ]
    );
    if Path::new("/usr/bin/xmllint").exists() {
        assert!(
            std::process::Command::new("/usr/bin/xmllint")
                .arg("--noout")
                .arg(root.join("teslim/proje.fcpxml"))
                .status()
                .unwrap()
                .success()
        );
    }
}

#[test]
fn guest_named_like_the_wide_shot_gets_its_own_lane() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    let mut host = manifest("Sen", 10 * 48_000, anchors(T0, 10, 0.0));
    host.video = true;
    session(&root, &host, &vec![0.1; 10 * 48_000]);
    camera_json(&root, 1, T0, 90);
    camera_json(&root, 2, T0, 90);
    fs::write(
        root.join("duzen.json"),
        r#"{"people":[{"track":1,"name":"Sen","camera":1}],
            "cameras":[{"index":1,"role":"close","person":"Sen"},{"index":2,"role":"wide"}]}"#,
    )
    .unwrap();
    let mut g = guest(10 * 48_000, 1.5, 0.0, 5, 1_000_000);
    g.video = true;
    add_guest(&root, "01 Genel plan", &g, &vec![0.2; 10 * 48_000]);
    camera_json(&root.join("konuklar/01 Genel plan"), 1, G0, 90);
    let report = merge(&root, &Options::default()).unwrap();
    let labels: Vec<&str> = report.video.iter().map(|v| v.label.as_str()).collect();
    assert_eq!(labels, ["Sen · yakın", "Genel plan", "Genel plan (2)"]);
    let xml = fs::read_to_string(root.join("teslim/proje.fcpxml")).unwrap();
    assert!(xml.contains("lane=\"3\""), "{xml}");
}

#[test]
fn video_report_has_offset_and_confidence() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    video_take(&root);
    let report = merge(&root, &Options::default()).unwrap();
    let deniz = report.video.iter().find(|v| v.person == "Deniz").unwrap();
    assert!((deniz.offset_ms - 1500.0).abs() < 1.0, "{deniz:?}");
    assert_eq!(deniz.confidence, Confidence::Yuksek);
}

#[test]
fn unpromised_guest_video_is_ignored() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    video_take(&root);
    let dir = root.join("konuklar/01 Deniz");
    let mut m = SessionManifest::read(&dir).unwrap();
    m.video = false;
    m.write_atomic(&dir).unwrap();
    let report = merge(&root, &Options::default()).unwrap();
    assert!(
        report.video.iter().all(|v| v.person != "Deniz"),
        "{:?}",
        report.video
    );
    assert!(
        report
            .problems
            .iter()
            .any(|p| p
                == "Deniz: bu kayıt için görüntü sözü verilmemişti; gelen görüntü yok sayıldı."),
        "{:?}",
        report.problems
    );
}

#[test]
fn unreadable_layout_is_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("s");
    video_take(&root);
    fs::write(root.join("duzen.json"), "{bozuk").unwrap();
    let report = merge(&root, &Options::default()).unwrap();
    assert!(
        report.problems.iter().any(|p| p == "Stüdyo düzeni (duzen.json) okunamadı; kameralar düzensiz yerleştirildi."),
        "{:?}",
        report.problems
    );
}
