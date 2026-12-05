# Podcasto Merge and Delivery Package (v1) — Design

Date: 2026-12-05 · Status: approved by the user's instruction "sırayla hepsini yap, soru sorma"
and "bu döngüyü devam ettir ve appi tamamla". Decisions not quoted from the user or from
`claudedocs/ux-tasarim.html` are Claude's calls.

## Intent

Fourth roadmap project. After a take, the host has its own tracks and, under `konuklar/`,
every guest's verified files (project 3). Each Mac recorded with its own audio clock, so
the files neither start together nor run at exactly the same speed: two audio interfaces
can differ by tens of ppm, which is over 100 ms per hour. Merge puts every track on the
host's timeline and writes a delivery package an editor can drop into a DAW.

UX doc pipeline (Birleştirme hattı) and what v1 does with each step:

| Step | v1 |
|---|---|
| Manifest check | yes: host + every guest folder; missing or unfinished guests are listed |
| Hash check | done by transfer (project 3) before a file gets its name |
| Coarse alignment (clock pings + t0) | yes, from clock-offset samples logged during the take |
| Fine alignment (cross-correlation vs live copy) | **not in v1** (see Non-goals) |
| Drift correction (ppm, resampling) | yes |
| Event log as markers only | yes: host markers to a label file; audio is never cut |
| Gap filling | gaps stay silent and are listed (no live copy exists yet) |
| Delivery package | equal-length tracks from t0, naming rule, mixdown at an adjustable LUFS / true-peak target |

## Goals

- **Timing data recorded during the take** (recorder):
  - Every recording logs timing anchors: (track frame, capture time in monotonic host ns)
    about once a second. The time is the clock at callback entry minus how long ago cpal
    says the buffer's first frame was captured (`now_abs − timestamp.capture`, both on
    `mach_absolute_time`), so it lands on the same sleep-inclusive clock the room's
    pings use (`recorder::clock::now_ns`). Anchors travel from the callback through a
    lock-free ring like the gaps (no allocation, no lock). A straight-line fit gives the
    device's real rate against the Mac's clock.
  - Counts are bounded so `session.json` stays far below the 1 MiB transfer limit: at most
    600 anchors (when full, every other one is dropped and the interval doubles) and 300
    clock samples.
  - A guest recording also logs clock samples: (local ns, offset ns, rtt ns) whenever the
    room's offset estimate changes, so the offset's slope between the two Macs is known.
  - Both go in `session.json` (new fields, `#[serde(default)]`: old sessions still load).
- **Alignment math:** guest frame → guest ns (anchor fit) → host ns (offset fit) → host
  frame (host anchor fit). The result is `host_frame = offset + ratio × guest_frame`.
  Report: start offset in ms, drift in ppm, confidence:
  - Every aligned guest also gets `uncertainty_ms` = half the best RTT + the largest anchor
    fit residual. Device input latency that CoreAudio does not report is not in it; the
    report says so.
  - `yüksek`: ≥ 3 clock samples and uncertainty ≤ 10 ms.
  - `orta`: any clock data that misses one of those.
  - `düşük`: no clock data (guest never connected while recording): placed by wall clock
    (`started_at_unix_ms`), flagged for a manual check.
- **Resampling:** windowed-sinc interpolation (polyphase table, 32 taps). A track whose
  ratio is exactly 1 and offset a whole frame is copied sample-exact (all host tracks).
- **Delivery package** in `<session>/teslim/`:
  - One mono 48 kHz / 24-bit WAV per track, all exactly as long as the host take,
    starting at the host's first frame. Names: `NN <Kişi>.wav` (host tracks use their
    label, guest tracks the guest's name; a guest with several tracks gets ` 2`, ` 3`).
  - `karisim.wav`: sum of all tracks, gain set to the loudness target (default −16 LUFS
    integrated, −1 dBTP true peak; gain is the lower of the two limits, no limiter).
  - `isaretler.txt`: host markers in Audacity label format (start, end, label; seconds).
  - `birlestirme.json`: per source offset, drift, confidence, gaps (in package time),
    missing guests, loudness achieved.
  - Re-running replaces `teslim/` (written to `teslim.part/`, then renamed).
- **Entry points:** CLI `podcasto merge <KLASÖR> [--lufs -16] [--true-peak -1]`; FFI
  `podcasto_merge(config_json) -> json`; Studio: after a stop, **Birleştir** next to the
  summary; while guest files are still arriving it warns (names the guests) but the
  host can merge anyway, so a guest who never returns does not block the session; the
  result lists each guest as "Deniz +41 ms · drift 0,8 ppm · yüksek güven" with
  "Teslim klasörünü göster".

## Non-goals

- Cross-correlation fine alignment. It needs a signal both sides hear. Guests wear
  headphones, and the host does not record a live copy of guests yet. The clock path
  is accurate to about half the RTT asymmetry (a few ms on LAN/VPN), stated in the
  report. Live copy + correlation can come later.
- Live-copy fallback for a guest whose files never arrive ("Canlı kopyayla tamamla").
- FCPXML / Premiere / Resolve XML: comes with video (project 5), where the editor needs
  clips and angles; for audio, equal-length WAVs from t0 import into any DAW.
- Same-room bleed reduction, video.

## Anti-goals

- Changing or deleting any original recording. Merge only reads them.
- Silent misalignment: a guest without clock data is never reported as aligned with
  confidence; the report says how it was placed.
- Tracks of unequal length in the package.

## Approaches considered

1. **New `crates/merge` crate, clock-based alignment, own resampler and BS.1770 meter
   via `ebur128` (chosen).** Pure Rust, testable with synthetic files, no new system
   dependency.
2. **AVFoundation in Swift (AVAudioConverter for resampling, AVAudioMix).** Fewer lines
   for resampling, but the math and the package would live in UI code, hard to test and
   unavailable to the CLI.
3. **External tools (sox/ffmpeg).** Not installed on users' Macs; violates the
   self-contained app.

## Left to the builder

Anchor interval, filter design details within the tap budget, report field names,
exact layout of the result panel.
