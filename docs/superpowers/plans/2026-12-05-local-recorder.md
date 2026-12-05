# Local Multi-Track Recorder Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A headless `podcasto` CLI that records every channel of a macOS input device to its own crash-safe 48 kHz / 24-bit mono WAV, with a session manifest, and can repair files after a hard kill.

**Architecture:** A `recorder` library crate holds the pipeline: audio source (cpal or a synthetic test tone) → lock-free ring buffer (rtrb) written from the real-time callback → writer thread that deinterleaves, converts f32→24-bit, writes one WAV per channel, flushes headers every second and keeps a JSON manifest current. A thin `podcasto` binary crate exposes `devices`, `record` and `repair`. This is the shared local recording engine of the design (host and guest both run it); network, video and UI come later.

**Tech Stack:** Rust 1.100 (edition 2024), cpal 0.18.2, hound 3.5.1, rtrb 0.4.1, mach2 0.8, serde 1 + serde_json 1, thiserror 2, clap 4.6 (derive), ctrlc, anyhow (CLI only), tempfile (dev).

**Spec:** `claudedocs/ux-tasarim.html` (published as "Podcasto UX Tasarımı"): principles "kayıt asla ağa bağlı değildir", "ses önce gelir", edge cases in categories Cihaz / Depolama / Senkron / Yaşam döngüsü.

## Global Constraints

- Session format is fixed: 48 000 Hz, 24-bit signed integer PCM, one mono WAV per input channel.
- If the device does not support 48 000 Hz input, fail before recording with: `device "<name>" does not support 48000 Hz input (supported: <list>)`. No resampling in this plan.
- The audio callback never allocates, locks, logs or does file I/O.
- Dropped frames are counted and reported (manifest + CLI summary), never silent.
- Timestamps come only from the monotonic clock (`mach_continuous_time`), never wall clock, except `started_at_unix_ms` which is informational.
- A file killed with SIGKILL loses at most the data written after the last header flush (flush interval 1 s), and `podcasto repair` recovers even that.
- An output directory that already exists and is non-empty is refused; nothing is overwritten.
- Paths may contain spaces (the project path does); every test uses a temp dir whose name contains a space.
- No TODOs, stubs or placeholder implementations; `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` must pass at each commit.
- Commit messages: `<type>: <description>`; end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. Device cannot do 48 kHz (Bluetooth HFP mic at 16/24 kHz) → clear error before any file is created. Test in Task 6 (`check_rate_supported`).
2. Source fails mid-recording (USB mic unplugged → cpal error callback) → recording stops, files are finalized, manifest records `stop_reason`. Test in Task 5 (`source_error_finalizes_files`).
3. Output directory exists and is non-empty → refused, existing files untouched. Test in Task 5 (`refuses_non_empty_output_dir`).
4. Writer falls behind (slow disk) → ring overruns are counted in frames, not samples, and recording continues. Test in Task 2 (`overrun_counts_whole_frames`).
5. `--labels` count differs from channel count → error naming both counts. Test in Task 7 (`labels_count_mismatch_is_error`).

---

## File Structure

```
Cargo.toml                         workspace (members: crates/recorder, apps/podcasto-cli)
.gitignore                         target/
crates/recorder/
  Cargo.toml
  src/lib.rs                       re-exports
  src/error.rs                     RecorderError
  src/clock.rs                     monotonic host clock
  src/convert.rs                   f32 → i24, deinterleave
  src/sink.rs                      CaptureSink (rtrb producer + counters), used inside the callback
  src/tracks.rs                    TrackSet: N mono WAV writers
  src/repair.rs                    header repair after a hard kill
  src/manifest.rs                  SessionManifest + atomic write
  src/source.rs                    AudioSource trait + SyntheticSource
  src/cpal_source.rs               CpalSource, device listing, 48 kHz check
  src/engine.rs                    Recorder: writer thread, flush loop, stop
  tests/pipeline.rs                engine tests with SyntheticSource / failing fixture
apps/podcasto-cli/
  Cargo.toml                       [[bin]] name = "podcasto"
  src/main.rs                      clap commands
  tests/cli.rs                     spawn binary: duration run, SIGKILL + repair
```

---

### Task 1: Workspace, clock and sample conversion

**Files:**
- Create: `Cargo.toml`, `.gitignore`, `crates/recorder/Cargo.toml`, `crates/recorder/src/{lib.rs,error.rs,clock.rs,convert.rs}`

**Interfaces:**
- Produces: `clock::now_ns() -> u64`; `convert::f32_to_i24(x: f32) -> i32`; `convert::deinterleave_into(data: &[f32], channels: usize, out: &mut [Vec<i32>])` (clears and fills each `out[c]` with converted samples of channel `c`; `data.len()` must be a multiple of `channels`, trailing partial frame ignored); `RecorderError` (thiserror) with variants added as later tasks need them.

- [ ] **Step 1: Write failing unit tests** (in-module `#[cfg(test)]`)

```rust
#[test] fn full_scale_positive() { assert_eq!(f32_to_i24(1.0), 8_388_607); }
#[test] fn full_scale_negative() { assert_eq!(f32_to_i24(-1.0), -8_388_607); }
#[test] fn half_scale_rounds() { assert_eq!(f32_to_i24(0.5), 4_194_304); }
#[test] fn clips_out_of_range() { assert_eq!(f32_to_i24(1.7), 8_388_607); assert_eq!(f32_to_i24(-3.0), -8_388_607); }
#[test] fn nan_is_silence() { assert_eq!(f32_to_i24(f32::NAN), 0); }
#[test] fn deinterleaves_two_channels() {
    let mut out = vec![Vec::new(), Vec::new()];
    deinterleave_into(&[1.0, -1.0, 0.0, 0.5, 0.25], 2, &mut out);
    assert_eq!(out[0], vec![8_388_607, 0]);
    assert_eq!(out[1], vec![-8_388_607, 4_194_304]);
}
#[test] fn clock_is_monotonic_and_in_nanoseconds() {
    let a = now_ns(); std::thread::sleep(std::time::Duration::from_millis(20)); let b = now_ns();
    let d = b - a; assert!(d >= 19_000_000 && d < 200_000_000, "{d}");
}
```

- [ ] **Step 2: Run** `cargo test -p recorder` → FAIL (functions undefined).
- [ ] **Step 3: Implement.** `f32_to_i24`: NaN→0, clamp to [-1,1], `(x * 8_388_607.0).round() as i32`. `now_ns`: `mach_continuous_time()` scaled by `mach_timebase_info` numer/denom (cache the timebase in a `OnceLock`; use u128 for the multiply).
- [ ] **Step 4: Run** `cargo test -p recorder` → PASS; `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check` clean.
- [ ] **Step 5: Commit** `feat: recorder workspace with monotonic clock and 24-bit conversion`

### Task 2: Real-time capture sink

**Files:** Create `crates/recorder/src/sink.rs`

**Interfaces:**
- Produces:
  - `pub struct SinkStats { pub dropped_frames: AtomicU64, pub frames_captured: AtomicU64, pub first_callback_ns: AtomicU64 /* 0 = unset */, pub failed: AtomicBool, pub failure: Mutex<Option<String>> }` — shared as `Arc<SinkStats>`; `failure` is only written from the error callback / source thread, never from the data callback.
  - `pub struct CaptureSink { channels: usize, producer: rtrb::Producer<f32>, stats: Arc<SinkStats> }`
  - `CaptureSink::push_interleaved(&mut self, data: &[f32])` — real-time safe: on first call stores `clock::now_ns()` into `first_callback_ns`; writes the largest whole-frame prefix that fits (`write_chunk_uninit`), adds the remaining whole frames to `dropped_frames`, adds written frames to `frames_captured`.
  - `pub fn capture_channel(channels: usize, capacity_frames: usize) -> (CaptureSink, rtrb::Consumer<f32>, Arc<SinkStats>)`
  - `SinkStats::fail(&self, msg: String)` sets `failed` and `failure`.

- [ ] **Step 1: Failing tests**

```rust
#[test] fn overrun_counts_whole_frames() {
    let (mut sink, mut cons, stats) = capture_channel(2, 4); // 8 samples
    sink.push_interleaved(&[0.1; 12]);                       // 6 frames offered
    assert_eq!(stats.frames_captured.load(Relaxed), 4);
    assert_eq!(stats.dropped_frames.load(Relaxed), 2);
    assert_eq!(cons.slots(), 0); assert_eq!(cons.read_chunk(8).unwrap().len(), 8);
}
#[test] fn first_callback_time_set_once() {
    let (mut sink, _c, stats) = capture_channel(1, 16);
    sink.push_interleaved(&[0.0; 2]); let t1 = stats.first_callback_ns.load(Relaxed);
    sink.push_interleaved(&[0.0; 2]);
    assert!(t1 > 0); assert_eq!(stats.first_callback_ns.load(Relaxed), t1);
}
```

- [ ] **Step 2: Run** `cargo test -p recorder sink` → FAIL.
- [ ] **Step 3: Implement** as specified in Interfaces.
- [ ] **Step 4: Run** → PASS, clippy/fmt clean.
- [ ] **Step 5: Commit** `feat: lock-free capture sink with frame-accurate overrun counting`

### Task 3: Track files and crash repair

**Files:** Create `crates/recorder/src/tracks.rs`, `crates/recorder/src/repair.rs`

**Interfaces:**
- Produces:
  - `pub struct TrackSpec { pub index: u16, pub label: String, pub file_name: String }`; `pub fn track_file_name(index: u16, label: &str) -> String` → `track-01-<slug>.wav` (1-based, 2 digits, slug = lowercase ASCII alnum and `-`, other chars → `-`, collapsed; empty slug → `ch`).
  - `pub struct TrackSet` with `TrackSet::create(dir: &Path, specs: &[TrackSpec]) -> Result<TrackSet, RecorderError>` (hound spec: 1 ch, 48 000 Hz, 24 bits, Int), `write_interleaved(&mut self, data: &[f32]) -> Result<(), RecorderError>` (uses `convert::deinterleave_into` with buffers owned by the set), `flush(&mut self)` (hound `flush`, rewrites headers), `finalize(self)`, `frames_written(&self) -> u64`.
  - `pub struct RepairReport { pub file: PathBuf, pub header_frames: u64, pub recovered_frames: u64, pub changed: bool }`; `pub fn repair_wav(path: &Path) -> Result<RepairReport, RecorderError>`: parses RIFF chunks to find `data`, computes whole frames available from file length, truncates a partial trailing frame, rewrites RIFF size and data size in place if they differ.

- [ ] **Step 1: Failing tests** (temp dir name contains a space)

```rust
#[test] fn file_names() {
    assert_eq!(track_file_name(1, "Sen"), "track-01-sen.wav");
    assert_eq!(track_file_name(12, "Deniz Ö."), "track-12-deniz-.wav");   // non-ASCII → '-', collapsed
    assert_eq!(track_file_name(3, "  "), "track-03-ch.wav");
}
#[test] fn writes_one_mono_file_per_channel() {
    // 2 channels, 480 frames: ch0 = +0.5, ch1 = -0.25 → read back with hound
    // assert spec (1, 48000, 24, Int), len 480 each, ch0 all 4_194_304, ch1 all -2_097_152
}
#[test] fn repair_recovers_data_written_after_last_flush() {
    // create set, write 4800 frames, flush, write 2400 more, then drop via std::mem::forget (no finalize)
    // → repair_wav reports header_frames 4800, recovered_frames 7200, changed true
    // → hound reads 7200 samples
}
#[test] fn repair_is_noop_on_clean_file() { /* finalized file → changed == false */ }
#[test] fn repair_drops_partial_trailing_frame() { /* append 2 stray bytes → recovered frames unchanged, file length aligned */ }
```

- [ ] **Step 2: Run** `cargo test -p recorder tracks repair` → FAIL.
- [ ] **Step 3: Implement.** Note: `std::mem::forget(TrackSet)` in the test skips hound's drop-time finalize; repair must not depend on it.
- [ ] **Step 4: Run** → PASS, clippy/fmt clean.
- [ ] **Step 5: Commit** `feat: per-channel 24-bit WAV tracks with crash repair`

### Task 4: Session manifest

**Files:** Create `crates/recorder/src/manifest.rs`

**Interfaces:**
- Produces: `#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)] pub struct SessionManifest { pub format_version: u32 /* 1 */, pub device: String, pub sample_rate: u32, pub bit_depth: u16, pub tracks: Vec<TrackSpec /* derive Serialize too */>, pub started_at_unix_ms: u64, pub first_callback_host_ns: Option<u64>, pub frames_written: u64, pub dropped_frames: u64, pub state: SessionState, pub stop_reason: Option<String> }`; `pub enum SessionState { Recording, Finished, Failed }` (serde `rename_all = "snake_case"`); `pub const MANIFEST_FILE: &str = "session.json"`; `SessionManifest::write_atomic(&self, dir: &Path) -> Result<(), RecorderError>` (write `session.json.tmp`, fsync, rename); `SessionManifest::read(dir: &Path) -> Result<SessionManifest, RecorderError>`.

- [ ] **Step 1: Failing tests:** `round_trips_through_disk` (write then read equals); `atomic_write_leaves_no_tmp` (after write, `session.json.tmp` absent); `state_serializes_snake_case` (JSON contains `"state":"recording"`).
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat: atomic session manifest`

### Task 5: Sources and recording engine

**Files:** Create `crates/recorder/src/source.rs`, `crates/recorder/src/engine.rs`, `crates/recorder/tests/pipeline.rs`

**Interfaces:**
- Consumes: Tasks 1–4.
- Produces:
  - `pub trait AudioSource: Send { fn device_name(&self) -> String; fn channels(&self) -> u16; fn start(&mut self, sink: CaptureSink) -> Result<(), RecorderError>; fn stop(&mut self); }` — `start` moves the sink into the callback; errors after start are reported via `SinkStats::fail`.
  - `pub struct SyntheticSource { channels: u16, block_frames: usize }` — `SyntheticSource::new(channels: u16)`; on `start` spawns a thread that every 10 ms pushes 480 frames of a sine per channel (channel `c` at `220 * (c+1)` Hz, amplitude 0.5, continuous phase), paced against `clock::now_ns()`. This is the shipped test-tone source (`podcasto record --synthetic`), not a test double.
  - `pub struct RecordConfig { pub out_dir: PathBuf, pub labels: Vec<String>, pub ring_seconds: f32 /* default 2.0 */, pub flush_interval: Duration /* default 1 s */ }`
  - `pub struct Recorder` with `Recorder::start(source: Box<dyn AudioSource>, cfg: RecordConfig) -> Result<Recorder, RecorderError>` and `Recorder::stop(self) -> Result<SessionSummary, RecorderError>`; `Recorder::is_failed(&self) -> bool`; `pub struct SessionSummary { pub dir: PathBuf, pub frames_written: u64, pub dropped_frames: u64, pub state: SessionState, pub stop_reason: Option<String> }`.
  - `start`: refuse non-empty existing `out_dir` (`RecorderError::OutputDirNotEmpty(PathBuf)`); create dir; labels must equal channel count (`RecorderError::LabelCount { labels, channels }`); empty labels → `ch1..chN`; create TrackSet; write manifest (`Recording`); start source; spawn writer thread.
  - Writer thread loop: read available samples in whole frames from the consumer → `TrackSet::write_interleaved`; every `flush_interval`: `TrackSet::flush` + manifest update (frames, dropped, first_callback_host_ns); exits when stop flag set or `stats.failed`; then drains remaining frames, finalizes tracks, writes final manifest (`Finished`, or `Failed` with `stop_reason` from `SinkStats::failure` or the I/O error).

- [ ] **Step 1: Failing integration tests** in `tests/pipeline.rs`

```rust
#[test] fn records_synthetic_for_one_second() {
    // Recorder::start(SyntheticSource::new(2), cfg) ; sleep 1 s ; stop
    // assert state Finished, dropped_frames 0, frames_written within 48_000 ± 960
    // two WAVs exist; ch0 has non-zero peak > 0.4 * 8_388_607
    // session.json state "finished", first_callback_host_ns is Some
}
#[test] fn refuses_non_empty_output_dir() { /* pre-create dir with keep.txt → Err(OutputDirNotEmpty), keep.txt untouched, no wav created */ }
#[test] fn labels_must_match_channels() { /* 2 channels, 3 labels → Err(LabelCount{labels:3, channels:2}) */ }
#[test] fn source_error_finalizes_files() {
    // fixture FailingSource (defined in this test file): pushes 0.3 s of frames then calls stats.fail("device unplugged")
    // → recorder.is_failed() becomes true within 1 s; stop() → state Failed, stop_reason Some("device unplugged")
    // → WAV readable by hound with ≥ 14_000 frames; manifest state "failed"
}
```

`FailingSource` needs the `SinkStats` handle: expose `CaptureSink::stats(&self) -> Arc<SinkStats>`.

- [ ] **Step 2: Run** `cargo test -p recorder --test pipeline` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → PASS (run 3× to check timing stability), clippy/fmt clean.
- [ ] **Step 5: Commit** `feat: recording engine with writer thread, periodic flush and failure handling`

### Task 6: CoreAudio source via cpal

**Files:** Create `crates/recorder/src/cpal_source.rs`

**Interfaces:**
- Produces:
  - `pub struct InputDeviceInfo { pub name: String, pub is_default: bool, pub max_channels: u16, pub sample_rates: Vec<u32> }`; `pub fn list_input_devices() -> Result<Vec<InputDeviceInfo>, RecorderError>` (rates reported from the set {44_100, 48_000, 88_200, 96_000} that fall in a supported config range).
  - `pub fn check_rate_supported(name: &str, ranges: &[(u16, u32, u32)] /* (channels, min, max) */, rate: u32) -> Result<u16 /* max channels at rate */, RecorderError>` — pure function; error `RecorderError::UnsupportedRate { device, supported }` with the exact message from Global Constraints.
  - `pub struct CpalSource` — `CpalSource::open(device: Option<&str>) -> Result<CpalSource, RecorderError>` (None = default input; name match exact, then case-insensitive substring; not found → `RecorderError::DeviceNotFound(String)` listing available names); implements `AudioSource` using f32 input stream at 48 000 Hz with the device's max channel count; error callback → `SinkStats::fail(error.to_string())`.

- [ ] **Step 1: Failing unit tests** for `check_rate_supported`: `supports_48k_in_range` (ranges `[(2, 44_100, 96_000)]` → Ok(2)); `picks_max_channels_at_rate` (`[(1, 48_000, 48_000), (8, 48_000, 48_000)]` → Ok(8)); `rejects_16k_only_device` (`[(1, 16_000, 16_000)]` → Err whose `to_string()` == `device "AirPods" does not support 48000 Hz input (supported: 16000)`).
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement** (read the cpal 0.18.2 docs for `DeviceTrait::description`, `supported_input_configs`, `build_input_stream`; do not write signatures from memory). **Step 4: Run** → PASS.
- [ ] **Step 5: Manual check (not CI):** `cargo run -p podcasto-cli -- devices` after Task 7 lists this Mac's inputs. Real microphone capture needs the user's terminal (TCC permission) and is reported as unverified until the user runs it.
- [ ] **Step 6: Commit** `feat: CoreAudio input source with 48 kHz validation`

### Task 7: `podcasto` CLI

**Files:** Create `apps/podcasto-cli/Cargo.toml`, `apps/podcasto-cli/src/main.rs`, `apps/podcasto-cli/tests/cli.rs`

**Interfaces:**
- Consumes: everything above.
- Commands:
  - `podcasto devices` → one line per device: `* <name>  <max_channels> ch  <rates joined by ", "> Hz` (`*` marks default, two spaces otherwise).
  - `podcasto record --out <DIR> [--device <NAME>] [--synthetic <CHANNELS>] [--labels a,b,...] [--duration <SECONDS>]` → prints `Recording <n> channels from "<device>" to <dir> — Ctrl-C to stop`; stops on Ctrl-C (ctrlc crate), `--duration`, or source failure; prints summary `Recorded <hh:mm:ss.mmm>, <frames> frames, <dropped> dropped, state <state>`; exit code 0 if Finished, 2 if Failed. `--synthetic` and `--device` are mutually exclusive.
  - `podcasto repair <SESSION_DIR>` → runs `repair_wav` on every `track-*.wav`; sets manifest state to `failed` with `stop_reason` `"recovered after unclean shutdown"` if it was `recording`, updates `frames_written`; prints one line per file `<file>: <header_frames> → <recovered_frames> frames` or `<file>: ok`.

- [ ] **Step 1: Failing tests** in `tests/cli.rs` (binary via `env!("CARGO_BIN_EXE_podcasto")`, temp dir with a space)

```rust
#[test] fn record_synthetic_with_duration() { /* record --synthetic 2 --duration 1 --labels sen,deniz → exit 0, track-01-sen.wav & track-02-deniz.wav, manifest finished */ }
#[test] fn labels_count_mismatch_is_error() { /* --synthetic 2 --labels a → non-zero exit, stderr contains "2" and "1" */ }
#[test] fn sigkill_then_repair_recovers_audio() {
    // spawn record --synthetic 1 (no duration); sleep 1.6 s; child.kill() (SIGKILL); wait
    // run repair <dir> → exit 0
    // hound reads track-01-ch1.wav with ≥ 1.4 * 48_000 frames; manifest state "failed", stop_reason "recovered after unclean shutdown"
}
```

- [ ] **Step 2: Run** `cargo test -p podcasto-cli` → FAIL. **Step 3: Implement.** **Step 4: Run** → PASS; full `cargo test`, clippy, fmt clean.
- [ ] **Step 5: Commit** `feat: podcasto CLI with devices, record and repair commands`
