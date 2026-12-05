//! Host and guests over real QUIC on 127.0.0.1.

use std::thread;
use std::time::{Duration, Instant};

use room::guest::{GuestEvent, RoomGuest, StatusReport};
use room::host::{HostConfig, HostEvent, RoomHost};
use room::invite::Invite;
use room::proto::{ControlMsg, read_frame, write_frame};

const WAIT: Duration = Duration::from_secs(8);

fn host() -> RoomHost {
    RoomHost::start(HostConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        title: "Bölüm 7".into(),
        min_free_bytes: 0,
    })
    .unwrap()
}

fn invite(h: &RoomHost) -> Invite {
    h.invite(vec![h.local_addr().to_string()])
}

/// Polls `poll` until an item matches, keeping everything seen in `seen`.
fn wait_for<E: Clone + std::fmt::Debug>(
    seen: &mut Vec<E>,
    mut poll: impl FnMut() -> Vec<E>,
    pred: impl Fn(&E) -> bool,
) -> E {
    let deadline = Instant::now() + WAIT;
    loop {
        seen.extend(poll());
        if let Some(e) = seen.iter().find(|e| pred(e)) {
            return e.clone();
        }
        assert!(Instant::now() < deadline, "timed out; seen: {seen:?}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn wait_audio(mut recv: impl FnMut() -> Option<(u32, u32, Vec<u8>)>) -> (u32, u32, Vec<u8>) {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(a) = recv() {
            return a;
        }
        assert!(Instant::now() < deadline, "no audio arrived");
        thread::sleep(Duration::from_millis(5));
    }
}

fn no_audio(mut recv: impl FnMut() -> Option<(u32, u32, Vec<u8>)>) {
    thread::sleep(Duration::from_millis(300));
    assert_eq!(recv(), None);
}

/// Connects a guest and admits it; returns its participant id.
fn admitted_guest(
    h: &RoomHost,
    hs: &mut Vec<HostEvent>,
    name: &str,
) -> (RoomGuest, Vec<GuestEvent>, u32) {
    let g = RoomGuest::connect(invite(h), name.into());
    let mut gs = Vec::new();
    let pid = match wait_for(
        hs,
        || h.poll_events(),
        |e| matches!(e, HostEvent::GuestWaiting { name: n, .. } if n == name),
    ) {
        HostEvent::GuestWaiting { participant_id, .. } => participant_id,
        _ => unreachable!(),
    };
    h.admit(pid);
    wait_for(
        &mut gs,
        || g.poll_events(),
        |e| matches!(e, GuestEvent::Admitted),
    );
    (g, gs, pid)
}

#[test]
fn guest_waits_until_admitted_then_audio_flows() {
    let h = host();
    let mut hs = Vec::new();
    let g = RoomGuest::connect(invite(&h), "Deniz".into());
    let mut gs = Vec::new();
    let pid = match wait_for(
        &mut hs,
        || h.poll_events(),
        |e| matches!(e, HostEvent::GuestWaiting { .. }),
    ) {
        HostEvent::GuestWaiting {
            participant_id,
            name,
        } => {
            assert_eq!(name, "Deniz");
            participant_id
        }
        _ => unreachable!(),
    };
    wait_for(
        &mut gs,
        || g.poll_events(),
        |e| matches!(e, GuestEvent::Waiting),
    );
    g.send_audio(1, b"early");
    no_audio(|| h.recv_audio());

    h.admit(pid);
    wait_for(
        &mut gs,
        || g.poll_events(),
        |e| matches!(e, GuestEvent::Admitted),
    );
    g.send_audio(2, b"hi");
    assert_eq!(wait_audio(|| h.recv_audio()), (pid, 2, b"hi".to_vec()));
    h.send_audio(5, b"yo");
    assert_eq!(wait_audio(|| g.recv_audio()), (0, 5, b"yo".to_vec()));
}

#[test]
fn muted_guest_is_not_heard_until_it_unmutes_itself() {
    let h = host();
    let mut hs = Vec::new();
    let (g, mut gs, pid) = admitted_guest(&h, &mut hs, "Ece");
    h.mute(pid);
    wait_for(
        &mut gs,
        || g.poll_events(),
        |e| matches!(e, GuestEvent::Muted),
    );
    assert!(g.is_muted());
    g.send_audio(1, b"x");
    no_audio(|| h.recv_audio());
    g.set_muted(false);
    wait_for(
        &mut hs,
        || h.poll_events(),
        |e| matches!(e, HostEvent::GuestMuted { muted: false, .. }),
    );
    g.send_audio(2, b"y");
    assert_eq!(wait_audio(|| h.recv_audio()).1, 2);
}

#[test]
fn wrong_token_is_rejected() {
    let h = host();
    let mut bad = invite(&h);
    bad.token = "guess".into();
    let g = RoomGuest::connect(bad, "Mert".into());
    let mut gs = Vec::new();
    wait_for(
        &mut gs,
        || g.poll_events(),
        |e| matches!(e, GuestEvent::Rejected { .. }),
    );
    thread::sleep(Duration::from_millis(200));
    assert!(
        h.poll_events()
            .iter()
            .all(|e| !matches!(e, HostEvent::GuestWaiting { .. }))
    );
}

#[test]
fn wrong_fingerprint_fails_to_connect() {
    let h = host();
    let mut bad = invite(&h);
    bad.fingerprint = [7; 32];
    let g = RoomGuest::connect(bad, "Mert".into());
    let mut gs = Vec::new();
    let e = wait_for(
        &mut gs,
        || g.poll_events(),
        |e| matches!(e, GuestEvent::Rejected { .. }),
    );
    let GuestEvent::Rejected { reason } = e else {
        unreachable!()
    };
    assert!(reason.contains("sertifika"), "{reason}");
    thread::sleep(Duration::from_millis(200));
    assert!(h.poll_events().is_empty());
}

#[test]
fn two_guests_hear_each_other_and_host() {
    let h = host();
    let mut hs = Vec::new();
    let (g1, _, p1) = admitted_guest(&h, &mut hs, "Bir");
    let (g2, _, p2) = admitted_guest(&h, &mut hs, "İki");
    g1.send_audio(10, b"from1");
    assert_eq!(wait_audio(|| g2.recv_audio()), (p1, 10, b"from1".to_vec()));
    g2.send_audio(20, b"from2");
    assert_eq!(wait_audio(|| g1.recv_audio()), (p2, 20, b"from2".to_vec()));
    h.send_audio(30, b"host");
    assert_eq!(wait_audio(|| g1.recv_audio()).0, 0);
    assert_eq!(wait_audio(|| g2.recv_audio()).0, 0);
}

#[test]
fn start_stop_recording_reach_guests_and_status_reaches_host() {
    let h = host();
    let mut hs = Vec::new();
    let (g, mut gs, pid) = admitted_guest(&h, &mut hs, "Leyla");
    h.start_recording("s1", 123, None);
    let e = wait_for(
        &mut gs,
        || g.poll_events(),
        |e| matches!(e, GuestEvent::StartRecording { .. }),
    );
    assert_eq!(
        e,
        GuestEvent::StartRecording {
            session_id: "s1".into(),
            title: "Bölüm 7".into(),
            host_start_ns: 123,
            video_max: None,
        }
    );
    h.marker("Güzel an");
    wait_for(
        &mut gs,
        || g.poll_events(),
        |e| matches!(e, GuestEvent::Marker { label } if label == "Güzel an"),
    );
    g.report_status(StatusReport {
        session_id: "s1".into(),
        elapsed_frames: 48_000,
        dropped_frames: 0,
        failure: None,
        state: "recording".into(),
        video: None,
    });
    wait_for(
        &mut hs,
        || h.poll_events(),
        |e| matches!(e, HostEvent::GuestStatus { participant_id, elapsed_frames: 48_000, .. } if *participant_id == pid),
    );
    h.stop_recording();
    wait_for(
        &mut gs,
        || g.poll_events(),
        |e| matches!(e, GuestEvent::StopRecording { session_id } if session_id == "s1"),
    );
}

#[test]
fn guest_reconnects_and_learns_recording_stopped() {
    let h = host();
    let mut hs = Vec::new();
    let (g, mut gs, pid) = admitted_guest(&h, &mut hs, "Kaan");
    h.start_recording("s9", 1, None);
    wait_for(
        &mut gs,
        || g.poll_events(),
        |e| matches!(e, GuestEvent::StartRecording { .. }),
    );
    gs.clear();
    hs.clear();
    g.drop_connection();
    wait_for(
        &mut hs,
        || h.poll_events(),
        |e| matches!(e, HostEvent::GuestDisconnected { participant_id } if *participant_id == pid),
    );
    h.stop_recording();
    wait_for(
        &mut hs,
        || h.poll_events(),
        |e| matches!(e, HostEvent::GuestReconnected { participant_id } if *participant_id == pid),
    );
    wait_for(
        &mut gs,
        || g.poll_events(),
        |e| matches!(e, GuestEvent::StopRecording { session_id } if session_id == "s9"),
    );
    // Still admitted after reconnecting.
    g.send_audio(3, b"back");
    assert_eq!(wait_audio(|| h.recv_audio()), (pid, 3, b"back".to_vec()));
}

#[test]
fn garbage_frame_disconnects_only_that_client() {
    let h = host();
    let mut hs = Vec::new();
    let (g, _, pid) = admitted_guest(&h, &mut hs, "Selin");
    let inv = invite(&h);
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let (cfg, _) = room::tls::pinned_client_config(inv.fingerprint).unwrap();
        let ep = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
        let conn = ep
            .connect_with(cfg, h.local_addr(), room::tls::SERVER_NAME)
            .unwrap()
            .await
            .unwrap();
        let (mut send, _recv) = conn.open_bi().await.unwrap();
        send.write_all(&3u32.to_be_bytes()).await.unwrap();
        send.write_all(b"{x}").await.unwrap();
        let reason = tokio::time::timeout(Duration::from_secs(5), conn.closed()).await;
        assert!(reason.is_ok(), "host kept a client that sent garbage");
    });
    g.send_audio(4, b"still");
    assert_eq!(wait_audio(|| h.recv_audio()), (pid, 4, b"still".to_vec()));
}

#[test]
fn removed_guest_gets_removed_event_and_is_not_relayed() {
    let h = host();
    let mut hs = Vec::new();
    let (g, mut gs, pid) = admitted_guest(&h, &mut hs, "Ozan");
    h.remove(pid);
    wait_for(
        &mut gs,
        || g.poll_events(),
        |e| matches!(e, GuestEvent::Removed),
    );
    wait_for(
        &mut hs,
        || h.poll_events(),
        |e| matches!(e, HostEvent::GuestLeft { participant_id } if *participant_id == pid),
    );
    g.send_audio(1, b"gone");
    no_audio(|| h.recv_audio());
    assert!(h.participants().is_empty());
}

#[test]
fn clock_offset_is_measured() {
    let h = host();
    let mut hs = Vec::new();
    let (g, _, _) = admitted_guest(&h, &mut hs, "Saat");
    let deadline = Instant::now() + WAIT;
    let offset = loop {
        if let Some(o) = g.clock_offset() {
            break o;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(20));
    };
    // Same machine, same clock: the offset is within the round trip.
    assert!(offset.rtt_ns < 50_000_000, "{offset:?}");
    assert!(
        offset.offset_ns.unsigned_abs() <= offset.rtt_ns,
        "{offset:?}"
    );
}

/// A raw QUIC client that speaks the control protocol by hand.
async fn raw_client(h: &RoomHost) -> (quinn::Connection, quinn::SendStream, quinn::RecvStream) {
    let inv = invite(h);
    let (cfg, _) = room::tls::pinned_client_config(inv.fingerprint).unwrap();
    let ep = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
    let conn = ep
        .connect_with(cfg, h.local_addr(), room::tls::SERVER_NAME)
        .unwrap()
        .await
        .unwrap();
    let (send, recv) = conn.open_bi().await.unwrap();
    (conn, send, recv)
}

fn hello(
    h: &RoomHost,
    participant_id: Option<u32>,
    resume: Option<String>,
    name: &str,
) -> ControlMsg {
    let inv = invite(h);
    ControlMsg::Hello {
        room_id: inv.room_id,
        token: inv.token,
        participant_id,
        resume,
        name: name.into(),
    }
}

#[test]
fn invite_holder_cannot_take_over_an_admitted_guest() {
    let h = host();
    let mut hs = Vec::new();
    let (g, _gs, pid) = admitted_guest(&h, &mut hs, "Deniz");
    hs.clear();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let welcome = rt.block_on(async {
        let (_conn, mut send, mut recv) = raw_client(&h).await;
        write_frame(&mut send, &hello(&h, Some(pid), None, "Mallory"))
            .await
            .unwrap();
        let first = read_frame(&mut recv).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        first
    });
    let ControlMsg::Welcome {
        participant_id,
        state,
        ..
    } = welcome
    else {
        panic!("expected welcome, got {welcome:?}")
    };
    assert_ne!(participant_id, pid);
    assert_eq!(state, "waiting");
    wait_for(
        &mut hs,
        || h.poll_events(),
        |e| matches!(e, HostEvent::GuestWaiting { name, .. } if name == "Mallory"),
    );
    assert!(
        !hs.iter()
            .any(|e| matches!(e, HostEvent::GuestReconnected { .. })),
        "{hs:?}"
    );
    // The real guest is untouched.
    g.send_audio(1, b"me");
    assert_eq!(wait_audio(|| h.recv_audio()), (pid, 1, b"me".to_vec()));
}

#[test]
fn flooding_pings_without_reading_closes_only_that_connection() {
    let h = host();
    let mut hs = Vec::new();
    let (g, _gs, pid) = admitted_guest(&h, &mut hs, "Selin");
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let (conn, mut send, _recv) = raw_client(&h).await;
        write_frame(&mut send, &hello(&h, None, None, "Flood"))
            .await
            .unwrap();
        let flood = async {
            for id in 0u64..2_000_000 {
                if write_frame(&mut send, &ControlMsg::Ping { id, t0: 0 })
                    .await
                    .is_err()
                {
                    return;
                }
            }
        };
        let closed = tokio::time::timeout(Duration::from_secs(30), async {
            tokio::join!(flood, conn.closed());
        })
        .await;
        assert!(
            closed.is_ok(),
            "host kept buffering for a client that never reads"
        );
    });
    g.send_audio(2, b"ok");
    assert_eq!(wait_audio(|| h.recv_audio()), (pid, 2, b"ok".to_vec()));
}

#[test]
fn admitted_guest_meeting_another_certificate_keeps_trying() {
    let h1 = host();
    let addr = h1.local_addr();
    let mut hs = Vec::new();
    let (g, mut gs, _) = admitted_guest(&h1, &mut hs, "Ece");
    drop(h1);
    wait_for(
        &mut gs,
        || g.poll_events(),
        |e| matches!(e, GuestEvent::Disconnected { .. }),
    );
    gs.clear();
    let mut h2 = None;
    for _ in 0..50 {
        if let Ok(h) = RoomHost::start(HostConfig {
            bind: addr,
            title: "başka".into(),
            min_free_bytes: 0,
        }) {
            h2 = Some(h);
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _h2 = h2.expect("could not rebind the port");
    wait_for(
        &mut gs,
        || g.poll_events(),
        |e| matches!(e, GuestEvent::Disconnected { reason } if reason.contains("sertifika")),
    );
    thread::sleep(Duration::from_millis(500));
    gs.extend(g.poll_events());
    assert!(
        !gs.iter().any(|e| matches!(e, GuestEvent::Rejected { .. })),
        "{gs:?}"
    );
}

#[test]
fn video_cap_reaches_guests_and_their_video_state_reaches_host() {
    let h = host();
    let mut hs = Vec::new();
    let (g, mut gs, pid) = admitted_guest(&h, &mut hs, "Mert");
    h.set_video_max(Some("1080p".into()));
    h.start_recording("s1", 5, None);
    wait_for(
        &mut gs,
        || g.poll_events(),
        |e| matches!(e, GuestEvent::StartRecording { video_max: Some(v), .. } if v == "1080p"),
    );
    g.report_status(StatusReport {
        session_id: "s1".into(),
        elapsed_frames: 48_000,
        dropped_frames: 0,
        failure: None,
        state: "recording".into(),
        video: Some("kaydediyor 1080p".into()),
    });
    wait_for(
        &mut hs,
        || h.poll_events(),
        |e| matches!(e, HostEvent::GuestStatus { participant_id, video: Some(v), .. } if *participant_id == pid && v == "kaydediyor 1080p"),
    );
}
