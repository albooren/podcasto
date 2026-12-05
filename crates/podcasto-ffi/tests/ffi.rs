//! Calls the exported C functions the way the Swift app does.

use std::ffi::{CStr, CString, c_char};
use std::ptr;
use std::thread;
use std::time::Duration;

use podcasto_ffi::*;
use serde_json::{Value, json};

/// Parses and frees a string returned by the library.
fn take(p: *mut c_char) -> Value {
    assert!(!p.is_null(), "library returned a null string");
    let text = unsafe { CStr::from_ptr(p) }.to_str().unwrap().to_owned();
    unsafe { podcasto_string_free(p) };
    serde_json::from_str(&text).unwrap()
}

fn c(s: &str) -> CString {
    CString::new(s).unwrap()
}

fn start(config: Value) -> (*mut PodcastoRecorder, Value) {
    let cfg = c(&config.to_string());
    let mut out: *mut c_char = ptr::null_mut();
    let handle = unsafe { podcasto_start(cfg.as_ptr(), &mut out) };
    (handle, take(out))
}

#[test]
fn start_status_marker_stop_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("ffi session");
    let (h, started) = start(json!({
        "out_dir": dir, "synthetic": 2, "title": "Bölüm 1", "labels": ["Sen", "Çağrı"]
    }));
    assert!(!h.is_null(), "{started}");
    assert_eq!(started["channels"], 2);
    assert_eq!(started["device"], "Test tone (2 ch)");
    thread::sleep(Duration::from_millis(250));

    let status = take(unsafe { podcasto_status(h) });
    assert_eq!(status["running"], true, "{status}");
    assert_eq!(status["levels"].as_array().unwrap().len(), 2);
    assert!(status["disk_free_bytes"].as_u64().unwrap() > 0);

    let label = c("Güzel an");
    let marker = take(unsafe { podcasto_add_marker(h, label.as_ptr()) });
    assert_eq!(marker["index"], 0);
    let renamed = c("Çok güzel an");
    assert_eq!(
        take(unsafe { podcasto_set_marker_label(h, 0, renamed.as_ptr()) }),
        json!({})
    );
    let missing = take(unsafe { podcasto_set_marker_label(h, 9, renamed.as_ptr()) });
    assert!(missing["error"].as_str().unwrap().contains("9"));

    let summary = take(unsafe { podcasto_stop(h) });
    assert_eq!(summary["state"], "finished", "{summary}");
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(dir.join("session.json")).unwrap()).unwrap();
    assert_eq!(manifest["markers"][0]["label"], "Çok güzel an");
    assert_eq!(manifest["title"], "Bölüm 1");
    assert!(dir.join("track-02-cagri.wav").exists());
}

#[test]
fn start_records_only_the_chosen_channels() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("s");
    let (h, started) = start(json!({
        "out_dir": dir, "synthetic": 4, "labels": ["mikrofon", "", "", ""], "channels": [1]
    }));
    assert!(!h.is_null(), "{started}");
    assert_eq!(started["channels"], 4);
    thread::sleep(Duration::from_millis(100));
    assert_eq!(take(unsafe { podcasto_stop(h) })["state"], "finished");
    let wavs: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".wav"))
        .collect();
    assert_eq!(wavs, ["track-01-mikrofon.wav"]);
}

#[test]
fn start_reports_error_json() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("keep.txt"), b"x").unwrap();
    let (h, out) = start(json!({ "out_dir": tmp.path(), "synthetic": 1 }));
    assert!(h.is_null());
    assert!(
        out["error"].as_str().unwrap().contains("not empty"),
        "{out}"
    );
    let (h, out) = start(json!({ "out_dir": tmp.path().join("z"), "synthetic": 0 }));
    assert!(h.is_null());
    assert!(
        out["error"].as_str().unwrap().contains("at least 1"),
        "{out}"
    );
    let (h, out) = start(json!({ "nonsense": true }));
    assert!(h.is_null());
    assert!(out["error"].is_string(), "{out}");
}

#[test]
fn null_pointers_are_errors_not_crashes() {
    let mut out: *mut c_char = ptr::null_mut();
    assert!(unsafe { podcasto_start(ptr::null(), &mut out) }.is_null());
    assert!(take(out)["error"].is_string());
    assert!(unsafe { podcasto_start(ptr::null(), ptr::null_mut()) }.is_null());
    for v in [
        take(unsafe { podcasto_status(ptr::null_mut()) }),
        take(unsafe { podcasto_stop(ptr::null_mut()) }),
        take(unsafe { podcasto_add_marker(ptr::null_mut(), ptr::null()) }),
        take(unsafe { podcasto_scan_sessions(ptr::null()) }),
        take(unsafe { podcasto_repair(ptr::null()) }),
        take(unsafe { podcasto_session_dir(ptr::null(), ptr::null()) }),
    ] {
        assert!(v["error"].is_string(), "{v}");
    }
    unsafe { podcasto_string_free(ptr::null_mut()) };
}

#[test]
fn devices_returns_json() {
    let v = take(podcasto_devices());
    assert!(v["devices"].is_array() || v["error"].is_string(), "{v}");
}

#[test]
fn session_dir_is_unique_and_sanitized() {
    let tmp = tempfile::tempdir().unwrap();
    let root = c(tmp.path().to_str().unwrap());
    let title = c("Bölüm 1/2");
    let first = take(unsafe { podcasto_session_dir(root.as_ptr(), title.as_ptr()) });
    let first = first["dir"].as_str().unwrap().to_owned();
    assert!(first.ends_with(" Bölüm 1-2"), "{first}");
    std::fs::create_dir(&first).unwrap();
    let second = take(unsafe { podcasto_session_dir(root.as_ptr(), title.as_ptr()) });
    assert_eq!(second["dir"].as_str().unwrap(), format!("{first} 2"));
}

#[test]
fn scan_and_repair_session_via_ffi() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("crashed");
    let (h, _) = start(json!({ "out_dir": dir, "synthetic": 2 }));
    thread::sleep(Duration::from_millis(200));
    take(unsafe { podcasto_stop(h) });
    // Simulate a crash: one track has data the header does not cover, state still recording.
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(dir.join("track-02-ch2.wav"))
        .unwrap();
    std::io::Write::write_all(&mut f, &[0u8; 3000]).unwrap();
    drop(f);
    let manifest_path = dir.join("session.json");
    let text = std::fs::read_to_string(&manifest_path)
        .unwrap()
        .replace(r#""state": "finished""#, r#""state": "recording""#);
    std::fs::write(&manifest_path, text).unwrap();

    let root = c(tmp.path().to_str().unwrap());
    let scanned = take(unsafe { podcasto_scan_sessions(root.as_ptr()) });
    assert_eq!(scanned["sessions"][0]["state"], "recording", "{scanned}");

    let d = c(dir.to_str().unwrap());
    let repaired = take(unsafe { podcasto_repair(d.as_ptr()) });
    assert_eq!(repaired["state"], "failed", "{repaired}");
    let tracks = repaired["tracks"].as_array().unwrap();
    assert_eq!(tracks.len(), 2);
    assert!(
        tracks.iter().any(|t| t["trimmed_to"].is_u64()),
        "{repaired}"
    );
}

#[test]
fn host_take_can_promise_video() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("video take");
    let (h, started) = start(json!({ "out_dir": dir, "synthetic": 1, "video": true }));
    assert!(!h.is_null(), "{started}");
    take(unsafe { podcasto_stop(h) });
    let m: Value =
        serde_json::from_slice(&std::fs::read(dir.join("session.json")).unwrap()).unwrap();
    assert_eq!(m["video"], true);
}

#[test]
fn unknown_video_quality_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = c(&json!({ "bind": "127.0.0.1:0", "title": "x", "min_free_bytes": 0 }).to_string());
    let mut out: *mut c_char = ptr::null_mut();
    let room = unsafe { podcasto_room_host_start(cfg.as_ptr(), &mut out) };
    take(out);
    let cmd = c(&json!({ "cmd": "start_recording", "session_id": "s", "dir": tmp.path(), "video_max": "8k" }).to_string());
    let r = take(unsafe { podcasto_room_host_command(room, cmd.as_ptr()) });
    assert!(r["error"].as_str().unwrap().contains("8k"), "{r}");
    unsafe { podcasto_room_host_close(room) };
}
