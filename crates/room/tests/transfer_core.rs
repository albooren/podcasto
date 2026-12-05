//! Transfer bookkeeping without a network: the host's inbox and the guest's outbox.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use room::transfer::{
    FileState, HEADER_ZONE, Inbox, MAX_CHUNK, MAX_FILES, Outbox, Refusal, is_video, valid_file_name,
};
use sha2::{Digest, Sha256};

fn plenty(_: &Path) -> u64 {
    u64::MAX / 2
}

static FREE: AtomicU64 = AtomicU64::new(0);
fn controlled(_: &Path) -> u64 {
    FREE.load(Ordering::SeqCst)
}

fn sha(b: &[u8]) -> [u8; 32] {
    Sha256::digest(b).into()
}

fn wav_bytes(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 7 % 251) as u8).collect()
}

/// Sends a whole file through an inbox the way the guest would.
fn deliver(inbox: &mut Inbox, file: &str, bytes: &[u8]) {
    let zone = if file.ends_with(".wav") {
        HEADER_ZONE as usize
    } else {
        0
    };
    let mut off = zone;
    while off < bytes.len() {
        let end = (off + 1000).min(bytes.len());
        inbox.write(file, off as u64, &bytes[off..end]).unwrap();
        off = end;
    }
    let header = &bytes[..zone.min(bytes.len())];
    assert!(
        inbox
            .finish(file, header, bytes.len() as u64, sha(bytes))
            .unwrap()
    );
}

#[test]
fn file_names() {
    for good in [
        "track-01-deniz.wav",
        "track-12-ch.wav",
        "session.json",
        "track-03-a-b-c.wav",
    ] {
        assert!(valid_file_name(good), "{good}");
    }
    for bad in [
        "../x.wav",
        "/etc/passwd",
        "track-01-a.wav/../../x",
        "track-1-a.wav",
        "track-01-A.wav",
        "track-01-a.mp3",
        "session.json.part",
        "",
        "track-01-.wav",
        &format!("track-01-{}.wav", "a".repeat(80)),
    ] {
        assert!(!valid_file_name(bad), "{bad}");
    }
}

#[test]
fn delivered_files_are_identical_and_renamed() {
    let tmp = tempfile::tempdir().unwrap();
    let mut inbox = Inbox::new(tmp.path().join("g"), 0, plenty);
    let wav = wav_bytes(10_000);
    deliver(&mut inbox, "track-01-deniz.wav", &wav);
    let json = br#"{"remote":{"room_id":"r"}}"#.to_vec();
    deliver(&mut inbox, "session.json", &json);
    assert_eq!(
        fs::read(tmp.path().join("g/track-01-deniz.wav")).unwrap(),
        wav
    );
    assert_eq!(fs::read(tmp.path().join("g/session.json")).unwrap(), json);
    assert!(!tmp.path().join("g/track-01-deniz.wav.part").exists());
    let state = inbox.state();
    assert!(state.iter().all(|f| f.done), "{state:?}");
}

#[test]
fn gaps_and_header_zone_writes_are_refused_overlaps_are_fine() {
    let tmp = tempfile::tempdir().unwrap();
    let mut inbox = Inbox::new(tmp.path().to_path_buf(), 0, plenty);
    let f = "track-01-a.wav";
    let z = HEADER_ZONE;
    assert!(matches!(
        inbox.write(f, 0, b"x"),
        Err(Refusal::BadOffset { .. })
    ));
    assert!(
        matches!(inbox.write(f, z + 10, b"x"), Err(Refusal::Gap { received }) if received == z)
    );
    assert_eq!(inbox.write(f, z, &[1; 100]).unwrap(), z + 100);
    assert_eq!(inbox.write(f, z + 50, &[1; 100]).unwrap(), z + 150);
    assert_eq!(inbox.total_received(), 150);
}

#[test]
fn bad_names_and_oversize_are_refused_and_write_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let mut inbox = Inbox::new(tmp.path().join("g"), 0, plenty);
    assert!(matches!(
        inbox.write("../evil.wav", HEADER_ZONE, b"x"),
        Err(Refusal::BadName)
    ));
    assert!(matches!(
        inbox.write("session.json", 2 << 20, b"x"),
        Err(Refusal::Gap { .. } | Refusal::TooLarge)
    ));
    assert!(matches!(
        inbox.write("session.json", 0, &vec![0; (1 << 20) + 1]),
        Err(Refusal::TooLarge)
    ));
    assert!(!tmp.path().join("evil.wav").exists());
    assert!(
        fs::read_dir(tmp.path())
            .unwrap()
            .all(|e| e.unwrap().file_name() == "g")
    );
}

#[test]
fn too_many_files_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let mut inbox = Inbox::new(tmp.path().to_path_buf(), 0, plenty);
    assert_eq!(MAX_FILES, 512);
    for i in 0..MAX_FILES {
        inbox
            .write(&format!("video-01-{i:03}.mov"), 0, b"x")
            .unwrap();
    }
    assert!(matches!(
        inbox.write("track-65-a.wav", HEADER_ZONE, b"x"),
        Err(Refusal::TooManyFiles)
    ));
}

#[test]
fn low_disk_refuses_until_space_returns() {
    let tmp = tempfile::tempdir().unwrap();
    let mut inbox = Inbox::new(tmp.path().to_path_buf(), 1_000_000, controlled);
    FREE.store(1_000_050, Ordering::SeqCst);
    assert!(matches!(
        inbox.write("track-01-a.wav", HEADER_ZONE, &[0; 100]),
        Err(Refusal::DiskFull)
    ));
    FREE.store(5_000_000, Ordering::SeqCst);
    assert!(
        inbox
            .write("track-01-a.wav", HEADER_ZONE, &[0; 100])
            .is_ok()
    );
}

#[test]
fn hash_mismatch_resets_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    let mut inbox = Inbox::new(tmp.path().to_path_buf(), 0, plenty);
    let wav = wav_bytes(1000);
    let f = "track-01-a.wav";
    inbox
        .write(f, HEADER_ZONE, &wav[HEADER_ZONE as usize..])
        .unwrap();
    assert!(!inbox.finish(f, &wav[..128], 1000, [0; 32]).unwrap());
    assert_eq!(
        inbox.state(),
        vec![FileState {
            file: f.into(),
            received: HEADER_ZONE,
            done: false
        }]
    );
    assert!(!tmp.path().join(f).exists());
    deliver(&mut inbox, f, &wav);
    assert_eq!(fs::read(tmp.path().join(f)).unwrap(), wav);
}

#[test]
fn finishing_before_all_data_arrived_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let mut inbox = Inbox::new(tmp.path().to_path_buf(), 0, plenty);
    let wav = wav_bytes(1000);
    inbox
        .write("track-01-a.wav", HEADER_ZONE, &wav[128..500])
        .unwrap();
    assert!(matches!(
        inbox.finish("track-01-a.wav", &wav[..128], 1000, sha(&wav)),
        Err(Refusal::Incomplete { received: 500 })
    ));
}

#[test]
fn file_trimmed_at_finalize_ends_identical() {
    let tmp = tempfile::tempdir().unwrap();
    let mut inbox = Inbox::new(tmp.path().to_path_buf(), 0, plenty);
    let long = wav_bytes(2000);
    inbox
        .write("track-01-a.wav", HEADER_ZONE, &long[128..])
        .unwrap();
    let mut short = long[..1500].to_vec();
    short[4] = 99; // the recorder rewrote the header after trimming
    assert!(
        inbox
            .finish("track-01-a.wav", &short[..128], 1500, sha(&short))
            .unwrap()
    );
    assert_eq!(fs::read(tmp.path().join("track-01-a.wav")).unwrap(), short);
}

#[test]
fn outbox_skips_header_zone_never_reads_past_eof_and_holds_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let wav = tmp.path().join("track-01-a.wav");
    fs::write(&wav, wav_bytes(100)).unwrap();
    fs::write(tmp.path().join("session.json"), b"{}").unwrap();
    fs::write(tmp.path().join("notes.txt"), b"private").unwrap();
    let mut out = Outbox::new(tmp.path().to_path_buf());
    assert!(
        out.next_chunk().is_none(),
        "nothing past the header zone yet, manifest waits"
    );
    let data = wav_bytes(MAX_CHUNK + 1000);
    fs::write(&wav, &data).unwrap();
    let c = out.next_chunk().unwrap();
    assert_eq!(
        (c.file.as_str(), c.offset, c.bytes.len()),
        ("track-01-a.wav", HEADER_ZONE, MAX_CHUNK)
    );
    assert_eq!(c.bytes, data[128..128 + MAX_CHUNK]);
    let c = out.next_chunk().unwrap();
    assert_eq!(c.offset, HEADER_ZONE + MAX_CHUNK as u64);
    assert_eq!(c.offset as usize + c.bytes.len(), data.len());
    assert!(out.next_chunk().is_none());
    assert!(out.ready_to_finish().is_empty(), "take still running");
    out.set_finished();
    assert!(out.next_chunk().is_none(), "manifest waits for the track");
    assert_eq!(out.ready_to_finish(), vec!["track-01-a.wav".to_string()]);
    out.ack(&[FileState {
        file: "track-01-a.wav".into(),
        received: data.len() as u64,
        done: true,
    }]);
    let c = out.next_chunk().unwrap();
    assert_eq!(
        (c.file.as_str(), c.offset, c.bytes.as_slice()),
        ("session.json", 0, &b"{}"[..])
    );
    assert_eq!(out.ready_to_finish(), vec!["session.json".to_string()]);
    let (header, len, digest) = out.finish_info("track-01-a.wav").unwrap();
    assert_eq!(
        (header.as_slice(), len, digest),
        (&data[..128], data.len() as u64, sha(&data))
    );
}

#[test]
fn outbox_resyncs_to_the_hosts_counts() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("track-01-a.wav"), wav_bytes(5000)).unwrap();
    let mut out = Outbox::new(tmp.path().to_path_buf());
    while out.next_chunk().is_some() {}
    // The connection dropped; the host only got 1000 bytes.
    out.resync(&[FileState {
        file: "track-01-a.wav".into(),
        received: 1000,
        done: false,
    }]);
    let c = out.next_chunk().unwrap();
    assert_eq!(c.offset, 1000);
    out.set_finished();
    while out.next_chunk().is_some() {}
    out.mark_finish_sent("track-01-a.wav");
    assert!(out.ready_to_finish().is_empty());
    out.resync(&[FileState {
        file: "track-01-a.wav".into(),
        received: 5000,
        done: true,
    }]);
    assert!(out.all_done());
    let _: HashMap<String, u64> = out.acked();
}

#[test]
fn periodic_acks_do_not_resend_data_in_flight() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("track-01-a.wav"), wav_bytes(MAX_CHUNK * 3)).unwrap();
    let mut out = Outbox::new(tmp.path().to_path_buf());
    let first = out.next_chunk().unwrap();
    let _second = out.next_chunk().unwrap();
    // The host acknowledges only the first chunk so far.
    out.ack(&[FileState {
        file: "track-01-a.wav".into(),
        received: first.offset + first.bytes.len() as u64,
        done: false,
    }]);
    let third = out.next_chunk().unwrap();
    assert_eq!(third.offset, HEADER_ZONE + 2 * MAX_CHUNK as u64);
    assert_eq!(out.progress().0, MAX_CHUNK as u64);
}

#[test]
fn failed_hash_and_early_finish_are_retried() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("track-01-a.wav"), wav_bytes(1000)).unwrap();
    let mut out = Outbox::new(tmp.path().to_path_buf());
    out.set_finished();
    while out.next_chunk().is_some() {}
    out.mark_finish_sent("track-01-a.wav");
    out.finish_refused("track-01-a.wav");
    assert_eq!(out.ready_to_finish(), vec!["track-01-a.wav".to_string()]);
    out.mark_finish_sent("track-01-a.wav");
    out.restart("track-01-a.wav");
    assert_eq!(out.next_chunk().unwrap().offset, HEADER_ZONE);
    assert!(out.ready_to_finish().is_empty() || out.next_chunk().is_none());
}

#[test]
fn reconnect_resync_resends_what_the_host_lacks() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("track-01-a.wav"), wav_bytes(5000)).unwrap();
    fs::write(tmp.path().join("track-02-b.wav"), wav_bytes(5000)).unwrap();
    let mut out = Outbox::new(tmp.path().to_path_buf());
    while out.next_chunk().is_some() {}
    // The host never saw file 2 at all.
    out.resync(&[FileState {
        file: "track-01-a.wav".into(),
        received: 4000,
        done: false,
    }]);
    let mut offsets: Vec<(String, u64)> = std::iter::from_fn(|| out.next_chunk())
        .map(|c| (c.file, c.offset))
        .collect();
    offsets.sort();
    assert_eq!(
        offsets,
        vec![
            ("track-01-a.wav".into(), 4000),
            ("track-02-b.wav".into(), HEADER_ZONE)
        ]
    );
}

#[test]
fn manifest_goes_last_after_every_track_is_verified() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("track-01-a.wav"), wav_bytes(5000)).unwrap();
    fs::write(tmp.path().join("session.json"), b"{}").unwrap();
    let mut out = Outbox::new(tmp.path().to_path_buf());
    out.set_finished();
    let files: Vec<String> = std::iter::from_fn(|| out.next_chunk())
        .map(|c| c.file)
        .collect();
    assert!(files.iter().all(|f| f != "session.json"), "{files:?}");
    assert_eq!(out.ready_to_finish(), vec!["track-01-a.wav".to_string()]);
    out.mark_finish_sent("track-01-a.wav");
    assert!(out.ready_to_finish().is_empty());
    out.ack(&[FileState {
        file: "track-01-a.wav".into(),
        received: 5000,
        done: true,
    }]);
    assert_eq!(out.next_chunk().unwrap().file, "session.json");
    assert_eq!(out.ready_to_finish(), vec!["session.json".to_string()]);
}

#[test]
fn inbox_is_complete_only_with_every_track_the_manifest_names() {
    let tmp = tempfile::tempdir().unwrap();
    let mut inbox = Inbox::new(tmp.path().to_path_buf(), 0, plenty);
    let json =
        br#"{"tracks":[{"file_name":"track-01-a.wav"},{"file_name":"track-02-b.wav"}]}"#.to_vec();
    deliver(&mut inbox, "track-01-a.wav", &wav_bytes(1000));
    deliver(&mut inbox, "session.json", &json);
    assert!(!inbox.complete(), "track 2 never arrived");
    deliver(&mut inbox, "track-02-b.wav", &wav_bytes(1000));
    assert!(inbox.complete());
}

#[test]
fn video_file_names() {
    for good in ["video-01-000.mov", "video-02-137.mov", "video.json"] {
        assert!(valid_file_name(good), "{good}");
    }
    for bad in [
        "video-1-000.mov",
        "video-01-00.mov",
        "video-01-000.mp4",
        ".video-01-000.mov.part",
        "video-01-000.mov.part",
        "video-aa-000.mov",
        "video.json.part",
    ] {
        assert!(!valid_file_name(bad), "{bad}");
    }
    assert!(is_video("video-01-000.mov") && is_video("video.json"));
    assert!(!is_video("track-01-a.wav") && !is_video("session.json"));
}

const VIDEO_DONE: &[u8] =
    br#"{"state":"finished","segments":[{"file":"video-01-000.mov"},{"file":"video-01-001.mov"}]}"#;

fn video_take(dir: &Path, video_json: &[u8]) {
    fs::write(dir.join("track-01-a.wav"), wav_bytes(3000)).unwrap();
    fs::write(dir.join("session.json"), br#"{"video":true}"#).unwrap();
    fs::write(dir.join("video-01-000.mov"), wav_bytes(5000)).unwrap();
    fs::write(dir.join("video-01-001.mov"), wav_bytes(4000)).unwrap();
    fs::write(dir.join("video.json"), video_json).unwrap();
}

/// Sends everything the outbox offers, verifying each finished file at once; returns
/// the files in the order they were verified.
fn drain(out: &mut Outbox) -> Vec<String> {
    let mut order = Vec::new();
    loop {
        while out.next_chunk().is_some() {}
        let ready = out.ready_to_finish();
        let Some(file) = ready.into_iter().next() else {
            return order;
        };
        out.mark_finish_sent(&file);
        out.ack(&[FileState {
            file: file.clone(),
            received: 0,
            done: true,
        }]);
        order.push(file);
    }
}

#[test]
fn video_goes_after_the_audio_and_video_json_last() {
    let tmp = tempfile::tempdir().unwrap();
    video_take(tmp.path(), VIDEO_DONE);
    let mut out = Outbox::new(tmp.path().to_path_buf());
    out.set_finished();
    out.set_allow_video(true);
    assert_eq!(
        drain(&mut out),
        [
            "track-01-a.wav",
            "session.json",
            "video-01-000.mov",
            "video-01-001.mov",
            "video.json"
        ]
    );
    assert!(out.audio_done() && out.all_done());
}

#[test]
fn video_waits_while_not_allowed_or_the_take_runs() {
    let tmp = tempfile::tempdir().unwrap();
    video_take(tmp.path(), VIDEO_DONE);
    let mut out = Outbox::new(tmp.path().to_path_buf());
    out.set_allow_video(true);
    let chunks: Vec<String> = std::iter::from_fn(|| out.next_chunk())
        .map(|c| c.file)
        .collect();
    assert!(
        chunks.iter().all(|f| !is_video(f)),
        "running take: {chunks:?}"
    );
    out.set_finished();
    out.set_allow_video(false);
    assert_eq!(drain(&mut out), ["track-01-a.wav", "session.json"]);
    assert!(out.audio_done());
    assert!(!out.all_done(), "promised video still to come");
    out.set_allow_video(true);
    assert_eq!(drain(&mut out).len(), 3);
    assert!(out.all_done());
}

#[test]
fn video_json_still_being_written_is_not_sent() {
    let tmp = tempfile::tempdir().unwrap();
    video_take(
        tmp.path(),
        br#"{"state":"recording","segments":[{"file":"video-01-000.mov"}]}"#,
    );
    let mut out = Outbox::new(tmp.path().to_path_buf());
    out.set_finished();
    out.set_allow_video(true);
    let order = drain(&mut out);
    assert!(!order.contains(&"video.json".to_string()), "{order:?}");
    assert!(!out.all_done());
    assert!(!order.iter().any(|f| f.ends_with(".mov")), "{order:?}");
    fs::write(tmp.path().join("video.json"), VIDEO_DONE).unwrap();
    assert_eq!(
        drain(&mut out),
        ["video-01-000.mov", "video-01-001.mov", "video.json"]
    );
    assert!(out.all_done());
}

#[test]
fn promised_video_without_video_json_is_not_done() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("track-01-a.wav"), wav_bytes(3000)).unwrap();
    fs::write(tmp.path().join("session.json"), br#"{"video":true}"#).unwrap();
    let mut out = Outbox::new(tmp.path().to_path_buf());
    out.set_finished();
    out.set_allow_video(true);
    drain(&mut out);
    assert!(out.audio_done() && !out.all_done());
}

#[test]
fn progress_counts_audio_and_video_apart() {
    let tmp = tempfile::tempdir().unwrap();
    video_take(tmp.path(), VIDEO_DONE);
    let out = Outbox::new(tmp.path().to_path_buf());
    assert_eq!(out.progress(), (0, 3000 - HEADER_ZONE));
    assert_eq!(out.video_progress(), (0, 9000 + VIDEO_DONE.len() as u64));
}

#[test]
fn inbox_is_audio_complete_before_the_promised_video() {
    let tmp = tempfile::tempdir().unwrap();
    let mut inbox = Inbox::new(tmp.path().to_path_buf(), 0, plenty);
    let json = br#"{"video":true,"tracks":[{"file_name":"track-01-a.wav"}]}"#.to_vec();
    deliver(&mut inbox, "track-01-a.wav", &wav_bytes(1000));
    deliver(&mut inbox, "session.json", &json);
    assert!(inbox.audio_complete() && !inbox.complete());
    deliver(&mut inbox, "video-01-000.mov", &wav_bytes(700));
    deliver(&mut inbox, "video.json", VIDEO_DONE);
    assert!(!inbox.complete(), "segment 001 missing");
    deliver(&mut inbox, "video-01-001.mov", &wav_bytes(700));
    assert!(inbox.complete());
}

#[test]
fn promised_video_with_no_segments_completes() {
    let tmp = tempfile::tempdir().unwrap();
    let mut inbox = Inbox::new(tmp.path().to_path_buf(), 0, plenty);
    let json = br#"{"video":true,"tracks":[{"file_name":"track-01-a.wav"}]}"#.to_vec();
    deliver(&mut inbox, "track-01-a.wav", &wav_bytes(1000));
    deliver(&mut inbox, "session.json", &json);
    deliver(
        &mut inbox,
        "video.json",
        r#"{"state":"stopped","reason":"Kamera açılamadı","segments":[]}"#.as_bytes(),
    );
    assert!(inbox.complete());
}

#[test]
fn video_segments_have_no_header_zone_and_a_bigger_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let mut inbox = Inbox::new(tmp.path().to_path_buf(), 0, plenty);
    assert_eq!(inbox.write("video-01-000.mov", 0, b"abc").unwrap(), 3);
    assert!(inbox.write("video-01-000.mov", 3, b"x").is_ok());
    assert!(matches!(
        inbox
            .write("video-01-001.mov", 0, &[])
            .and_then(|_| inbox.finish("video-01-001.mov", &[], 9 << 30, [0; 32])),
        Err(Refusal::TooLarge)
    ));
}

#[test]
fn video_is_held_while_the_guest_decides_about_a_withdrawal() {
    let tmp = tempfile::tempdir().unwrap();
    video_take(
        tmp.path(),
        br#"{"state":"withdrawing","segments":[{"file":"video-01-000.mov"},{"file":"video-01-001.mov"}]}"#,
    );
    let mut out = Outbox::new(tmp.path().to_path_buf());
    out.set_finished();
    out.set_allow_video(true);
    assert_eq!(drain(&mut out), ["track-01-a.wav", "session.json"]);
    // Sil: the segments are deleted and the manifest says so.
    fs::remove_file(tmp.path().join("video-01-000.mov")).unwrap();
    fs::remove_file(tmp.path().join("video-01-001.mov")).unwrap();
    fs::write(
        tmp.path().join("video.json"),
        br#"{"state":"withdrawn","segments":[],"deleted_segments":2}"#,
    )
    .unwrap();
    assert_eq!(drain(&mut out), ["video.json"]);
    assert!(out.all_done());
}

#[test]
fn only_segments_the_final_manifest_lists_are_sent() {
    let tmp = tempfile::tempdir().unwrap();
    video_take(
        tmp.path(),
        br#"{"state":"finished","segments":[{"file":"video-01-001.mov"}]}"#,
    );
    let mut out = Outbox::new(tmp.path().to_path_buf());
    out.set_finished();
    out.set_allow_video(true);
    assert_eq!(
        drain(&mut out),
        [
            "track-01-a.wav",
            "session.json",
            "video-01-001.mov",
            "video.json"
        ]
    );
}
