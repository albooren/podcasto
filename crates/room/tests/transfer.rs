//! Guest takes uploaded to the host over the room connection (real QUIC on 127.0.0.1).

use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use room::guest::{GuestEvent, RoomGuest};
use room::host::{HostConfig, HostEvent, RoomHost};

const WAIT: Duration = Duration::from_secs(20);

fn host(min_free: u64) -> RoomHost {
    RoomHost::start(HostConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        title: "Bölüm 7".into(),
        min_free_bytes: min_free,
    })
    .unwrap()
}

fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !f() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn admitted(h: &RoomHost, name: &str) -> (RoomGuest, u32) {
    let g = RoomGuest::connect(h.invite(vec![h.local_addr().to_string()]), name.into());
    let mut pid = None;
    wait_until("waiting guest", || {
        for e in h.poll_events() {
            if let HostEvent::GuestWaiting {
                participant_id,
                name: n,
            } = e
                && n == name
            {
                pid = Some(participant_id);
            }
        }
        pid.is_some()
    });
    let pid = pid.unwrap();
    h.admit(pid);
    wait_until("admitted", || {
        g.poll_events()
            .iter()
            .any(|e| matches!(e, GuestEvent::Admitted))
    });
    (g, pid)
}

fn data(n: usize, seed: u8) -> Vec<u8> {
    (0..n)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

/// The guest folder on the host for this take.
fn landed(host_dir: &Path) -> PathBuf {
    let k = host_dir.join("konuklar");
    let entries: Vec<_> = fs::read_dir(&k)
        .map(|r| r.filter_map(Result::ok).collect())
        .unwrap_or_default();
    assert_eq!(entries.len(), 1, "{entries:?}");
    entries[0].path()
}

fn done_event(h: &RoomHost, seen: &mut Vec<HostEvent>) -> bool {
    seen.extend(h.poll_events());
    seen.iter()
        .any(|e| matches!(e, HostEvent::GuestTransfer { state, .. } if state == "done"))
}

#[test]
fn growing_take_arrives_byte_identical() {
    let h = host(0);
    let tmp = tempfile::tempdir().unwrap();
    let (host_dir, guest_dir) = (tmp.path().join("host"), tmp.path().join("guest"));
    fs::create_dir_all(&guest_dir).unwrap();
    let (g, pid) = admitted(&h, "Deniz");
    h.start_recording("s1", 1, Some(host_dir.clone()));
    let wav = guest_dir.join("track-01-deniz.wav");
    fs::write(&wav, data(1000, 1)).unwrap();
    g.upload("s1", guest_dir.clone());
    assert!(g.transfers_pending());
    // The file keeps growing while the take runs; the header zone changes too.
    for step in 1..=5 {
        thread::sleep(Duration::from_millis(100));
        let mut bytes = data(1000 + step * 200_000, 1);
        bytes[4] = step as u8;
        fs::write(&wav, &bytes).unwrap();
    }
    let mut final_bytes = data(1_000_000, 1);
    final_bytes[4] = 77;
    fs::write(&wav, &final_bytes).unwrap(); // trimmed and rewritten at finalize
    fs::write(
        guest_dir.join("session.json"),
        br#"{"remote":{"participant_id":1}}"#,
    )
    .unwrap();
    h.stop_recording();
    g.finish_upload("s1");
    let mut seen = Vec::new();
    wait_until("transfer done", || done_event(&h, &mut seen));
    let dir = landed(&host_dir);
    assert!(dir.file_name().unwrap().to_string_lossy().contains("Deniz"));
    assert_eq!(
        fs::read(dir.join("track-01-deniz.wav")).unwrap(),
        final_bytes
    );
    assert_eq!(
        fs::read(dir.join("session.json")).unwrap(),
        fs::read(guest_dir.join("session.json")).unwrap()
    );
    assert!(seen.iter().all(
        |e| !matches!(e, HostEvent::GuestTransfer { participant_id, .. } if *participant_id != pid)
    ));
    wait_until("guest sees done", || !g.transfers_pending());
}

#[test]
fn upload_resumes_after_a_dropped_connection() {
    let h = host(0);
    let tmp = tempfile::tempdir().unwrap();
    let (host_dir, guest_dir) = (tmp.path().join("host"), tmp.path().join("guest"));
    fs::create_dir_all(&guest_dir).unwrap();
    let (g, _) = admitted(&h, "Kaan");
    h.start_recording("s1", 1, Some(host_dir.clone()));
    let bytes = data(12_000_000, 3);
    fs::write(guest_dir.join("track-01-kaan.wav"), &bytes).unwrap();
    fs::write(guest_dir.join("session.json"), b"{}").unwrap();
    g.upload("s1", guest_dir.clone());
    g.finish_upload("s1");
    // Drop mid-way.
    let mut seen = Vec::new();
    wait_until("some bytes received", || {
        seen.extend(h.poll_events());
        seen.iter().any(
            |e| matches!(e, HostEvent::GuestTransfer { received_bytes, .. } if *received_bytes > 0),
        )
    });
    g.drop_connection();
    wait_until("transfer done", || done_event(&h, &mut seen));
    assert_eq!(
        fs::read(landed(&host_dir).join("track-01-kaan.wav")).unwrap(),
        bytes
    );
}

#[test]
fn waiting_guest_and_unknown_session_are_refused() {
    let h = host(0);
    let tmp = tempfile::tempdir().unwrap();
    let (host_dir, guest_dir) = (tmp.path().join("host"), tmp.path().join("guest"));
    fs::create_dir_all(&guest_dir).unwrap();
    fs::write(guest_dir.join("track-01-a.wav"), data(5000, 2)).unwrap();
    // Not admitted.
    let g = RoomGuest::connect(h.invite(vec![h.local_addr().to_string()]), "Mert".into());
    wait_until("waiting", || {
        g.poll_events()
            .iter()
            .any(|e| matches!(e, GuestEvent::Waiting))
    });
    h.start_recording("s1", 1, Some(host_dir.clone()));
    g.upload("s1", guest_dir.clone());
    g.finish_upload("s1");
    thread::sleep(Duration::from_millis(800));
    assert!(!host_dir.join("konuklar").exists());
    // Admitted, but for a take the host never started.
    let (g2, _) = admitted(&h, "Ece");
    g2.upload("nope", guest_dir.clone());
    g2.finish_upload("nope");
    thread::sleep(Duration::from_millis(800));
    // Ece joined during take s1, so her (empty) folder exists; nothing was written.
    let ece = landed(&host_dir);
    assert!(ece.to_string_lossy().ends_with(" Ece"), "{ece:?}");
    assert_eq!(fs::read_dir(&ece).unwrap().count(), 0);
    drop(g);
}

#[test]
fn low_host_disk_pauses_then_completes() {
    let h = host(u64::MAX / 2);
    let tmp = tempfile::tempdir().unwrap();
    let (host_dir, guest_dir) = (tmp.path().join("host"), tmp.path().join("guest"));
    fs::create_dir_all(&guest_dir).unwrap();
    let (g, _) = admitted(&h, "Selin");
    h.start_recording("s1", 1, Some(host_dir.clone()));
    let bytes = data(300_000, 5);
    fs::write(guest_dir.join("track-01-selin.wav"), &bytes).unwrap();
    fs::write(guest_dir.join("session.json"), b"{}").unwrap();
    g.upload("s1", guest_dir.clone());
    g.finish_upload("s1");
    let mut seen = Vec::new();
    wait_until("refused for disk", || {
        seen.extend(h.poll_events());
        seen.iter()
            .any(|e| matches!(e, HostEvent::GuestTransfer { state, .. } if state == "refused"))
    });
    h.set_min_free_bytes(0);
    wait_until("transfer done", || done_event(&h, &mut seen));
    assert_eq!(
        fs::read(landed(&host_dir).join("track-01-selin.wav")).unwrap(),
        bytes
    );
}

#[test]
fn live_audio_keeps_flowing_during_a_bulk_upload() {
    let h = host(0);
    let tmp = tempfile::tempdir().unwrap();
    let (host_dir, guest_dir) = (tmp.path().join("host"), tmp.path().join("guest"));
    fs::create_dir_all(&guest_dir).unwrap();
    let (g, pid) = admitted(&h, "Ozan");
    h.start_recording("s1", 1, Some(host_dir.clone()));
    fs::write(guest_dir.join("track-01-ozan.wav"), data(20_000_000, 9)).unwrap();
    fs::write(guest_dir.join("session.json"), b"{}").unwrap();
    g.upload("s1", guest_dir.clone());
    g.finish_upload("s1");
    let mut got = 0;
    for seq in 0..100u32 {
        g.send_audio(seq, &[seq as u8; 120]);
        thread::sleep(Duration::from_millis(20));
        while let Some((from, _, _)) = h.recv_audio() {
            if from == pid {
                got += 1;
            }
        }
    }
    thread::sleep(Duration::from_millis(200));
    while h.recv_audio().is_some() {
        got += 1;
    }
    assert!(
        got >= 90,
        "only {got}/100 audio packets arrived during the upload"
    );
}

#[test]
fn every_guest_in_the_take_gets_a_folder_even_before_sending() {
    let h = host(0);
    let tmp = tempfile::tempdir().unwrap();
    let host_dir = tmp.path().join("host");
    let (_g, pid) = admitted(&h, "Ece");
    h.start_recording("s1", 1, Some(host_dir.clone()));
    assert_eq!(
        landed(&host_dir).file_name().unwrap().to_string_lossy(),
        format!("{pid:02} Ece")
    );
    let (_g2, pid2) = admitted(&h, "Mert");
    let k = host_dir.join("konuklar");
    wait_until("late guest folder", || {
        k.join(format!("{pid2:02} Mert")).is_dir()
    });
}

#[test]
fn video_arrives_after_the_audio_is_reported_done() {
    let h = host(0);
    let tmp = tempfile::tempdir().unwrap();
    let (host_dir, guest_dir) = (tmp.path().join("host"), tmp.path().join("guest"));
    fs::create_dir_all(&guest_dir).unwrap();
    let (g, _) = admitted(&h, "Mert");
    h.start_recording("s1", 1, Some(host_dir.clone()));
    fs::write(guest_dir.join("track-01-mert.wav"), data(400_000, 4)).unwrap();
    fs::write(
        guest_dir.join("session.json"),
        br#"{"video":true,"tracks":[{"file_name":"track-01-mert.wav"}]}"#,
    )
    .unwrap();
    let segment = data(3_000_000, 5);
    fs::write(guest_dir.join("video-01-000.mov"), &segment).unwrap();
    fs::write(
        guest_dir.join("video.json"),
        br#"{"state":"finished","segments":[{"file":"video-01-000.mov"}]}"#,
    )
    .unwrap();
    g.upload("s1", guest_dir.clone());
    h.stop_recording();
    g.finish_upload("s1");
    let mut seen = Vec::new();
    wait_until("transfer done", || done_event(&h, &mut seen));
    let states: Vec<&str> = seen
        .iter()
        .filter_map(|e| match e {
            HostEvent::GuestTransfer { state, .. } => Some(state.as_str()),
            _ => None,
        })
        .collect();
    let audio = states.iter().position(|s| *s == "audio_done");
    assert!(audio.is_some_and(|i| i < states.len() - 1), "{states:?}");
    assert_eq!(
        fs::read(landed(&host_dir).join("video-01-000.mov")).unwrap(),
        segment
    );
    let mut progress = Vec::new();
    wait_until("guest sees done", || {
        progress.extend(g.poll_events());
        progress
            .iter()
            .any(|e| matches!(e, GuestEvent::TransferProgress { done: true, .. }))
    });
    assert!(progress.iter().any(|e| matches!(
        e,
        GuestEvent::TransferProgress { audio_done: true, video_total_bytes, .. } if *video_total_bytes > 3_000_000
    )), "{progress:?}");
}
