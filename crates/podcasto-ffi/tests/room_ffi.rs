//! A host room and a recording guest through the C API, as the two apps use it.

use std::ffi::{CStr, CString, c_char};
use std::ptr;
use std::thread;
use std::time::{Duration, Instant};

use podcasto_ffi::*;
use serde_json::{Value, json};

fn take(p: *mut c_char) -> Value {
    assert!(!p.is_null());
    let text = unsafe { CStr::from_ptr(p) }.to_str().unwrap().to_owned();
    unsafe { podcasto_string_free(p) };
    serde_json::from_str(&text).unwrap()
}

fn c(v: &Value) -> CString {
    CString::new(v.to_string()).unwrap()
}

struct Host(*mut PodcastoRoomHost);
struct Guest(*mut PodcastoRoomGuest);

impl Host {
    fn cmd(&self, v: Value) -> Value {
        take(unsafe { podcasto_room_host_command(self.0, c(&v).as_ptr()) })
    }
    fn events(&self) -> Vec<Value> {
        let v = take(unsafe { podcasto_room_host_events(self.0) });
        v["events"].as_array().unwrap().clone()
    }
}

impl Guest {
    fn cmd(&self, v: Value) -> Value {
        take(unsafe { podcasto_room_guest_command(self.0, c(&v).as_ptr()) })
    }
    fn poll(&self) -> Value {
        take(unsafe { podcasto_room_guest_events(self.0) })
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        unsafe { podcasto_room_host_close(self.0) };
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        unsafe { podcasto_room_guest_close(self.0) };
    }
}

fn wait<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn find(events: &[Value], ty: &str) -> Option<Value> {
    events.iter().find(|e| e["type"] == ty).cloned()
}

fn setup(root: &std::path::Path) -> (Host, Guest, u64) {
    let mut out: *mut c_char = ptr::null_mut();
    let cfg = json!({ "bind": "127.0.0.1:0", "title": "Bölüm 9", "min_free_bytes": 0 });
    let h = unsafe { podcasto_room_host_start(c(&cfg).as_ptr(), &mut out) };
    let info = take(out);
    assert!(!h.is_null(), "{info}");
    let host = Host(h);
    let link = info["link"].as_str().unwrap().to_owned();
    assert!(link.starts_with("podcasto://join?"));
    assert!(info["port"].as_u64().unwrap() > 0);

    let parsed =
        take(unsafe { podcasto_invite_parse(CString::new(link.clone()).unwrap().as_ptr()) });
    assert_eq!(parsed["title"], "Bölüm 9");

    let gcfg = json!({
        "link": link, "name": "Deniz", "sessions_root": root, "synthetic": 1
    });
    let mut out: *mut c_char = ptr::null_mut();
    let g = unsafe { podcasto_room_guest_join(c(&gcfg).as_ptr(), &mut out) };
    let ginfo = take(out);
    assert!(!g.is_null(), "{ginfo}");
    let guest = Guest(g);

    let mut seen = Vec::new();
    let pid = wait("guest waiting", || {
        seen.extend(host.events());
        find(&seen, "guest_waiting").map(|e| e["participant_id"].as_u64().unwrap())
    });
    host.cmd(json!({ "cmd": "admit", "participant_id": pid }));
    let mut gseen = Vec::new();
    wait("admitted", || {
        gseen.extend(guest.poll()["events"].as_array().unwrap().clone());
        find(&gseen, "admitted")
    });
    (host, guest, pid)
}

#[test]
fn host_recording_drives_guest_recording() {
    let tmp = tempfile::tempdir().unwrap();
    let (host, guest, pid) = setup(tmp.path());

    let started = host.cmd(json!({ "cmd": "start_recording", "session_id": "s1" }));
    assert!(started["host_start_ns"].as_u64().unwrap() > 0, "{started}");
    let dir = wait("guest recording", || {
        let v = guest.poll();
        v["recording"]["dir"].as_str().map(str::to_owned)
    });
    assert!(dir.ends_with("Bölüm 9 (konuk)"), "{dir}");
    let manifest: Value = serde_json::from_slice(
        &std::fs::read(std::path::Path::new(&dir).join("session.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(manifest["remote"]["participant_id"], pid);
    assert_eq!(
        manifest["remote"]["host_start_ns"],
        started["host_start_ns"]
    );

    let mut hseen = Vec::new();
    wait("guest status at host", || {
        hseen.extend(host.events());
        hseen
            .iter()
            .find(|e| e["type"] == "guest_status" && e["state"] == "recording")
            .cloned()
    });

    host.cmd(json!({ "cmd": "stop_recording" }));
    let mut gseen = Vec::new();
    let stopped = wait("guest stopped", || {
        gseen.extend(guest.poll()["events"].as_array().unwrap().clone());
        find(&gseen, "recording_stopped")
    });
    assert_eq!(stopped["summary"]["state"], "finished", "{stopped}");
    wait("final status at host", || {
        hseen.extend(host.events());
        hseen
            .iter()
            .find(|e| e["type"] == "guest_status" && e["state"] == "finished")
            .cloned()
    });
    let manifest: Value = serde_json::from_slice(
        &std::fs::read(std::path::Path::new(&dir).join("session.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(manifest["state"], "finished");
    assert!(manifest["remote"]["clock_rtt_ns"].is_u64(), "{manifest}");
}

#[test]
fn removed_guest_stops_and_keeps_files() {
    let tmp = tempfile::tempdir().unwrap();
    let (host, guest, pid) = setup(tmp.path());
    host.cmd(json!({ "cmd": "start_recording", "session_id": "s2" }));
    let dir = wait("guest recording", || {
        guest.poll()["recording"]["dir"].as_str().map(str::to_owned)
    });
    thread::sleep(Duration::from_millis(200));
    host.cmd(json!({ "cmd": "remove", "participant_id": pid }));
    let mut gseen = Vec::new();
    wait("removed + stopped", || {
        gseen.extend(guest.poll()["events"].as_array().unwrap().clone());
        (find(&gseen, "removed").is_some() && find(&gseen, "recording_stopped").is_some())
            .then_some(())
    });
    assert!(
        std::path::Path::new(&dir)
            .join("track-01-deniz.wav")
            .exists()
    );
}

#[test]
fn audio_passes_through_the_c_api() {
    let tmp = tempfile::tempdir().unwrap();
    let (host, guest, pid) = setup(tmp.path());
    let payload = b"opus-frame";
    unsafe { podcasto_room_guest_send_audio(guest.0, 9, payload.as_ptr(), payload.len()) };
    let mut buf = [0u8; 64];
    let (mut sender, mut seq) = (u32::MAX, 0u32);
    let n = wait("host audio", || {
        let n = unsafe {
            podcasto_room_host_recv_audio(
                host.0,
                buf.as_mut_ptr(),
                buf.len(),
                &mut sender,
                &mut seq,
            )
        };
        (n >= 0).then_some(n)
    });
    assert_eq!(&buf[..n as usize], payload);
    assert_eq!((u64::from(sender), seq), (pid, 9));
    assert_eq!(
        unsafe {
            podcasto_room_host_recv_audio(
                host.0,
                buf.as_mut_ptr(),
                buf.len(),
                &mut sender,
                &mut seq,
            )
        },
        -1
    );
}

#[test]
fn bad_link_is_an_error() {
    let v = take(unsafe {
        podcasto_invite_parse(CString::new("https://example.com").unwrap().as_ptr())
    });
    assert!(v["error"].as_str().unwrap().contains("davet"), "{v}");
    let mut out: *mut c_char = ptr::null_mut();
    let g = unsafe {
        podcasto_room_guest_join(
            c(&json!({"link": "nope", "name": "x", "sessions_root": "/tmp"})).as_ptr(),
            &mut out,
        )
    };
    assert!(g.is_null());
    assert!(take(out)["error"].is_string());
}

#[test]
fn guest_mute_command_reaches_host() {
    let tmp = tempfile::tempdir().unwrap();
    let (host, guest, pid) = setup(tmp.path());
    assert_eq!(
        guest.cmd(json!({ "cmd": "set_muted", "muted": true })),
        json!({})
    );
    let mut hseen = Vec::new();
    wait("muted at host", || {
        hseen.extend(host.events());
        hseen
            .iter()
            .find(|e| {
                e["type"] == "guest_muted" && e["participant_id"] == pid && e["muted"] == true
            })
            .cloned()
    });
    assert_eq!(guest.poll()["muted"], true);
    assert!(guest.cmd(json!({ "cmd": "dance" }))["error"].is_string());
}

#[test]
fn guest_take_lands_in_the_host_session_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let (guest_root, host_dir) = (tmp.path().join("guest"), tmp.path().join("host session"));
    let (host, guest, pid) = setup(&guest_root);
    host.cmd(json!({ "cmd": "start_recording", "session_id": "s3", "dir": host_dir }));
    let dir = wait("guest recording", || {
        guest.poll()["recording"]["dir"].as_str().map(str::to_owned)
    });
    let mut gseen = Vec::new();
    wait("upload under way", || {
        let v = guest.poll();
        gseen.extend(v["events"].as_array().unwrap().clone());
        (v["pending"] == true).then_some(())
    });
    thread::sleep(Duration::from_millis(600));
    host.cmd(json!({ "cmd": "stop_recording" }));
    let mut hseen = Vec::new();
    let done = wait("transfer done at host", || {
        hseen.extend(host.events());
        hseen
            .iter()
            .find(|e| e["type"] == "guest_transfer" && e["state"] == "done")
            .cloned()
    });
    assert_eq!(done["participant_id"], pid);
    let landed = host_dir.join("konuklar").join(format!("{pid:02} Deniz"));
    for file in ["track-01-deniz.wav", "session.json"] {
        assert_eq!(
            std::fs::read(landed.join(file)).unwrap(),
            std::fs::read(std::path::Path::new(&dir).join(file)).unwrap(),
            "{file}"
        );
    }
    let progress = wait("guest sees done", || {
        let v = guest.poll();
        gseen.extend(v["events"].as_array().unwrap().clone());
        (v["pending"] == false && v["transfer"]["done"] == true).then(|| v["transfer"].clone())
    });
    assert_eq!(
        progress["acked_bytes"], progress["total_bytes"],
        "{progress}"
    );
    assert!(
        gseen.iter().any(|e| e["type"] == "transfer_progress"),
        "{gseen:?}"
    );
}

/// The whole chain on one Mac: host recorder + room, a recording guest, transfer, merge.
/// Both run on the same clock, so the guest's offset must equal the gap between the two
/// first captured frames.
#[test]
fn merge_places_a_real_guest_take_by_clock() {
    let tmp = tempfile::tempdir().unwrap();
    let (guest_root, host_dir) = (tmp.path().join("guest"), tmp.path().join("host"));
    let (host, guest, _) = setup(&guest_root);
    let cfg = json!({ "out_dir": host_dir, "synthetic": 1, "labels": ["Sen"] });
    let mut out: *mut c_char = ptr::null_mut();
    let rec = unsafe { podcasto_start(c(&cfg).as_ptr(), &mut out) };
    take(out);
    assert!(!rec.is_null());
    host.cmd(json!({ "cmd": "start_recording", "session_id": "m1", "dir": host_dir }));
    wait("guest recording", || {
        guest.poll()["recording"]["dir"].as_str().map(str::to_owned)
    });
    thread::sleep(Duration::from_secs(4));
    host.cmd(json!({ "cmd": "stop_recording" }));
    take(unsafe { podcasto_stop(rec) });
    let mut seen = Vec::new();
    wait("transfer done", || {
        seen.extend(host.events());
        seen.iter()
            .find(|e| e["type"] == "guest_transfer" && e["state"] == "done")
            .cloned()
    });
    let report = take(unsafe { podcasto_merge(c(&json!({ "dir": host_dir })).as_ptr()) });
    let g = &report["sources"][1];
    assert_eq!(g["method"], "clock", "{report}");
    let first = |dir: &std::path::Path| -> f64 {
        let m: Value =
            serde_json::from_slice(&std::fs::read(dir.join("session.json")).unwrap()).unwrap();
        let a = &m["timing"][0];
        a["host_ns"].as_f64().unwrap() - a["frame"].as_f64().unwrap() * 1e9 / 48_000.0
    };
    let guest_dir = std::fs::read_dir(host_dir.join("konuklar"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let expected_ms = (first(&guest_dir) - first(&host_dir)) / 1e6;
    let got = g["offset_ms"].as_f64().unwrap();
    eprintln!("offset {got:.3} ms, expected {expected_ms:.3} ms, {g}");
    assert!((got - expected_ms).abs() < 5.0, "{report}");
}

#[test]
fn guest_video_consent_cap_and_state_travel_with_the_take() {
    let tmp = tempfile::tempdir().unwrap();
    let (host, guest, _) = setup(tmp.path());
    guest.cmd(json!({ "cmd": "set_video", "enabled": true }));
    host.cmd(json!({ "cmd": "start_recording", "session_id": "v1", "video_max": "1080p" }));
    let rec = wait("guest recording", || {
        let v = guest.poll();
        v["recording"]["dir"]
            .is_string()
            .then(|| v["recording"].clone())
    });
    assert_eq!(rec["video_max"], "1080p", "{rec}");
    assert_eq!(rec["video"], true, "{rec}");
    guest.cmd(json!({ "cmd": "video_status", "text": "kaydediyor 1080p" }));
    let mut hseen = Vec::new();
    wait("video state at host", || {
        hseen.extend(host.events());
        hseen
            .iter()
            .find(|e| e["type"] == "guest_status" && e["video"] == "kaydediyor 1080p")
            .cloned()
    });
    host.cmd(json!({ "cmd": "stop_recording" }));
    let dir = rec["dir"].as_str().unwrap().to_owned();
    let manifest = wait("finished manifest", || {
        let m: Value = serde_json::from_slice(
            &std::fs::read(std::path::Path::new(&dir).join("session.json")).ok()?,
        )
        .ok()?;
        (m["state"] == "finished").then_some(m)
    });
    assert_eq!(manifest["video"], true);
}

#[test]
fn without_video_consent_the_take_promises_no_video() {
    let tmp = tempfile::tempdir().unwrap();
    let (host, guest, _) = setup(tmp.path());
    host.cmd(json!({ "cmd": "start_recording", "session_id": "v2", "video_max": "4k" }));
    let rec = wait("guest recording", || {
        let v = guest.poll();
        v["recording"]["dir"]
            .is_string()
            .then(|| v["recording"].clone())
    });
    assert_eq!(rec["video"], false, "{rec}");
}
