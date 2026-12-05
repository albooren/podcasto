# Podcasto Video Recording (v1) — Design

Date: 2026-12-05 · Status: approved by the user's instruction "sırayla hepsini yap, soru sorma"
and "bu döngüyü devam ettir ve appi tamamla". Decisions not quoted from the user or from
`claudedocs/ux-tasarim.html` are Claude's calls.

## Intent

Fifth roadmap project: "Video (4K/1080p, ses ve görüntü için ayrı onay)". The UX doc's rule
holds for picture as for sound: every Mac records its own camera locally at full quality;
the network never carries the recording. Picture is a separate decision of each person
("Görüntü kararı konuğundur"), and "ses önce gelir": the audio version of the episode can
be prepared before any video arrives.

## Goals

- **Local camera recording** on the host and on each guest who agrees, with the audio take
  (starts and stops with it). Quality preset: `4K` (3840×2160, ~30 Mbit/s, ~13.5 GB/h),
  `1080p` (1920×1080, ~10 Mbit/s, ~4.5 GB/h) or `Kapalı`. The host sets the session's
  highest quality (sent with StartRecording); a guest may pick a lower one (UX doc). If
  the camera cannot do the preset, the best format below it is used and shown. HEVC when
  the Mac has a hardware encoder, otherwise H.264; frame duration locked to 30 fps when
  offered, else the camera's nearest rate (recorded in `video.json`).
- **Video never endangers audio:** camera loss, encoder failure or low disk stop the video
  only, with a visible reason; the audio take continues. The studio's disk-time estimate
  counts the video bitrate.
- **Segments:** video is written as 5-minute `.mov` files, `video-01-000.mov`,
  `video-01-001.mov`, … Each segment is written under a hidden name and renamed when
  complete, so it is never seen (or uploaded) half-written, a crash loses at most the
  current segment, and each segment is re-anchored to the clock (no long-run drift).
- **Timing:** `video.json` beside `session.json`: camera, size, fps, codec, state
  (`recording|finished|stopped` + reason), and per segment the capture time of its first
  and last frame on the sleep-inclusive host clock (the clock the audio anchors and room
  pings use; the sample buffer PTS is on the host-time clock (`mach_absolute_time`) and is
  converted by "now_continuous − (now_absolute − pts)"), frame count and dropped frames.
  When video was promised, `video.json` is always written, with zero segments and the
  reason if the camera never started.
- **Separate consent (guest):** the green room has a second checkbox, off by default:
  "Görüntüm de bu cihazda kaydedilsin ve host'a gönderilsin." Without it the camera is not
  opened at all (no preview either). The host cannot turn it on. The guest's
  `session.json` records `video: true|false` so the host knows whether to wait for video.
- **Withdrawing consent mid-take (UX doc):** the call screen has "Görüntü kaydını
  durdur". The current segment closes at once; the guest is asked whether to keep or
  delete the video recorded so far in this take ("Sakla" / "Sil"). Deleted segments are
  removed from the guest's Mac and never uploaded; `video.json` records the withdrawal
  time. The host sees "Mert görüntü kaydını kapattı (00:23:10)".
- **Transfer, audio first:** audio tracks upload during the take (as today; the pace is
  computed from audio bytes only). Video uploads only while **no** take is recording on
  that guest's Mac, so a backlog never competes with a live call. Order: audio tracks →
  `session.json` → video segments → `video.json` last. The host reports `audio_done`
  ("Ses teslim alındı · görüntü geliyor") once the audio part is verified, and `done`
  when the video the manifest promised is verified too. `audio_done` counts as delivered
  for the merge panel's audio warning; pending video is shown separately. Limits: up to
  512 files per guest per take, 8 GiB per segment. Video can take hours on a home uplink;
  the leave/quit dialog says how much is left, and an interrupted video upload does not
  resume after the app closes (as for audio today).
- **Merge:** each video segment is placed by mapping its first-frame time onto that
  person's own audio timeline (their anchor fit), then applying the audio's placement —
  lip sync depends on one Mac only, and the wall-clock fallback needs no second path. The package gains `proje.fcpxml` (Final Cut Pro / DaVinci Resolve): one timeline
  with every aligned WAV from `teslim/` and every video segment as a clip on its own lane
  per person, referencing the original `.mov` files in place (no copy of tens of GB). The
  report lists video per person with offset and confidence.
- **Host UI:** Settings: camera and quality. Studio: a camera preview tile and "Görüntü
  kaydediliyor · 1080p". Guests panel: each guest's video state from their status reports
  ("görüntü: kaydediyor 1080p" / "görüntü kaydı yok").
- **Guest UI:** camera picker with preview in the green room, the consent box, and the
  video state on the call screen.

## Non-goals

- **Live video in the call.** The call stays audio-only in v1 (live video needs a
  real-time encoder/decoder pipeline and doubles the network design). Guests see their own
  preview; the host sees their recording state, not their picture.
- Program video, automatic switching, multiple cameras per Mac (project 6), Premiere XML
  (FCP7 xmeml), video in `karisim`, transcoding or copying the video.

## Anti-goals

- Recording a guest's picture without that guest's explicit, separate consent.
- Video upload competing with the live call during the take.
- A half-written video file presented as complete.

## Approaches considered

1. **AVFoundation in Swift (AVCaptureSession → AVAssetWriter), segment files, timing in
   `video.json`; transfer and merge in Rust (chosen).** Native encoders, no new
   dependency; the Rust side only moves files and does math.
2. **Rust capture via a camera crate (nokhwa) + ffmpeg encoding.** Needs ffmpeg/libav,
   which is not installed and is large; no hardware HEVC without extra work.
3. **One long file with fragmented MP4.** Fewer files, but AVAssetWriter rewrites headers
   at finish (not append-only), so live upload and crash safety get harder; segments avoid
   both.

## Verification limits (stated to the user)

No automated test opens the camera or asks for access (it would prompt or hang). The
segment writer is driven with synthetic pixel buffers (rotation, rename, `video.json`,
timing); the capture session itself is untested by automation. Neither Final Cut Pro nor
DaVinci Resolve is installed here, so `proje.fcpxml` is checked structurally (rational
times on the frame grid, percent-encoded URLs) but never imported.

## Left to the builder

Segment length tuning within 1–10 min, preview layout, FCPXML version (≥ 1.9), exact
status strings.
