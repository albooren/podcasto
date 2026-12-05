# Podcasto Transfer (v1) — Design

Date: 2026-12-05 · Status: approved by the user's instruction "sırayla hepsini yap, soru sorma"
and "bu döngüyü devam ettir ve appi tamamla". Decisions not quoted from the user or from
`claudedocs/ux-tasarim.html` are Claude's calls.

## Intent

Third roadmap project. Each guest records locally (project 2); this project moves those
files to the host **while the take runs**, so at "Stop" the host has, or soon has, every
guest's tracks. The roadmap line is "Yerel kayıtlar oturum sırasında parça parça host'a
yüklenir (QUIC)". The consent text already promises "oturum sonunda host'a gönderilir";
uploading during the take and finishing after it satisfies both.

## Goals

- **Upload during the take.** The guest sends its track files in chunks over the existing
  room connection while recording. The host writes them into its own session folder:
  `<host session>/konuklar/<NN> <guest name>/track-…wav`, plus the guest's `session.json`
  verbatim (the merge project needs its `remote` block).
- **Byte-identical result.** After the guest's take ends, the guest sends the final header
  bytes, the final length and the SHA-256 of each file. The host writes the header, trims to
  the length, checks the hash, and only then renames `.part` to the final name. A hash
  mismatch restarts that file from byte 0.
- **Resumable.** The host is the source of truth for how much of each file it has. After a
  reconnect the guest asks and continues from there. Nothing is resent or corrupted.
- **Visible state.**
  - Host, per guest: "Aktarım %NN", then "Teslim alındı ✓" (only after the hash check),
    or "Aktarım eksik".
  - Guest: "Host'a gönderiliyor %NN", then "Host'a gönderildi ✓".
  - Ayrıl (guest), Odayı kapat (host) and quitting warn while a transfer is pending.
- **Live audio first.** During a take the upload is paced to about 2× real time of the
  guest's track data. After the guest's take ends it goes as fast as the connection allows.

## Non-goals

- Resuming after the guest app restarts or after the room closes. The guest's files stay
  on the guest's Mac (the README says how to send them by hand).
- Uploading when the guest comes back under a new participant id.
- Video (project 5), merge (project 4), compression (WAV as recorded).

## Anti-goals

- An upload stops, blocks or slows a local recording, on either Mac.
- A guest writes outside its own folder on the host, writes for a take the host did not
  start, or fills the host's disk so that the host's own take fails.
- The host shows "Teslim alındı" for a file that is not byte-identical.

## Trust and limits (host side)

- The sender is the connection's participant, never a field in the message; only
  admitted guests may upload.
- Only session ids the host started (kept in a session id → folder map, so a late upload
  for take A still lands after take B starts).
- File names come from a fixed pattern (`track-NN-<slug>.wav`, `session.json`); the
  destination folder is derived by the host.
- At most 64 files per guest per take; each file at most 4 GiB + 1 MiB; `session.json` at
  most 1 MiB.
- Uploads pause (refused, retried later by the guest) while free space on the host's
  session disk is below a reserve (2 GiB; settable for tests).

## Approaches considered

1. **QUIC unidirectional streams on the room connection (chosen).** One connection, same
   pinned TLS, flow control per stream, no extra port. quinn streams share congestion
   control with the Opus datagrams; pacing during the take keeps the live call usable.
2. **A second QUIC connection just for files.** Isolates congestion state, but doubles
   handshakes and reconnect logic for little gain on the same path.
3. **Upload after the session only.** Simplest, but the host waits for hours of audio
   after "Stop", and a guest who closes the app early leaves nothing.

## Wire format (left to the builder within this shape)

- Guest → host, one unidirectional stream per chunk: a length-prefixed JSON header
  (`session_id`, `file`, `offset`, `len`) followed by `len` bytes; at most 1 MiB per chunk.
- Guest → host on the control stream: `TransferQuery{session_id}`, and
  `TransferFinish{session_id, file, header, length, sha256}` when a file is final.
- Host → guest on the control stream: `TransferState{session_id, files:[{file, received,
  done}]}` (reply to a query, and at most once a second while receiving) and
  `TransferRefused{session_id, file, reason}`.
- The first 128 bytes of each WAV (the header zone, rewritten by the recorder at every
  checkpoint) are only sent in `TransferFinish`; everything after them is append-only
  until the recorder's final trim, which the final length covers.

## Left to the builder

Chunk size, ack cadence, pacing algorithm, folder naming details, exact copy.
