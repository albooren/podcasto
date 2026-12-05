//! Places each person's camera segments on the host's timeline through their audio.
//!
//! A segment's first frame was stamped on the same Mac clock as that person's audio
//! anchors, so it maps to a frame of their own audio, and the audio's placement takes it
//! to the host's timeline. Lip sync therefore depends on one Mac only.

use std::fs;
use std::path::{Path, PathBuf};

use recorder::manifest::SessionManifest;
use recorder::tracks::SAMPLE_RATE;
use serde::{Deserialize, Serialize};

use crate::align::{Confidence, Placement, frame_at};

pub const VIDEO_MANIFEST: &str = "video.json";
/// Highest frame rate taken from a `video.json` (it sets the timeline's grid).
const MAX_FPS: f64 = 120.0;

/// What the merge reads from `video.json` (written by the app's segment writer).
#[derive(Debug, Clone, Deserialize)]
pub struct VideoManifest {
    #[serde(default)]
    pub camera: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub fps: f64,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub segments: Vec<VideoSegment>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VideoSegment {
    pub file: String,
    pub first_frame_ns: u64,
    #[serde(default)]
    pub last_frame_ns: u64,
    pub frames: u64,
}

/// One segment on the host's timeline, in seconds of package time.
#[derive(Debug, Clone)]
pub struct Clip {
    pub person: String,
    /// The camera's number on its Mac (`video-NN-…`).
    pub camera: u32,
    /// Lane name: "Deniz", "Deniz · yakın", "Genel plan".
    pub label: String,
    pub path: PathBuf,
    pub start_s: f64,
    pub duration_s: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
}

/// A person's video in the report.
#[derive(Debug, Clone, Serialize)]
pub struct VideoReport {
    pub person: String,
    /// Camera name as the Mac reported it.
    pub camera: String,
    /// The camera's number on its Mac.
    pub index: u32,
    /// Lane name in `proje.fcpxml`.
    pub label: String,
    /// Where the person's audio (and so their camera) sits on the host's timeline.
    pub offset_ms: f64,
    pub confidence: Confidence,
    pub segments: usize,
    /// Package time of the first segment.
    pub start_s: f64,
    pub state: String,
}

/// `video-NN-NNN.mov`, nothing else (the name is joined to the person's folder).
pub fn is_segment_name(name: &str) -> bool {
    let Some(rest) = name
        .strip_prefix("video-")
        .and_then(|r| r.strip_suffix(".mov"))
    else {
        return false;
    };
    let b = rest.as_bytes();
    b.len() == 6 && b[2] == b'-' && b[..2].iter().chain(&b[3..]).all(u8::is_ascii_digit)
}

/// The camera manifests in a folder: `video.json` is camera 1, `video-NN.json` camera NN.
pub fn manifests(dir: &Path) -> Vec<(u32, PathBuf)> {
    let mut out: Vec<(u32, PathBuf)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let index = if name == VIDEO_MANIFEST {
                1
            } else {
                let n = name.strip_prefix("video-")?.strip_suffix(".json")?;
                if n.len() != 2 || !n.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                n.parse().ok().filter(|n| *n > 1)?
            };
            Some((index, e.path()))
        })
        .collect();
    out.sort();
    out
}

/// Lane label and delay (seconds) for a camera number, when a studio layout names it.
pub type Labels<'a> = &'a dyn Fn(u32) -> Option<(String, f64)>;

/// The person's cameras: clips on the host timeline and a report line per camera.
pub fn place_person(
    person: &str,
    dir: &Path,
    audio: &SessionManifest,
    placement: Placement,
    labels: Labels,
    problems: &mut Vec<String>,
) -> Vec<(Vec<Clip>, VideoReport)> {
    let found = manifests(dir);
    if found.is_empty() && audio.video {
        problems.push(format!(
            "{person}: görüntü henüz gelmedi; zaman çizgisine girmedi."
        ));
    }
    found
        .into_iter()
        .filter_map(|(index, path)| {
            let (label, delay) = labels(index).unwrap_or_else(|| {
                let name = if index == 1 {
                    person.to_string()
                } else {
                    format!("{person} {index}")
                };
                (name, 0.0)
            });
            let cam = Camera {
                index,
                label,
                delay,
            };
            place_camera(&cam, &path, dir, audio, placement, problems)
        })
        .collect()
}

struct Camera {
    index: u32,
    label: String,
    delay: f64,
}

fn place_camera(
    cam: &Camera,
    path: &Path,
    dir: &Path,
    audio: &SessionManifest,
    placement: Placement,
    problems: &mut Vec<String>,
) -> Option<(Vec<Clip>, VideoReport)> {
    let person = cam.label.as_str();
    let video: VideoManifest = match fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
    {
        Some(v) => v,
        None => {
            problems.push(format!(
                "{person}: {} okunamadı.",
                path.file_name().unwrap_or_default().to_string_lossy()
            ));
            return None;
        }
    };
    if video.state == "stopped" || video.state == "recording" {
        let why = video
            .reason
            .clone()
            .unwrap_or_else(|| "kayıt düzgün kapanmamış".into());
        problems.push(format!("{person}: görüntü kaydı yok ya da yarım: {why}"));
    }
    if video.state == "withdrawing" {
        problems.push(format!(
            "{person}: görüntüyü saklama ya da silme kararı verilmemiş; zaman çizgisine girmedi."
        ));
        return None;
    }
    if video.state == "withdrawn" {
        problems.push(format!(
            "{person}: görüntü kaydını kayıt sırasında kapattı."
        ));
    }
    let fps = if video.fps.is_finite() && video.fps >= 1.0 {
        video.fps.min(MAX_FPS)
    } else {
        30.0
    };
    let mut clips = Vec::new();
    for s in &video.segments {
        if !is_segment_name(&s.file) {
            problems.push(format!(
                "{person}: geçersiz görüntü dosyası adı ({}).",
                s.file
            ));
            continue;
        }
        let file = dir.join(&s.file);
        if !file.exists() {
            problems.push(format!("{person}: {} gelmedi.", s.file));
            continue;
        }
        let Some(own_frame) = frame_at(audio, s.first_frame_ns) else {
            problems.push(format!(
                "{person}: ses zaman bilgisi yok; görüntü yerleştirilemedi."
            ));
            return None;
        };
        let host_frame = placement.offset_frames + placement.ratio * own_frame;
        // The span from first to last frame, so dropped frames do not shorten the clip.
        let span_s = frame_at(audio, s.last_frame_ns)
            .filter(|_| s.last_frame_ns > s.first_frame_ns)
            .map(|last| placement.ratio * (last - own_frame) / f64::from(SAMPLE_RATE) + 1.0 / fps)
            .unwrap_or(s.frames as f64 / fps);
        clips.push(Clip {
            person: person.to_string(),
            camera: cam.index,
            label: cam.label.clone(),
            path: file,
            start_s: host_frame / f64::from(SAMPLE_RATE) - cam.delay,
            duration_s: span_s,
            width: video.width,
            height: video.height,
            fps,
        });
    }
    let report = VideoReport {
        person: person.to_string(),
        camera: video.camera.clone(),
        index: cam.index,
        label: cam.label.clone(),
        offset_ms: placement.offset_ms(),
        confidence: placement.confidence,
        segments: clips.len(),
        start_s: clips.first().map_or(0.0, |c| c.start_s),
        state: video.state.clone(),
    };
    Some((clips, report))
}
