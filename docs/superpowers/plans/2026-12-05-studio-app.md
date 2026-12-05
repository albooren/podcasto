# Podcasto Studio App v1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A signed SwiftUI `Podcasto.app` whose studio window records local inputs through the existing Rust engine, with live meters, health, markers and crash recovery.

**Architecture:** The Rust recorder gains meters, markers, a status snapshot, disk space and a session scan; a `podcasto-ffi` staticlib exposes them as a JSON-over-C API; a SwiftPM package (`CPodcasto` module, `PodcastoKit` logic library, `Podcasto` app) builds the UI; `scripts/bundle-app.sh` assembles and signs the bundle and `scripts/release.sh` makes the notarized DMG.

**Tech Stack:** Rust 1.89+ (cpal, rtrb, hound, serde_json, libc), Swift 6 / SwiftUI, macOS 14+, XCTest, codesign/notarytool.

**Spec:** `docs/superpowers/specs/2026-12-05-studio-app-design.md`

## Global Constraints

- Recording format unchanged: 48 000 Hz, 24-bit, one mono WAV per channel; `session.json` stays backward compatible (new fields `#[serde(default)]`).
- The audio callback stays real-time safe: no allocation, lock or I/O in `CaptureSink::push_interleaved`.
- No Rust panic crosses the FFI boundary; every exported function wraps its body in `catch_unwind` and reports `{"error": "<message>"}`.
- Every string returned by the FFI is freed with `podcasto_string_free`; Swift never frees it any other way.
- macOS deployment target for the app: 14.0. Bundle id `com.alperenkisi.podcasto`; the CLI keeps its own identifier `com.alperenkisi.podcasto.cli`.
- UI copy in Turkish. Red only for "recording"; stop requires holding the button 1 s.
- `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, `swift build`, `swift test` must pass; MSRV 1.89 still builds.
- No TODOs, no stubs. Commits: `<type>: <description>` + `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. Meter reads racing the audio thread: a level must never be lost or reported above the true peak; reading resets the hold.
2. Status polled after the writer stopped on its own (failure, size limit): it must report not running with the reason, and `stop` must still return the summary.
3. FFI misuse: null or invalid UTF-8 pointers, a handle used after `podcasto_stop` (Swift must make that impossible; Rust treats null as an error).
4. Session folder names from titles with `/`, `:` or only spaces must still give a valid unique folder.
5. Hold-to-stop: releasing before 1 s must not stop; a failed session that stopped itself must leave the UI in the summary state, not "recording".

---

### Task 1: Live meters and status snapshot in the recorder

**Files:** Modify `crates/recorder/src/sink.rs`, `crates/recorder/src/engine.rs`; Test: same files' test modules, `crates/recorder/tests/pipeline.rs`

**Interfaces — Produces:**
- `SinkStats::take_peaks(&self) -> Vec<f32>` — per-channel max |sample| since last call, resets to 0. Stored as `Vec<AtomicU32>` of f32 bits (non-negative f32 order equals u32 order, so `fetch_max` is exact and lock-free); sized by `capture_channel`.
- `pub struct RecorderStatus { pub running: bool, pub timeline_frames: u64, pub frames_written: u64, pub dropped_frames: u64, pub xruns: u64, pub gaps: usize, pub levels: Vec<f32>, pub failure: Option<String> }` (Serialize).
- `Recorder::status(&self) -> RecorderStatus`; `Recorder::channels(&self) -> u16`; `Recorder::dir(&self) -> &Path`. The writer publishes `frames_written` and the gap count through atomics in a shared struct.

- [ ] Step 1: tests — `sink::tests::peaks_track_max_abs_per_channel_and_reset` (push `[0.5,-0.25,-0.75,0.1]` on 2 ch → `[0.75,0.25]`, second call `[0.0,0.0]`); `pipeline::status_reports_levels_and_progress` (synthetic 2 ch, after 300 ms: `running`, `timeline_frames >= 9_600`, levels `[≈0.5, ≈0.5]` within 0.01); `pipeline::status_after_self_stop_is_not_running` (`max_frames: 4_801` → `!running`, `frames_written == 4_801`, failure `None`).
- [ ] Step 2: run, expect compile failure.
- [ ] Step 3: implement.
- [ ] Step 4: `cargo test -p recorder` passes.
- [ ] Step 5: commit `feat: live channel meters and status snapshot`.

### Task 2: Markers

**Files:** Modify `crates/recorder/src/manifest.rs`, `engine.rs`; Test: `tests/pipeline.rs`

**Interfaces — Produces:**
- `#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)] pub struct Marker { pub at_frame: u64, pub label: String }`; `SessionManifest.markers: Vec<Marker>` (`#[serde(default)]`).
- `Recorder::add_marker(&self, label: &str) -> Marker` (at the current `timeline_frames`); `Recorder::set_marker_label(&self, index: usize, label: &str) -> Result<(), RecorderError>` (`RecorderError::NoSuchMarker(usize)`). Markers live in an `Arc<Mutex<Vec<Marker>>>` read by the writer at each checkpoint and at finalize (never touched by the audio thread).

- [ ] Step 1: tests — `markers_are_saved_with_position` (synthetic, marker after ~200 ms, label edited to "Güzel an"; final manifest has one marker, label "Güzel an", `0 < at_frame <= frames_written`); `markers_reach_checkpoint` (flush 100 ms, after 300 ms `SessionManifest::read` mid-recording shows the marker); `set_marker_label_rejects_unknown_index`.
- [ ] Step 2–5: red, implement, green, commit `feat: session markers`.

### Task 3: Disk space and session scan

**Files:** Create `crates/recorder/src/sessions.rs`, `crates/recorder/src/disk.rs`; Modify `lib.rs`, `Cargo.toml` (`libc = "0.2"`)

**Interfaces — Produces:**
- `disk::free_bytes(path: &Path) -> Result<u64, RecorderError>` (statvfs on the nearest existing ancestor).
- `disk::seconds_left(free_bytes: u64, channels: u16) -> u64` (`free / (channels * 3 * 48_000)`, channels 0 → 0).
- `sessions::scan(root: &Path) -> Result<Vec<SessionInfo>, RecorderError>`; `#[derive(Serialize)] pub struct SessionInfo { pub dir: PathBuf, pub title: String, pub state: SessionState, pub frames_written: u64, pub started_at_unix_ms: u64 }` — immediate subdirectories with a readable `session.json`, newest first; unreadable ones skipped. Missing root → empty list.
- `sessions::folder_name(title: &str, started: (i32,u32,u32,u32,u32)) -> String` → `"2026-12-05 18.30 <title>"`; `/` and `:` become `-`, whitespace trimmed and collapsed, empty title → `"Kayıt"`.
- `sessions::unique_dir(root: &Path, name: &str) -> PathBuf` (appends ` 2`, ` 3`… while the path exists).

- [ ] Step 1: tests — `seconds_left_math` (`seconds_left(288_000, 2) == 1`, `0` channels → 0); `free_bytes_of_temp_dir_is_positive`; `free_bytes_uses_existing_ancestor` (non-existent child path works); `scan_lists_sessions_newest_first_and_skips_junk`; `scan_missing_root_is_empty`; `folder_name_sanitizes` (`("Bölüm 1/2: Giriş", …)` → `"2026-12-05 18.30 Bölüm 1-2- Giriş"`, `"   "` → `"… Kayıt"`); `unique_dir_appends_counter`.
- [ ] Step 2–5: red, implement, green, commit `feat: disk space and session discovery`.

### Task 4: FFI crate

**Files:** Create `crates/podcasto-ffi/{Cargo.toml,src/lib.rs,include/podcasto.h}`; Modify workspace `Cargo.toml`

**Interfaces — Produces (C ABI; all `*mut c_char` results are JSON, freed by `podcasto_string_free`):**
- `podcasto_devices() -> *mut c_char` → `{"devices":[{name,is_default,max_channels,sample_rates,unavailable}]}` or `{"error"}`.
- `podcasto_start(config_json: *const c_char, out_json: *mut *mut c_char) -> *mut PodcastoRecorder` — config `{"out_dir", "device": null|name, "synthetic": null|N, "labels": [], "allow_silence": bool}`; on success returns a handle and writes `{"dir","channels","device"}`, on failure returns null and writes `{"error"}`.
- `podcasto_status(h) -> *mut c_char` → `RecorderStatus` JSON plus `"disk_free_bytes"`.
- `podcasto_add_marker(h, label) -> *mut c_char` → `{"index","at_frame","label"}`; `podcasto_set_marker_label(h, index: usize, label) -> *mut c_char` → `{}` or `{"error"}`.
- `podcasto_stop(h) -> *mut c_char` → `SessionSummary` JSON (derive Serialize) or `{"error"}`; consumes and frees the handle.
- `podcasto_scan_sessions(root) -> *mut c_char` → `{"sessions":[SessionInfo]}`; `podcasto_repair(dir) -> *mut c_char` → `{"tracks":[{file,header_frames,recovered_frames,changed}], "state"}` using the same repair + align + manifest logic as the CLI (move that logic from `apps/podcasto-cli/src/main.rs` into `recorder::repair::repair_session(dir) -> Result<SessionRepair, RecorderError>` and make the CLI call it).
- `podcasto_string_free(s)`.
- `crate-type = ["staticlib", "rlib"]` (rlib for tests). Header written by hand, matching exactly.

- [ ] Step 1: tests in `crates/podcasto-ffi/tests/ffi.rs` calling the extern functions through Rust: `start_status_marker_stop_roundtrip` (synthetic 2 ch, status has 2 levels, marker index 0, stop summary state `finished`, manifest has the marker); `start_reports_error_json` (non-empty out dir → null handle, `error` contains "not empty"); `null_pointers_are_errors_not_crashes`; `devices_returns_json`; `repair_session_via_ffi` (SIGKILL-free variant: append bytes to a finished track, set state recording, repair → state `failed`, frames aligned). Existing CLI repair tests must still pass after the move.
- [ ] Step 2–5: red, implement, green (`cargo test`), commit `feat: C API for the studio app`.

### Task 5: Swift package — PodcastoKit

**Files:** Create `apps/podcasto-mac/Package.swift`, `Sources/CPodcasto/include/{podcasto.h,module.modulemap}` (checked-in copy of the crate header; a test keeps them equal), `Sources/PodcastoKit/*.swift`, `Tests/PodcastoKitTests/*.swift`, `scripts/build-ffi.sh` (static lib for the host arch, or universal with `--universal`, into `target/podcasto-ffi/`).

**Interfaces — Produces (Swift):**
- `struct DeviceInfo: Codable, Identifiable`, `RecorderStatus`, `SessionSummary`, `SessionInfo`, `MarkerInfo`, `RepairResult` (Codable, snake_case keys).
- `final class Engine` (FFI wrapper): `static func devices() throws -> [DeviceInfo]`, `static func start(_ config: StartConfig) throws -> RecordingHandle`, `static func scanSessions(root: URL) throws -> [SessionInfo]`, `static func repair(dir: URL) throws -> RepairResult`. `final class RecordingHandle`: `status() throws -> RecorderStatus`, `addMarker(_:) throws -> MarkerInfo`, `setMarkerLabel(index:label:) throws`, `stop() throws -> SessionSummary` (after stop every call throws `EngineError.stopped`; `deinit` stops a still-running handle).
- `struct MeterBallistics` — `mutating func update(peak: Float, dt: Double) -> (level: Float, hold: Float, clipped: Bool)` in dBFS, floor −60, fall 20 dB/s, hold 1.5 s, clip at ≥ −0.1 dBFS latched 2 s.
- `func formatElapsed(frames: UInt64) -> String` → `"00:42:17"`; `func formatDuration(seconds: UInt64) -> String` → `"3 sa 10 dk"` / `"12 dk"`.
- `struct HoldToStop` — `press(at:)`, `release(at:) -> Bool` (true only if held ≥ 1.0 s), `progress(at:) -> Double`.
- `@MainActor final class StudioModel: ObservableObject` — phases `.idle`, `.recording`, `.finished(SessionSummary)`, `.failed(String)`; `title`, `devices`, `selectedDevice`, `labels`, `markers`, `levels: [MeterReading]`, `health`; `start()`, `tick(now:)` (polls status, updates meters; when the engine stopped itself calls `stop()` and moves to `.finished`/`.failed`), `stop()`, `addMarker()`, `sessionsRoot` (UserDefaults `sessionsRoot`, default `~/Music/Podcasto`). Uses an injectable `EngineAPI` protocol so tests run against a fake and against the real FFI with `synthetic`.

- [ ] Step 1: tests — `MeterBallisticsTests` (0.5 peak → ≈ −6.02 dB; falls 20 dB after 1 s of silence; hold stays 1.5 s; clip latch), `FormattingTests`, `HoldToStopTests` (0.9 s → false, 1.0 s → true), `StudioModelTests` with a fake engine (start → recording; self-stopped failed status → `.failed(reason)`; marker appended; folder from title uses Rust `folder_name` rule via FFI? no — `StudioModel` asks the engine for the dir), `EngineIntegrationTests` (real FFI, synthetic 1 ch, 300 ms, stop → `finished`, file exists), `HeaderSyncTests` (checked-in header equals crate header).
- [ ] Step 2: `scripts/build-ffi.sh && swift test` red.
- [ ] Step 3: implement. Session dir naming goes through a new FFI call `podcasto_session_dir(root, title) -> {"dir"}` wrapping `sessions::unique_dir(root, &folder_name(title, now))` (add to Task 4's header and crate in this task with its own Rust test `session_dir_is_unique_and_sanitized`).
- [ ] Step 4: green.
- [ ] Step 5: commit `feat: PodcastoKit Swift layer over the recorder`.

### Task 6: Studio UI

**Files:** Create `apps/podcasto-mac/Sources/Podcasto/{PodcastoApp.swift, StudioView.swift, ChannelStrip.swift, HealthPanel.swift, MarkersPanel.swift, RecoveryBanner.swift, SettingsView.swift, Theme.swift}`

Layout (from the UX doc's host studio, local subset):

```
┌ Bölüm 42 · <title, editable> ───────── 00:42:17 ── ● Kayıtta · 2 kanal ── [ ■ Durdurmak için basılı tut ] [İşaret ⌘M] ┐
│ Giriş: [MOTIV Mix Virtual ▾]                                                                                         │
│ ┌ Kanal 1  [Sen        ]  ▕████████████▌     ▏ −12 dB ┐   ┌ Kayıt sağlığı ───────────────┐                        │
│ └ Kanal 2  [Çağrı      ]  ▕██████▌           ▏ −24 dB ┘   │ Disk 3 sa 10 dk · Kayıp 0     │                        │
│                                                            │ Kesinti 0 · Boşluk 0          │                        │
│ (recovery banner when crashed sessions exist: "1 kayıt yarım kaldı [Onar]")                └───────────────────────────┘ │
│ İşaretler: 00:12:04 Güzel an · 00:31:40 Kes: telefon çaldı                                                          │
└──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────┘
```

- Idle: Record button "Kaydı başlat" (red dot); device picker and labels editable. Recording: picker and labels locked, button becomes hold-to-stop with a progress ring. Finished: summary card (duration, tracks, dropped) + "Finder'da göster" + "Yeni kayıt". Failed: reason in the health panel and summary, never a success look.
- ⌘M adds a marker (menu command), ⌘, opens Settings (sessions folder picker via `NSOpenPanel`).
- A 20 Hz `TimelineView`/timer drives `tick`.
- [ ] Step 1: the view layer has no logic of its own (all in `StudioModel`); verify with `swift build` and by launching the built app (`open` the bundle from Task 7 in its verification step).
- [ ] Step 2: commit `feat: studio window`.

### Task 7: App bundle, signing, DMG, README

**Files:** Create `apps/podcasto-mac/Resources/Info.plist`, `packaging/podcasto-app.entitlements` (audio-input), `scripts/bundle-app.sh`; Modify `scripts/release.sh`, `apps/podcasto-cli/build.rs` (CLI id `com.alperenkisi.podcasto.cli`), `README.md`, `.gitignore` (`*.app`)

- `bundle-app.sh`: `build-ffi.sh --universal`, `swift build -c release --arch arm64 --arch x86_64`, universal CLI via cargo + lipo, assemble `dist/Podcasto.app` (`Contents/MacOS/Podcasto`, `Contents/Resources/AppIcon.icns`, `Contents/Resources/bin/podcasto`, `Info.plist` with version from Cargo), sign inside-out with `SIGN_IDENTITY` (default ad-hoc `-`), hardened runtime, entitlements; `codesign --verify --deep --strict`.
- `release.sh`: uses `bundle-app.sh` with Developer ID + timestamp, DMG with `Podcasto.app`, `Applications` symlink, volume icon; notarize, staple app and DMG, `spctl --assess --type execute` on the app must say accepted.
- README: install by dragging Podcasto.app; CLI path `/Applications/Podcasto.app/Contents/Resources/bin/podcasto`; studio screenshot not included (none taken).
- [ ] Step 1: test — `cli.rs::binary_embeds_info_plist_with_microphone_usage` updated to the new CLI id (red first).
- [ ] Step 2: run `scripts/bundle-app.sh`; expect `codesign --verify` OK, `plutil -lint` OK, `lipo -archs` shows both arches for app and CLI; launch with `open dist/Podcasto.app`, confirm the process runs for 3 s (`pgrep -x Podcasto`), then quit it.
- [ ] Step 3: commit `feat: Podcasto.app bundle and app release`.
