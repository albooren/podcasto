//! C API over the Podcasto recorder, used by the macOS studio app.
//!
//! Every structured value crosses the boundary as UTF-8 JSON. Strings returned by this
//! library are owned by the caller and must be released with [`podcasto_string_free`].
//! Failures come back as `{"error": "<message>"}`; no panic crosses the boundary.

use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::ptr;

use recorder::cpal_source::{CpalSource, list_input_devices};
use recorder::disk;
use recorder::engine::{RecordConfig, Recorder};
use recorder::repair::repair_session;
use recorder::sessions;
use recorder::source::{AudioSource, SyntheticSource};
use serde::Deserialize;
use serde_json::{Value, json};

mod room;
pub use room::*;

/// An active recording. Opaque to C; freed by [`podcasto_stop`].
pub struct PodcastoRecorder {
    recorder: Recorder,
}

/// What `podcasto_start` accepts.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StartConfig {
    out_dir: PathBuf,
    #[serde(default)]
    title: Option<String>,
    /// Device name (or part of it); `null` is the system default input.
    #[serde(default)]
    device: Option<String>,
    /// Record a test tone with this many channels instead of a device.
    #[serde(default)]
    synthetic: Option<u16>,
    /// One per channel, or empty for the defaults. An empty label becomes `chN`.
    #[serde(default)]
    labels: Vec<String>,
    /// Input channels to record (1-based); empty records every channel.
    #[serde(default)]
    channels: Vec<u16>,
    #[serde(default)]
    allow_silence: bool,
    /// The app records video for this take too (`session.json` promises `video.json`).
    #[serde(default)]
    video: bool,
}

type FfiResult = Result<Value, String>;

fn error_json(message: impl Into<String>) -> Value {
    json!({ "error": message.into() })
}

fn into_c(value: &Value) -> *mut c_char {
    // serde_json never emits a NUL byte (it escapes U+0000), so this cannot fail.
    CString::new(value.to_string())
        .map(CString::into_raw)
        .unwrap_or(ptr::null_mut())
}

/// Runs `f`, turning errors and panics into `{"error"}` JSON.
fn guarded(f: impl FnOnce() -> FfiResult) -> *mut c_char {
    let value = match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(value)) => value,
        Ok(Err(message)) => error_json(message),
        Err(_) => error_json("internal error (panic) in the Podcasto library"),
    };
    into_c(&value)
}

/// # Safety
/// `p` is null or a NUL-terminated string valid for the duration of the call.
unsafe fn arg_str<'a>(p: *const c_char, name: &str) -> Result<&'a str, String> {
    if p.is_null() {
        return Err(format!("{name} is null"));
    }
    // SAFETY: non-null and NUL-terminated per the contract above.
    unsafe { CStr::from_ptr(p) }
        .to_str()
        .map_err(|_| format!("{name} is not valid UTF-8"))
}

/// # Safety
/// `h` is null or a live handle from [`podcasto_start`].
unsafe fn handle<'a>(h: *mut PodcastoRecorder) -> Result<&'a PodcastoRecorder, String> {
    // SAFETY: per the contract, non-null means a live handle owned by the caller.
    unsafe { h.as_ref() }.ok_or_else(|| "recorder handle is null".to_string())
}

fn to_value<T: serde::Serialize>(v: &T) -> FfiResult {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

/// Input devices: `{"devices":[{name,is_default,max_channels,sample_rates,unavailable}]}`.
#[unsafe(no_mangle)]
pub extern "C" fn podcasto_devices() -> *mut c_char {
    guarded(|| {
        let devices = list_input_devices().map_err(|e| e.to_string())?;
        Ok(json!({ "devices": to_value(&devices)? }))
    })
}

fn start_recording(config_json: &str) -> Result<(PodcastoRecorder, Value), String> {
    let cfg: StartConfig =
        serde_json::from_str(config_json).map_err(|e| format!("invalid start config: {e}"))?;
    let source: Box<dyn AudioSource> = match cfg.synthetic {
        Some(0) => return Err("synthetic needs at least 1 channel".to_string()),
        Some(channels) => Box::new(SyntheticSource::new(channels)),
        None => Box::new(CpalSource::open(cfg.device.as_deref()).map_err(|e| e.to_string())?),
    };
    let device = source.device_name();
    let labels = cfg
        .labels
        .iter()
        .enumerate()
        .map(|(i, l)| match l.trim() {
            "" => format!("ch{}", i + 1),
            l => l.to_string(),
        })
        .collect();
    let record = RecordConfig {
        out_dir: cfg.out_dir,
        title: cfg.title.filter(|t| !t.trim().is_empty()),
        labels,
        channels: cfg.channels,
        silence_timeout: if cfg.allow_silence {
            None
        } else {
            RecordConfig::default().silence_timeout
        },
        video: cfg.video,
        ..RecordConfig::default()
    };
    let recorder = Recorder::start(source, record).map_err(|e| e.to_string())?;
    let info = json!({
        "dir": recorder.dir(),
        "channels": recorder.channels(),
        "device": device,
    });
    Ok((PodcastoRecorder { recorder }, info))
}

/// Starts recording. On success returns a handle and writes `{"dir","channels","device"}`
/// to `*out_json`; on failure returns null and writes `{"error"}`. `out_json` may be null
/// if the caller does not want the details.
///
/// # Safety
/// `config_json` is null or NUL-terminated; `out_json` is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_start(
    config_json: *const c_char,
    out_json: *mut *mut c_char,
) -> *mut PodcastoRecorder {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: forwarded caller contract.
        let text = unsafe { arg_str(config_json, "config") }?;
        start_recording(text)
    }));
    let (handle, info) = match result {
        Ok(Ok((rec, info))) => (Box::into_raw(Box::new(rec)), info),
        Ok(Err(message)) => (ptr::null_mut(), error_json(message)),
        Err(_) => (
            ptr::null_mut(),
            error_json("internal error (panic) while starting"),
        ),
    };
    if !out_json.is_null() {
        // SAFETY: caller guarantees a writable pointer when non-null.
        unsafe { *out_json = into_c(&info) };
    }
    handle
}

/// A status snapshot (see `RecorderStatus`) plus `disk_free_bytes`. Reading resets meters.
///
/// # Safety
/// `h` is null or a live handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_status(h: *mut PodcastoRecorder) -> *mut c_char {
    guarded(|| {
        // SAFETY: forwarded caller contract.
        let rec = unsafe { handle(h) }?;
        let mut value = to_value(&rec.recorder.status())?;
        let free = disk::free_bytes(rec.recorder.dir()).ok();
        value["disk_free_bytes"] = json!(free);
        value["disk_seconds_left"] =
            json!(free.map(|f| disk::seconds_left(f, rec.recorder.channels())));
        Ok(value)
    })
}

/// Adds a marker now: `{"index","at_frame","label"}`.
///
/// # Safety
/// `h` is null or a live handle; `label` is null or NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_add_marker(
    h: *mut PodcastoRecorder,
    label: *const c_char,
) -> *mut c_char {
    guarded(|| {
        // SAFETY: forwarded caller contract.
        let rec = unsafe { handle(h) }?;
        let label = unsafe { arg_str(label, "label") }?;
        let (index, marker) = rec.recorder.add_marker(label);
        Ok(json!({ "index": index, "at_frame": marker.at_frame, "label": marker.label }))
    })
}

/// Renames marker `index`: `{}` or `{"error"}`.
///
/// # Safety
/// `h` is null or a live handle; `label` is null or NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_set_marker_label(
    h: *mut PodcastoRecorder,
    index: usize,
    label: *const c_char,
) -> *mut c_char {
    guarded(|| {
        // SAFETY: forwarded caller contract.
        let rec = unsafe { handle(h) }?;
        let label = unsafe { arg_str(label, "label") }?;
        rec.recorder
            .set_marker_label(index, label)
            .map_err(|e| e.to_string())?;
        Ok(json!({}))
    })
}

/// Stops and finalizes; returns the session summary. Always frees the handle, even when
/// it reports an error.
///
/// # Safety
/// `h` is null or a live handle; it must not be used after this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_stop(h: *mut PodcastoRecorder) -> *mut c_char {
    if h.is_null() {
        return into_c(&error_json("recorder handle is null"));
    }
    // SAFETY: non-null handles come from Box::into_raw in podcasto_start.
    let rec = unsafe { Box::from_raw(h) };
    guarded(move || to_value(&rec.recorder.stop().map_err(|e| e.to_string())?))
}

/// A new, unused session folder under `root` for `title`: `{"dir"}`. Not created.
///
/// # Safety
/// Both arguments are null or NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_session_dir(
    root: *const c_char,
    title: *const c_char,
) -> *mut c_char {
    guarded(|| {
        // SAFETY: forwarded caller contract.
        let root = unsafe { arg_str(root, "root") }?;
        let title = unsafe { arg_str(title, "title") }?;
        let name = sessions::folder_name(title, sessions::local_now());
        Ok(json!({ "dir": sessions::unique_dir(Path::new(root), &name) }))
    })
}

/// Sessions under `root`, newest first: `{"sessions":[…]}`.
///
/// # Safety
/// `root` is null or NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_scan_sessions(root: *const c_char) -> *mut c_char {
    guarded(|| {
        // SAFETY: forwarded caller contract.
        let root = unsafe { arg_str(root, "root") }?;
        let found = sessions::scan(Path::new(root)).map_err(|e| e.to_string())?;
        Ok(json!({ "sessions": to_value(&found)? }))
    })
}

/// Repairs a session folder (same as `podcasto repair`): `{"tracks","frames","state","failures"}`.
///
/// # Safety
/// `dir` is null or NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_repair(dir: *const c_char) -> *mut c_char {
    guarded(|| {
        // SAFETY: forwarded caller contract.
        let dir = unsafe { arg_str(dir, "dir") }?;
        to_value(&repair_session(Path::new(dir)).map_err(|e| e.to_string())?)
    })
}

#[derive(Deserialize)]
struct MergeConfig {
    dir: PathBuf,
    #[serde(default)]
    lufs: Option<f64>,
    #[serde(default)]
    true_peak: Option<f64>,
}

/// Aligns the take in `dir` and its guests' files and writes `dir/teslim/`. Config:
/// `{"dir","lufs"?,"true_peak"?}`. Returns the merge report or `{"error"}`. Blocking
/// (about 2 s per hour of guest audio): call it off the main thread.
///
/// # Safety
/// `config_json` is null or NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_merge(config_json: *const c_char) -> *mut c_char {
    guarded(|| {
        // SAFETY: forwarded caller contract.
        let text = unsafe { arg_str(config_json, "config") }?;
        let cfg: MergeConfig = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let defaults = merge::Options::default();
        let opts = merge::Options {
            lufs: cfg.lufs.unwrap_or(defaults.lufs),
            true_peak: cfg.true_peak.unwrap_or(defaults.true_peak),
        };
        to_value(&merge::merge(&cfg.dir, &opts).map_err(|e| e.to_string())?)
    })
}

/// Releases a string returned by this library. Null is ignored.
///
/// # Safety
/// `s` is null or a string returned by this library that was not freed yet.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn podcasto_string_free(s: *mut c_char) {
    if !s.is_null() {
        // SAFETY: came from CString::into_raw in into_c.
        drop(unsafe { CString::from_raw(s) });
    }
}
