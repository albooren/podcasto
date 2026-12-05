//! Merge through the C API.

use std::ffi::{CStr, CString, c_char};

use podcasto_ffi::*;
use serde_json::{Value, json};

fn call(config: Value) -> Value {
    let c = CString::new(config.to_string()).unwrap();
    let p: *mut c_char = unsafe { podcasto_merge(c.as_ptr()) };
    assert!(!p.is_null());
    let text = unsafe { CStr::from_ptr(p) }.to_str().unwrap().to_owned();
    unsafe { podcasto_string_free(p) };
    serde_json::from_str(&text).unwrap()
}

#[test]
fn merges_a_session_and_reports_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("s");
    let cfg = json!({ "out_dir": dir, "synthetic": 1, "labels": ["Sen"] });
    let c = CString::new(cfg.to_string()).unwrap();
    let mut out: *mut c_char = std::ptr::null_mut();
    let h = unsafe { podcasto_start(c.as_ptr(), &mut out) };
    unsafe { podcasto_string_free(out) };
    assert!(!h.is_null());
    std::thread::sleep(std::time::Duration::from_millis(600));
    unsafe { podcasto_string_free(podcasto_stop(h)) };

    let report = call(json!({ "dir": dir, "lufs": -16.0 }));
    assert_eq!(report["sources"][0]["file"], "01 Sen.wav", "{report}");
    assert!(dir.join("teslim").join("birlestirme.json").exists());
    let bad = call(json!({ "dir": tmp.path().join("yok") }));
    assert!(bad["error"].is_string(), "{bad}");
}
