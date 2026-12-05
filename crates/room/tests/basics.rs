//! Protocol framing, invite links and the clock estimator.

use room::clock::OffsetEstimator;
use room::invite::{Invite, InviteError};
use room::proto::{self, ControlMsg, MAX_FRAME};

#[tokio::test]
async fn frame_round_trip() {
    let msg = ControlMsg::Hello {
        room_id: "r1".into(),
        token: "secret".into(),
        participant_id: Some(3),
        resume: Some("abc".into()),
        name: "Çağrı".into(),
    };
    let mut buf = Vec::new();
    proto::write_frame(&mut buf, &msg).await.unwrap();
    let back = proto::read_frame(&mut buf.as_slice()).await.unwrap();
    assert_eq!(back, msg);
}

#[tokio::test]
async fn oversize_frame_is_rejected() {
    let mut buf = ((MAX_FRAME + 1) as u32).to_be_bytes().to_vec();
    buf.extend(vec![b' '; 16]);
    assert!(proto::read_frame(&mut buf.as_slice()).await.is_err());
}

#[tokio::test]
async fn garbage_frame_is_an_error() {
    let mut buf = 3u32.to_be_bytes().to_vec();
    buf.extend(b"{x}");
    assert!(proto::read_frame(&mut buf.as_slice()).await.is_err());
}

#[test]
fn datagram_round_trip() {
    let d = proto::encode_datagram(7, 42, b"opus");
    assert_eq!(proto::decode_datagram(&d), Some((7, 42, &b"opus"[..])));
    assert_eq!(proto::decode_datagram(&d[..7]), None);
}

fn sample_invite() -> Invite {
    Invite {
        addrs: vec!["192.168.1.20:4433".into(), "[fd7a::1]:4433".into()],
        room_id: "abc123".into(),
        token: "tok-en_9".into(),
        fingerprint: [0xab; 32],
        title: "Bölüm 42: Konuk & Sohbet".into(),
    }
}

#[test]
fn invite_round_trip() {
    let invite = sample_invite();
    let link = invite.to_link();
    assert!(link.starts_with("podcasto://join?"), "{link}");
    assert!(!link.contains(' '), "{link}");
    assert_eq!(Invite::parse(&link).unwrap(), invite);
}

#[test]
fn invite_parse_errors() {
    let link = sample_invite().to_link();
    assert!(matches!(
        Invite::parse("https://x/join?r=1"),
        Err(InviteError::NotAnInvite)
    ));
    let no_token = link.replace("&k=tok-en_9", "");
    assert!(
        matches!(Invite::parse(&no_token), Err(InviteError::Missing("k"))),
        "{no_token}"
    );
    let bad_fp = link.replace(&"ab".repeat(32), "zz");
    assert!(matches!(
        Invite::parse(&bad_fp),
        Err(InviteError::BadFingerprint)
    ));
    let no_addr = Invite {
        addrs: vec![],
        ..sample_invite()
    }
    .to_link();
    assert!(
        matches!(Invite::parse(&no_addr), Err(InviteError::Missing("a"))),
        "{no_addr}"
    );
}

#[test]
fn clock_picks_lowest_rtt_sample() {
    let mut est = OffsetEstimator::default();
    assert!(est.estimate().is_none());
    est.add(0, 5_000, 9_000);
    est.add(0, 1_000, 200);
    let o = est.estimate().unwrap();
    assert_eq!(o.offset_ns, 900);
    assert_eq!(o.rtt_ns, 200);
}
