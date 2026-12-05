# Podcasto Remote Participation (v1) — Design

Date: 2026-12-05 · Status: approved by the user's instruction "sırayla hepsini yap, soru sorma"
and "bu döngüyü devam ettir ve appi tamamla". Decisions not quoted from the user or from
`claudedocs/ux-tasarim.html` are Claude's calls.

## Intent

Second roadmap project. A host records an episode with remote guests. Every guest joins
**only through the native Podcasto app** (product owner's decision). The UX doc's single
rule holds: **recording never depends on the network** — each device records itself
locally; the live connection is for talking and for running the session.

## Goals

- One app, two roles. The host's Mac runs the room; a guest opens an invite link
  (`podcasto://join?...`) or pastes it into "Davete katıl".
- **Invite:** the host creates a room, which shows a link to copy. The link carries the
  addresses to try, the room id, a secret token, the host certificate's SHA-256 fingerprint
  and the episode title.
- **Green room (guest):** name, input device with a live meter, a headphone reminder
  (echo), and the consent text: "Sesin bu cihazda kaydedilir ve oturum sonunda host'a
  gönderilir." The guest must tick it before connecting. Video consent arrives with the
  video project.
- **Admission:** the host sees "Beklemede: Deniz" with Kabul / Reddet buttons. Only admitted
  guests hear and are heard.
- **Live call:** two-way audio between everyone admitted. Echo cancellation is macOS voice
  processing. Audio is Opus, 48 kHz mono, 20 ms frames, about 48 kbit/s, carried in
  unreliable QUIC datagrams. The host relays each participant's packets to the others
  (selective forwarding; no mixing on the host). Each receiver keeps a per-sender jitter
  buffer of 60 ms and mixes for playback.
- **Recording:** when the host starts recording, every admitted guest starts a local
  recording with the existing engine. It goes in the guest's own sessions folder, named
  `<date time> <title> (konuk)`. Stop ends them all. Guests report their recording state
  once a second (elapsed, dropped, failure), and the host shows a badge per guest.
- **Sync data:** host and guest measure their clock offset with ping/pong over the control
  stream (best of the lowest-RTT samples). The guest's `session.json` gets a `remote`
  section: room id, participant id, the host's recording start in host time, and the clock
  offset with its RTT. The merge project uses these.
- **Host controls:**
  - Sustur: the host can mute a guest's live audio but cannot unmute them. The guest sees
    that they are muted and can unmute themselves.
  - Çıkar: removes the guest. The guest keeps their files.
  - A marker added by the host is also stored in the guest's session.
- **Disconnects never end a recording.** A guest who loses the connection keeps recording
  and reconnects automatically with the same token (backoff up to 10 s). The host shows
  "Bağlantı koptu · son sinyal hh:mm:ss". If the host stops while a guest is offline, the
  guest stops when they reconnect, or when they stop it themselves.

## Non-goals (later projects or later versions)

- A signalling/relay server and NAT traversal.
  - v1 connects the guest straight to the host's UDP port: on the same network, over a VPN
    such as Tailscale, or through a forwarded port.
  - The host can edit the address that goes in the link.
  - A hosted signalling + TURN service needs infrastructure the user has not set up;
    documented as the main limit.
- Video, cameras, talkback, solo, test connection, consent receipts, encryption at rest,
  file transfer (project 3), merge (project 4).

## Anti-goals

- A network problem stops or corrupts a local recording.
- A guest is heard, or recorded on the host's request, before the host admits them and the
  guest has consented.
- Anyone who has the link but not the token, or who talks to a different server than the
  pinned certificate, gets in.

## Approaches considered

1. **Rust QUIC (quinn) for the network, Swift for live audio (chosen).**
   - quinn with a per-room self-signed certificate (rcgen) pinned by fingerprint in the
     invite.
   - AVAudioEngine voice processing (echo cancellation) and AVAudioConverter Opus. Both are
     built into macOS; verified on this Mac: 20 ms frames of about 115 bytes at 48 kbit/s,
     decoded back.
   - Opus C sources would need cmake, which is not installed.
2. **Everything in Swift with Network.framework QUIC.** One language for the network.
   However, TLS with a self-signed identity needs keychain round-trips. Tests are harder.
   The recorder and the later merge stay in Rust anyway.
3. **WebRTC (libwebrtc).** Has NAT traversal built in, but it is a very large C++
   dependency, and it still needs a signalling server.

## Architecture

- **`crates/room`** (Rust, tokio + quinn):
  - `proto`: control messages as length-prefixed JSON on one bidirectional stream; datagram
    framing.
  - `invite`: link encode/parse.
  - `clock`: offset estimator.
  - `host`: `RoomHost` endpoint, admission, relay, commands.
  - `guest`: `RoomGuest` connection, reconnect.
  - Public APIs are synchronous: commands go in, events come out through `poll_events()`.
    The FFI and Swift never see async code.
- **Guest recording glue** in `crates/podcasto-ffi`: on `StartRecording`, start a `Recorder`
  with `RecordConfig.remote`; on stop or removal, stop it.
- **FFI:** room handles. Events are JSON; audio is passed as raw bytes:
  - `podcasto_room_send_audio(h, seq, bytes, len)`
  - `podcasto_room_recv_audio(h, buf, cap, &sender, &seq) -> len`
- **Swift `PodcastoKit`:**
  - `LiveAudio`: engine, voice processing, Opus encoder/decoder, `JitterBuffer`, mixer.
  - `RoomModel` (host side) and `JoinModel` (guest side), both behind protocols for tests.
- **UI:**
  - Host studio gains a "Konuklar" panel: invite link, participants with state, badges and
    controls.
  - Guest flow: green room → waiting → call screen (own recording state, mute, leave).
- `Info.plist` registers the URL scheme `podcasto`.

## Left to the builder

Reconnect backoff steps, exact layout, the guest call screen copy within the UX doc's tone,
and port selection: an OS-assigned port, with a fixed port possible in Settings.
