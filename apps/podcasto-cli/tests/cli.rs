//! Runs the real `podcasto` binary.

use std::path::Path;
use std::process::{Command, Output};
use std::thread;
use std::time::{Duration, Instant};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_podcasto"))
}

fn temp_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("podcasto cli ")
        .tempdir()
        .unwrap()
}

fn manifest(dir: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(dir.join("session.json")).unwrap()).unwrap()
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn record_synthetic_with_duration() {
    let tmp = temp_dir();
    let dir = tmp.path().join("bölüm 1");
    let out = bin()
        .args([
            "record",
            "--synthetic",
            "2",
            "--duration",
            "1",
            "--labels",
            "sen,deniz",
            "--out",
        ])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("state finished"), "{}", text(&out));
    assert!(dir.join("track-01-sen.wav").exists());
    assert!(dir.join("track-02-deniz.wav").exists());
    assert_eq!(manifest(&dir)["state"], "finished");
}

#[test]
fn labels_count_mismatch_is_error() {
    let tmp = temp_dir();
    let out = bin()
        .args([
            "record",
            "--synthetic",
            "2",
            "--duration",
            "1",
            "--labels",
            "a",
            "--out",
        ])
        .arg(tmp.path().join("s"))
        .output()
        .unwrap();
    assert!(!out.status.success());
    let msg = String::from_utf8_lossy(&out.stderr);
    assert!(msg.contains("1 labels given for 2 channels"), "{msg}");
}

#[test]
fn synthetic_and_device_are_exclusive() {
    let tmp = temp_dir();
    let out = bin()
        .args(["record", "--synthetic", "1", "--device", "x", "--out"])
        .arg(tmp.path().join("s"))
        .output()
        .unwrap();
    assert!(!out.status.success());
}

#[test]
fn sigkill_then_repair_recovers_audio() {
    let tmp = temp_dir();
    let dir = tmp.path().join("killed");
    let mut child = bin()
        .args(["record", "--synthetic", "1", "--out"])
        .arg(&dir)
        .spawn()
        .unwrap();
    // Wait for the first checkpoint (≥ 1 s on disk with a valid header), then let more
    // audio reach the file without a header update before killing.
    let deadline = Instant::now() + Duration::from_secs(10);
    let checkpointed = || {
        dir.join("session.json").exists()
            && manifest(&dir)["frames_written"].as_u64().unwrap_or(0) >= 48_000
    };
    while !checkpointed() {
        assert!(Instant::now() < deadline, "no checkpoint within 10 s");
        thread::sleep(Duration::from_millis(20));
    }
    thread::sleep(Duration::from_millis(500));
    let track = dir.join("track-01-ch1.wav");
    let bytes_on_disk = std::fs::metadata(&track).unwrap().len();
    child.kill().unwrap(); // SIGKILL
    child.wait().unwrap();
    let stale = manifest(&dir);
    assert_eq!(stale["state"], "recording");
    let header_frames = stale["frames_written"].as_u64().unwrap();

    let out = bin().arg("repair").arg(&dir).output().unwrap();
    assert!(out.status.success(), "{}", text(&out));
    let frames = u64::from(hound::WavReader::open(&track).unwrap().len());
    // Every whole frame that was on disk at kill time is readable (header ≤ 100 bytes).
    assert!(
        frames >= (bytes_on_disk - 100) / 3,
        "recovered {frames} frames, {bytes_on_disk} bytes were on disk"
    );
    assert!(
        frames > header_frames,
        "nothing recovered beyond the last header flush"
    );
    let m = manifest(&dir);
    assert_eq!(m["state"], "failed");
    assert_eq!(m["stop_reason"], "recovered after unclean shutdown");
    assert_eq!(m["frames_written"], frames);
}

#[test]
fn repair_reports_ok_on_clean_session() {
    let tmp = temp_dir();
    let dir = tmp.path().join("clean");
    let rec = bin()
        .args(["record", "--synthetic", "1", "--duration", "1", "--out"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(rec.status.success(), "{}", text(&rec));
    let out = bin().arg("repair").arg(&dir).output().unwrap();
    assert!(out.status.success());
    assert!(
        text(&out).contains("track-01-ch1.wav: ok"),
        "{}",
        text(&out)
    );
    assert_eq!(manifest(&dir)["state"], "finished");
}

#[test]
fn sigterm_finalizes_session() {
    let tmp = temp_dir();
    let dir = tmp.path().join("term");
    let mut child = bin()
        .args(["record", "--synthetic", "1", "--out"])
        .arg(&dir)
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !dir.join("session.json").exists() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(20));
    }
    thread::sleep(Duration::from_millis(500));
    let status = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(status.success());
    child.wait().unwrap();
    assert_eq!(manifest(&dir)["state"], "finished");
}

#[test]
fn invalid_duration_is_rejected_before_any_file() {
    let tmp = temp_dir();
    for bad in ["nan", "inf", "-1", "0"] {
        let dir = tmp.path().join(format!("bad {bad}"));
        let out = bin()
            .args(["record", "--synthetic", "1", "--duration", bad, "--out"])
            .arg(&dir)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{bad}: {}", text(&out));
        assert!(!dir.exists(), "{bad} created the session dir");
    }
}

#[test]
fn repair_marks_complete_tracks_finished_not_failed() {
    // A finalized session whose last session.json write failed still says "recording".
    let tmp = temp_dir();
    let dir = tmp.path().join("stale manifest");
    let rec = bin()
        .args(["record", "--synthetic", "1", "--duration", "1", "--out"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(rec.status.success(), "{}", text(&rec));
    let path = dir.join("session.json");
    let json = std::fs::read_to_string(&path)
        .unwrap()
        .replace(r#""state": "finished""#, r#""state": "recording""#);
    std::fs::write(&path, json).unwrap();

    let out = bin().arg("repair").arg(&dir).output().unwrap();
    assert!(out.status.success(), "{}", text(&out));
    let m = manifest(&dir);
    assert_eq!(m["state"], "finished", "{}", text(&out));
    assert!(m["stop_reason"].is_null());
}

fn record_clean(dir: &Path, channels: &str) {
    let rec = bin()
        .args([
            "record",
            "--synthetic",
            channels,
            "--duration",
            "1",
            "--out",
        ])
        .arg(dir)
        .output()
        .unwrap();
    assert!(rec.status.success(), "{}", text(&rec));
}

fn mark_recording(dir: &Path) {
    let path = dir.join("session.json");
    let json = std::fs::read_to_string(&path)
        .unwrap()
        .replace(r#""state": "finished""#, r#""state": "recording""#);
    std::fs::write(&path, json).unwrap();
}

#[test]
fn repair_continues_after_unreadable_track() {
    let tmp = temp_dir();
    let dir = tmp.path().join("one bad");
    record_clean(&dir, "1");
    std::fs::write(dir.join("track-00-bad.wav"), b"not a wav").unwrap();
    let out = bin().arg("repair").arg(&dir).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains("track-00-bad.wav"), "{}", text(&out));
    assert!(
        text(&out).contains("track-01-ch1.wav: ok"),
        "{}",
        text(&out)
    );
}

#[test]
fn repair_aligns_track_lengths() {
    let tmp = temp_dir();
    let dir = tmp.path().join("uneven");
    record_clean(&dir, "2");
    mark_recording(&dir);
    let long = dir.join("track-02-ch2.wav");
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&long)
        .unwrap();
    std::io::Write::write_all(&mut f, &[0u8; 3000]).unwrap();
    drop(f);

    let out = bin().arg("repair").arg(&dir).output().unwrap();
    assert!(out.status.success(), "{}", text(&out));
    let a = hound::WavReader::open(dir.join("track-01-ch1.wav"))
        .unwrap()
        .len();
    let b = hound::WavReader::open(&long).unwrap().len();
    assert_eq!(a, b, "{}", text(&out));
    assert_eq!(manifest(&dir)["frames_written"], u64::from(a));
}

#[test]
fn repair_refuses_live_session() {
    let tmp = temp_dir();
    let dir = tmp.path().join("live");
    let mut child = bin()
        .args(["record", "--synthetic", "1", "--out"])
        .arg(&dir)
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !dir.join("session.json").exists() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(20));
    }
    let out = bin().arg("repair").arg(&dir).output().unwrap();
    Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    child.wait().unwrap();
    assert!(!out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("still being recorded"),
        "{}",
        text(&out)
    );
    assert_eq!(manifest(&dir)["state"], "finished");
}

#[test]
fn zero_synthetic_channels_is_rejected() {
    let tmp = temp_dir();
    let dir = tmp.path().join("zero");
    let out = bin()
        .args(["record", "--synthetic", "0", "--duration", "1", "--out"])
        .arg(&dir)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(!dir.exists());
}

#[cfg(target_os = "macos")]
#[test]
fn binary_embeds_info_plist_with_microphone_usage() {
    let bytes = std::fs::read(env!("CARGO_BIN_EXE_podcasto")).unwrap();
    let contains = |needle: &str| bytes.windows(needle.len()).any(|w| w == needle.as_bytes());
    assert!(contains("<string>com.alperenkisi.podcasto.cli</string>"));
    assert!(contains("NSMicrophoneUsageDescription"));
}

#[test]
fn merge_writes_the_package() {
    let tmp = temp_dir();
    let dir = tmp.path().join("bölüm 2");
    let out = bin()
        .args([
            "record",
            "--synthetic",
            "1",
            "--labels",
            "Sen",
            "--duration",
            "1",
            "--out",
        ])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out));
    let out = bin()
        .args(["merge", "--lufs", "-19"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("01 Sen.wav"), "{}", text(&out));
    assert!(dir.join("teslim").join("karisim.wav").exists());
    let report: serde_json::Value = serde_json::from_slice(
        &std::fs::read(dir.join("teslim").join("birlestirme.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(report["lufs_target"], -19.0);
    let out = bin()
        .arg("merge")
        .arg(tmp.path().join("yok"))
        .output()
        .unwrap();
    assert!(!out.status.success());
}
