# Podcasto Remote Participation v1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Guests join a host's session from the Podcasto app, talk live, and record locally on the host's command.

**Architecture:** A `crates/room` Rust crate (tokio + quinn) runs the host endpoint and guest connection behind synchronous command/event APIs; the FFI adds room handles and guest-recording glue; Swift adds live audio (AVAudioEngine voice processing + AVAudioConverter Opus + jitter buffer) and the host/guest UI.

**Tech Stack:** Rust (quinn 0.11, rustls 0.23 ring, rcgen 0.13, tokio, sha2), Swift 6 / SwiftUI / AVFoundation, XCTest.

**Spec:** `docs/superpowers/specs/2026-12-05-remote-join-design.md`

## Global Constraints

- Recording never depends on the network: no network error may stop or block a local `Recorder`.
- A guest is relayed (heard) only after the host admits them; the token is required; the guest pins the host certificate by SHA-256 fingerprint.
- Opus 48 kHz mono, 20 ms (960 frames) per datagram; datagram ≤ 1200 bytes.
- `session.json` stays backward compatible (new `remote` field `#[serde(default)]`).
- MSRV 1.89, clippy `-D warnings`, fmt; Swift builds warning-free; no TODOs/stubs; UI copy Turkish.
- Commits `<type>: <description>` + `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. A guest that disconnects while recording keeps recording and reconnects; the host shows it offline, then back.
2. Wrong token, or a host whose certificate does not match the pinned fingerprint → refused with a clear error, nothing relayed.
3. A waiting (not admitted) or muted guest's datagrams are never forwarded.
4. Host stops while a guest is offline → that guest stops on reconnect.
5. Malformed control frames or oversized datagrams from a guest must not crash or stall the host.

---

### Task 1: Protocol, invite link, clock offset (`crates/room`)

**Files:** Create `crates/room/{Cargo.toml,src/lib.rs,src/proto.rs,src/invite.rs,src/clock.rs}`; workspace member.

**Produces:**
- `proto::ControlMsg` (serde, `#[serde(tag = "t", rename_all = "snake_case")]`):
  Hello{room_id, token, participant_id: Option<u32>, name}, Welcome{participant_id, state}, Rejected{reason},
  Admitted, Removed, Mute, Unmuted, Participants{list: Vec<ParticipantInfo>}, StartRecording{session_id, title, host_start_ns},
  StopRecording{session_id}, Marker{label}, RecordingStatus{session_id, elapsed_frames, dropped_frames, failure: Option<String>, state},
  Ping{id, t0}, Pong{id, t0, t1}, SetMuted{muted}.
- `proto::write_frame(&mut impl AsyncWrite, &ControlMsg)`, `proto::read_frame(&mut impl AsyncRead) -> Result<ControlMsg>`: u32 BE length + JSON, max 64 KiB (bigger → error).
- `proto::encode_datagram(sender: u32, seq: u32, payload: &[u8]) -> Bytes`, `decode_datagram(&[u8]) -> Option<(u32, u32, &[u8])>`; `MAX_AUDIO_PAYLOAD = 1000`.
- `invite::Invite { addrs: Vec<String>, room_id, token, fingerprint: [u8;32], title }`, `to_link() -> String` (`podcasto://join?a=<addr>&a=…&r=&k=&f=<hex>&t=<pct-encoded>`), `Invite::parse(&str) -> Result<Invite, InviteError>`.
- `clock::OffsetEstimator { add(t0_local, t1_remote, t2_local), estimate() -> Option<Offset{offset_ns: i64, rtt_ns: u64}> }` — keeps the last 32 samples, returns the one with the lowest RTT; offset = t1 − (t0 + t2)/2.

- [ ] Tests: frame round trip; oversize frame rejected; datagram round trip and short input → None; invite round trip with Turkish title and two addrs; parse rejects missing token / bad fingerprint / wrong scheme; clock picks min-RTT sample (`(0,1000,200)` & `(0,5000,9000)` → offset 900, rtt 200).
- [ ] Commit `feat: room protocol, invite links and clock offset`.

### Task 2: Host and guest networking

**Files:** `crates/room/src/{host.rs,guest.rs,tls.rs}`; `crates/room/tests/room.rs`

**Produces:**
- `tls::RoomCert::generate() -> RoomCert { fingerprint: [u8;32], … }`; server config; client config pinning a fingerprint (custom `ServerCertVerifier`).
- `host::RoomHost::start(HostConfig { bind: SocketAddr, title }) -> Result<RoomHost>`; `invite(addrs) -> Invite`; `local_addr()`; `admit(pid)`, `reject(pid)`, `remove(pid)`, `mute(pid)`, `start_recording(session_id, host_start_ns)`, `stop_recording()`, `marker(label)`, `send_audio(seq, &[u8])`, `poll_events() -> Vec<HostEvent>`, `recv_audio() -> Option<(sender, seq, Vec<u8>)>`, `shutdown()`.
  `HostEvent`: GuestWaiting{pid,name}, GuestAdmitted{pid}, GuestLeft{pid}, GuestDisconnected{pid}, GuestReconnected{pid}, GuestStatus{pid, RecordingStatus fields}, GuestMuted{pid, muted}, Error{message}.
  Participant state per pid: waiting/admitted/disconnected/removed; `last_seen`.
- `guest::RoomGuest::connect(Invite, name) -> RoomGuest` (returns at once; connects in background, reconnecting with backoff 0.5,1,2,5,10 s); `send_audio`, `recv_audio`, `report_status(..)`, `set_muted(bool)`, `poll_events() -> Vec<GuestEvent>`, `clock_offset() -> Option<Offset>`, `leave()`.
  `GuestEvent`: Connected, Waiting, Admitted, Rejected{reason}, Removed, Muted, StartRecording{session_id,title,host_start_ns}, StopRecording{session_id}, Marker{label}, Disconnected{reason}, Participants{..}, Error{message}.
- Host keeps `recording: Option<session_id>`; a reconnecting admitted guest receives `StartRecording` (if still recording) or `StopRecording{last}` (if it stopped meanwhile).

- [ ] Tests (127.0.0.1, port 0): `guest_waits_until_admitted_then_audio_flows`; `waiting_and_muted_guests_are_not_relayed`; `wrong_token_is_rejected`; `wrong_fingerprint_fails_to_connect`; `two_guests_hear_each_other_and_host`; `start_stop_recording_reach_guests_and_status_reaches_host`; `guest_reconnects_and_learns_recording_stopped`; `garbage_frame_disconnects_only_that_guest`; `clock_offset_is_measured`.
- [ ] Commit `feat: host room and guest connection over QUIC`.

### Task 3: Guest recording glue + manifest `remote`

**Files:** `crates/recorder/src/{manifest.rs,engine.rs}`, `crates/podcasto-ffi/src/{room.rs}`

**Produces:** `manifest::RemoteInfo { room_id, participant_id, host_start_ns: u64, clock_offset_ns: Option<i64>, clock_rtt_ns: Option<u64> }`, `SessionManifest.remote: Option<RemoteInfo>`, `RecordConfig.remote`. `Recorder::set_remote_clock(offset, rtt)` updates it at checkpoints (offset improves over time).
FFI: `podcasto_room_host_start(config_json, out) -> *mut PodcastoRoomHost`, `podcasto_room_host_command(h, cmd_json) -> json`, `podcasto_room_host_events(h) -> json`, `podcasto_room_guest_join(config_json, out) -> *mut PodcastoRoomGuest` (config: link, name, sessions_root, device, synthetic, allow_silence), `podcasto_room_guest_command`, `podcasto_room_guest_events` (also includes `recording` status of the local recorder), `podcasto_room_{host,guest}_send_audio(h, seq, ptr, len)`, `podcasto_room_{host,guest}_recv_audio(h, buf, cap, *sender, *seq) -> i32` (−1 none), `podcasto_room_{host,guest}_close(h)`, `podcasto_invite_parse(link) -> json`.
The guest handle starts/stops its `Recorder` itself on Start/Stop/Removed, reports status every second, keeps recording on disconnect.

- [ ] Tests (`crates/podcasto-ffi/tests/room_ffi.rs`): full flow host+guest via FFI with synthetic guest source: join → admit → start → guest folder exists with `(konuk)` and manifest `remote.room_id` → status event reaches host → stop → guest manifest finished; guest removed mid-recording → guest recording finished, files kept.
- [ ] Commit `feat: guest recording driven by the host room`.

### Task 4: Swift live audio

**Files:** `apps/podcasto-mac/Sources/PodcastoKit/{OpusCodec.swift,JitterBuffer.swift,LiveAudio.swift,Room.swift}`; tests.

**Produces:** `OpusEncoder.encode(_ samples: [Float]) -> Data?` (960 in), `OpusDecoder.decode(_ packet: Data?) -> [Float]` (nil → 960 zeros / PLC); `JitterBuffer(target: 3)`: `push(seq, payload)`, `pop() -> Data??` (outer nil = still buffering, inner nil = lost), drops late/duplicate, resets after 50 consecutive misses; `mix([[Float]]) -> [Float]` clamped ±1; `LiveAudio` (AVAudioEngine, voice processing on input, 48 kHz mono tap → 20 ms frames → encoder → `send` closure; output via `AVAudioSourceNode` pulling the mix of per-sender decoders); `RoomTransport` protocol (`sendAudio`, `recvAudio`) implemented by FFI room handles.

- [ ] Tests: Opus round trip keeps a 440 Hz tone's energy (RMS within 30 %); JitterBuffer ordering, loss, late drop, buffering; mix clamps.
- [ ] Commit `feat: live call audio with echo cancellation and Opus`.

### Task 5: Host and guest UI

**Files:** `PodcastoKit/{RoomModel.swift,JoinModel.swift}`, `Podcasto/{GuestsPanel.swift,JoinView.swift,…}`, `PodcastoApp.swift` (URL scheme, "Davete katıl" window), `Resources/Info.plist` (`CFBundleURLTypes` podcasto).

- RoomModel (host): open room, invite link (editable address), participants with state/badges, admit/reject/remove/mute, forwards Start/Stop/Marker from StudioModel, polls events at 20 Hz, runs LiveAudio while the room is open.
- JoinModel (guest): parse link, green room (name, device, meter via LiveAudio input, consent checkbox, headphone reminder), connect, phases waiting → inCall(recording state) → ended; mute toggle (cannot be unmuted by host); leave.
- [ ] Tests with fakes: admit flow; host start recording forwards to room; guest consent required before join; host mute shows muted and self-unmute; removed → ended with files kept message; link parse error shown.
- [ ] Commit `feat: guests panel and join flow`.

### Task 6: Bundle, README, end-to-end check

- Info.plist URL scheme; README sections (Uzak katılım, limits: no NAT traversal); bundle; launch two app instances? (not possible for one bundle id) → end-to-end verified via the Rust FFI integration test and a real localhost CLI-free check.
- [ ] Commit `docs: remote participation`.
