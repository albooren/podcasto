# Podcasto Studio App (v1, local recording) — Design

Date: 2026-12-05 · Status: approved by the user's instruction "sırayla hepsini yap, soru sorma"
(do all parts in order, no questions). Every decision below not quoted from the user is
Claude's call.

## Intent

The user expects Podcasto to look and behave like a real Mac app, as their other app
LeaveMyMacAlone does: an icon in the DMG, drag to Applications, a window when opened.
The window is the first version of the "Host stüdyosu" screen in
`claudedocs/ux-tasarim.html`. Today only the local multi-track recorder exists (Rust,
`crates/recorder`), so v1 of the studio records local inputs; later projects (remote
guests, transfer, merge, video, multi-camera) add their parts of the studio screen.

## Goals

- `Podcasto.app`: SwiftUI window app with the Podcasto icon, distributed in a signed,
  notarized DMG with an Applications drop target, like LeaveMyMacAlone.
- Record a session from one input device, one WAV per channel, through the existing engine.
- Studio screen v1 (subset of the UX doc's host studio that real data supports):
  - header: episode title (editable), elapsed time, tally "Kayıtta · N kanal",
    Record button (click starts; **hold 1 s to stop**, as the UX doc specifies)
  - input device picker; one channel strip per input channel: editable label and a live
    level meter (peak, dBFS, with clip indication)
  - "Kayıt sağlığı" panel: disk time left, dropped frames, device glitches (xruns),
    gaps, state and the stop/failure reason
  - "İşaretler" (markers): ⌘M or a button adds a marker at the current time with an
    editable note; stored in `session.json`
  - after stop: summary and "Finder'da göster"
  - on launch: sessions left in state `recording` (crash) are listed with an "Onar"
    (repair) action
- Sessions are saved under `~/Music/Podcasto/` as `<yyyy-MM-dd HH.mm> <title>/`;
  the folder can be changed in Settings.
- The `podcasto` CLI keeps working and ships inside the app bundle.

## Non-goals (later projects)

Remote guests, talkback, solo/monitoring mix, video, cameras, transfer, merge, multiple
devices at once, jingles, waveform display, auto-update (Sparkle).

## Anti-goals

- The app must never report a recording as fine when it is not (silence watchdog, failed
  state and reasons are shown, never hidden).
- Stopping must not happen by accident (hold-to-stop).
- Red means only "recording" (UX doc rule); mute/amber and cut/teal are not used in v1.

## Approaches considered

1. **SwiftUI app + Rust core through a C ABI (chosen).** Native look and behaviour,
   same build style as LeaveMyMacAlone, and AVFoundation/VideoToolbox are natural in Swift
   for the later video project. Cost: an FFI layer and two toolchains.
2. Pure Rust GUI (egui/iced/Slint): one language, but non-native controls and weaker
   accessibility; video capture would still need Objective-C bindings.
3. Tauri (web view): fast UI iteration, but a web UI inside a pro audio app contradicts the
   native-only direction and adds a JS stack.

## Architecture

- `crates/recorder` gains: per-channel peak meters (real-time safe: one atomic per channel,
  max-hold until read), markers (`Marker { at_frame, label }` in the manifest), timeline
  position, disk free space.
- `crates/podcasto-ffi` (staticlib): small C API, JSON in/out for everything structured:
  `podcasto_devices`, `podcasto_start(config) -> handle`, `podcasto_status(handle)`,
  `podcasto_add_marker`, `podcasto_stop(handle) -> summary`, `podcasto_scan_sessions(root)`,
  `podcasto_repair(dir)`, `podcasto_string_free`. Errors come back as JSON `{"error": …}`.
  No panic crosses the boundary (`catch_unwind`).
- `apps/podcasto-mac`: SwiftPM package. `CPodcasto` C module (header + modulemap) links
  the static library; `PodcastoKit` library (FFI wrapper, models, view models — unit
  tested with XCTest); `Podcasto` executable (SwiftUI views). macOS 14+ (as LeaveMyMacAlone).
- The view model polls status every 50 ms while recording (meters, time, health).
- `scripts/bundle-app.sh` builds the universal Rust library and Swift app, assembles
  `Podcasto.app` (Info.plist with `NSMicrophoneUsageDescription`, `AppIcon.icns`, CLI at
  `Contents/Resources/bin/podcasto`), signs with hardened runtime + audio-input
  entitlement. `scripts/release.sh` builds the DMG from the app (Applications link,
  volume icon), notarizes, staples.

## Language

UI copy in Turkish (development language, as the UX doc and LeaveMyMacAlone).

## Left to the builder

Exact layout spacing, colours within the UX doc's rules, meter ballistics (peak hold
~1.5 s, fall ~20 dB/s), file split inside the Swift package.
