//! Reads the host's session and its guests, writes `teslim/`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use recorder::manifest::{SessionManifest, SessionState};
use recorder::tracks::{BIT_DEPTH, SAMPLE_RATE};
use serde::Serialize;

use crate::align::{Confidence, Method, Placement, place};
use crate::fcpxml::{self, AudioClip};
use crate::layout::{LAYOUT_FILE, Layout};
use crate::loudness::{Gain, Meter};
use crate::program::{ProgramReport, Shot, WINDOW_S, cut, cut_list, levels, speech, summary};
use crate::resample::render_into;
use crate::video::{Clip, Labels, VideoReport, manifests, place_person};
use recorder::manifest::MANIFEST_FILE;

const GUESTS_DIR: &str = "konuklar";
const PACKAGE_DIR: &str = "teslim";
const PACKAGE_PART: &str = "teslim.part";
const PACKAGE_OLD: &str = "teslim.eski";
const MIX_FILE: &str = "karisim.wav";
const LABELS_FILE: &str = "isaretler.txt";
const REPORT_FILE: &str = "birlestirme.json";
const TIMELINE_FILE: &str = "proje.fcpxml";
const CUT_LIST_FILE: &str = "gecisler.txt";
const BLOCK: usize = 48_000;
const FULL_SCALE: f32 = 8_388_608.0;

#[derive(Debug, thiserror::Error)]
pub enum MergeError {
    #[error("Bu klasörde bir Podcasto oturumu yok: {0}")]
    NotASession(String),
    #[error("Oturum hâlâ kayıtta ya da düzgün kapanmamış. Önce durdurun ya da onarın.")]
    StillRecording,
    #[error("Dosya hatası: {0}")]
    Io(#[from] std::io::Error),
    #[error("WAV hatası: {0}")]
    Wav(#[from] hound::Error),
    #[error("Rapor yazılamadı: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// Integrated loudness target of `karisim.wav`.
    pub lufs: f64,
    /// True-peak ceiling of `karisim.wav`, dBTP.
    pub true_peak: f64,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            lufs: -16.0,
            true_peak: -1.0,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceReport {
    /// File name in the package.
    pub file: String,
    pub person: String,
    pub offset_ms: f64,
    pub drift_ppm: f64,
    pub confidence: Confidence,
    pub method: Method,
    pub uncertainty_ms: Option<f64>,
    /// Silence the recorder filled in, `[start, length]` in seconds of package time.
    pub gaps_s: Vec<[f64; 2]>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub dir: PathBuf,
    pub length_s: f64,
    pub sources: Vec<SourceReport>,
    /// Guests or files left out, in Turkish, for the host to read.
    pub problems: Vec<String>,
    pub loudness: Gain,
    pub lufs_target: f64,
    pub true_peak_target: f64,
    /// Each person's camera on the timeline (`proje.fcpxml`).
    pub video: Vec<VideoReport>,
    /// `proje.fcpxml` in the package.
    pub timeline: PathBuf,
    /// The automatic cut (`Program (otomatik)` in `proje.fcpxml`, `gecisler.txt`); none
    /// without video.
    pub program: Option<ProgramReport>,
}

/// Someone whose video may belong to the take: their folder, manifest and placement.
struct Person {
    name: String,
    dir: PathBuf,
    manifest: SessionManifest,
    placement: Placement,
}

struct Source {
    person: String,
    path: PathBuf,
    placement: Placement,
    gaps: Vec<[f64; 2]>,
    /// Index into the take's people (0: the host's Mac).
    owner: usize,
    /// 1-based track of its owner's session.
    track: usize,
}

/// Merges the take in `dir` (the host's session folder) into `dir/teslim/`.
pub fn merge(dir: &Path, opts: &Options) -> Result<Report, MergeError> {
    let host = SessionManifest::read(dir)
        .map_err(|_| MergeError::NotASession(dir.display().to_string()))?;
    if host.state == SessionState::Recording {
        return Err(MergeError::StillRecording);
    }
    let out_len = host.frames_written as usize;
    let mut problems = Vec::new();
    let mut sources = host_sources(dir, &host);
    let mut people = vec![Person {
        name: host
            .tracks
            .first()
            .map_or_else(|| "Host".into(), |t| t.label.clone()),
        dir: dir.to_path_buf(),
        manifest: host.clone(),
        placement: Placement::reference(),
    }];
    sources.extend(guest_sources(dir, &host, &mut problems, &mut people));

    let part = dir.join(PACKAGE_PART);
    if part.exists() {
        fs::remove_dir_all(&part)?;
    }
    fs::create_dir_all(&part)?;
    let mut reports = Vec::new();
    let mut written = Vec::new();
    let mut written_from: Vec<(usize, PathBuf)> = Vec::new();
    for (si, source) in sources.iter().enumerate() {
        let file = format!("{:02} {}.wav", written.len() + 1, safe(&source.person));
        match write_aligned(&source.path, &part.join(&file), source.placement, out_len) {
            Ok(missing) => {
                if missing > 0 {
                    problems.push(format!(
                        "{}: dosyanın son {:.1} sn'si okunamadı (dosya eksik ya da bozuk), sessizlikle dolduruldu.",
                        source.person,
                        frames_s(missing as f64)
                    ));
                }
                written.push(part.join(&file));
                written_from.push((si, part.join(&file)));
                reports.push(report_line(source, file));
            }
            Err(e) => problems.push(format!("{}: iz okunamadı ({e})", source.person)),
        }
    }
    let loudness = write_mix(&written, &part.join(MIX_FILE), out_len, opts)?;
    write_labels(&host, &part.join(LABELS_FILE))?;
    let mut clips: Vec<Clip> = Vec::new();
    let mut video = Vec::new();
    let layout = Layout::read(dir);
    if layout.is_none() && dir.join(LAYOUT_FILE).exists() {
        problems
            .push("Stüdyo düzeni (duzen.json) okunamadı; kameralar düzensiz yerleştirildi.".into());
    }
    let mut owners: Vec<usize> = Vec::new();
    // Lane names already taken, with the (person, camera) that took them.
    let mut taken: Vec<(String, (usize, u32))> = Vec::new();
    let host_labels = |index: u32| layout.as_ref().and_then(|l| l.label(index));
    let no_labels = |_: u32| None;
    for (i, p) in people.iter().enumerate() {
        let labels: Labels = if i == 0 { &host_labels } else { &no_labels };
        if i > 0 && !p.manifest.video {
            if !manifests(&p.dir).is_empty() {
                problems.push(format!(
                    "{}: bu kayıt için görüntü sözü verilmemişti; gelen görüntü yok sayıldı.",
                    p.name
                ));
            }
            continue;
        }
        for (mut c, mut r) in place_person(
            &p.name,
            &p.dir,
            &p.manifest,
            p.placement,
            labels,
            &mut problems,
        ) {
            let label = unique_label(&mut taken, &r.label, (i, r.index));
            for clip in &mut c {
                clip.label.clone_from(&label);
            }
            r.label = label;
            owners.extend(std::iter::repeat_n(i, c.len()));
            clips.extend(c);
            video.push(r);
        }
    }
    let final_dir = dir.join(PACKAGE_DIR);
    let names: Vec<String> = reports.iter().map(|r| r.file.clone()).collect();
    let paths: Vec<PathBuf> = names.iter().map(|n| final_dir.join(n)).collect();
    let audio: Vec<AudioClip> = names
        .iter()
        .zip(&paths)
        .map(|(n, p)| AudioClip {
            name: n.trim_end_matches(".wav"),
            path: p,
        })
        .collect();
    let title = host.title.clone().unwrap_or_else(|| "Podcasto".into());
    let length_s = out_len as f64 / f64::from(SAMPLE_RATE);
    let lanes = fcpxml::lanes(&clips);
    let cams = Cameras {
        clips: &clips,
        owners: &owners,
        lanes: &lanes,
    };
    let shots = cams.cut(&sources, &written_from, layout.as_ref());
    let program = (lanes.len() >= 2).then(|| summary(&shots, &lanes));
    if !shots.is_empty() {
        fs::write(part.join(CUT_LIST_FILE), cut_list(&shots, &lanes))?;
    }
    let mix = final_dir.join(MIX_FILE);
    let program_xml = (!shots.is_empty()).then_some(fcpxml::Program {
        shots: &shots,
        mix: &mix,
    });
    fcpxml::write(
        &part.join(TIMELINE_FILE),
        &title,
        length_s,
        &audio,
        &clips,
        program_xml,
    )?;
    let report = Report {
        dir: dir.join(PACKAGE_DIR),
        length_s: out_len as f64 / f64::from(SAMPLE_RATE),
        sources: reports,
        problems,
        loudness,
        lufs_target: opts.lufs,
        true_peak_target: opts.true_peak,
        video,
        timeline: final_dir.join(TIMELINE_FILE),
        program,
    };
    fs::write(part.join(REPORT_FILE), serde_json::to_vec_pretty(&report)?)?;
    replace_package(dir)?;
    Ok(report)
}

fn host_sources(dir: &Path, host: &SessionManifest) -> Vec<Source> {
    host.tracks
        .iter()
        .map(|t| Source {
            owner: 0,
            track: t.index as usize,
            person: t.label.clone(),
            path: dir.join(&t.file_name),
            placement: Placement::reference(),
            gaps: host
                .gaps
                .iter()
                .map(|g| [frames_s(g.at_frame as f64), frames_s(g.frames as f64)])
                .collect(),
        })
        .collect()
}

/// `"01 Deniz"` → `"Deniz"`.
fn guest_name(folder: &str) -> String {
    match folder.split_once(' ') {
        Some((n, rest)) if n.chars().all(|c| c.is_ascii_digit()) && !rest.is_empty() => {
            rest.to_string()
        }
        _ => folder.to_string(),
    }
}

fn guest_sources(
    dir: &Path,
    host: &SessionManifest,
    problems: &mut Vec<String>,
    people: &mut Vec<Person>,
) -> Vec<Source> {
    let Ok(entries) = fs::read_dir(dir.join(GUESTS_DIR)) else {
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    folders.sort();
    let mut out = Vec::new();
    for folder in folders {
        let name = guest_name(&folder.file_name().unwrap_or_default().to_string_lossy());
        let Ok(m) = SessionManifest::read(&folder) else {
            problems.push(format!(
                "{name}: dosyalar henüz gelmedi, birleştirmeye girmedi."
            ));
            continue;
        };
        if m.state == SessionState::Recording {
            problems.push(format!(
                "{name}: kayıt düzgün kapanmamış (konuğun Mac'inde onarılmalı), birleştirmeye girmedi."
            ));
            continue;
        }
        if m.sample_rate != SAMPLE_RATE {
            problems.push(format!(
                "{name}: örnekleme hızı {} Hz, desteklenmiyor.",
                m.sample_rate
            ));
            continue;
        }
        let placement = place(host, &m);
        let guest_frames = m.frames_written as f64 * placement.ratio;
        if !placement.is_plausible()
            || placement.offset_frames + guest_frames < 0.0
            || placement.offset_frames > host.frames_written as f64
        {
            problems.push(format!(
                "{name}: zaman bilgisi kaydın dışına düşüyor (Mac'lerden birinin saati yanlış olabilir), birleştirmeye girmedi."
            ));
            continue;
        }
        let gaps: Vec<[f64; 2]> = m
            .gaps
            .iter()
            .map(|g| {
                let at = placement.offset_frames + placement.ratio * g.at_frame as f64;
                [frames_s(at), frames_s(placement.ratio * g.frames as f64)]
            })
            .collect();
        people.push(Person {
            name: name.clone(),
            dir: folder.clone(),
            manifest: m.clone(),
            placement,
        });
        let several = m.tracks.len() > 1;
        for (i, t) in m.tracks.iter().enumerate() {
            let person = if several && i > 0 {
                format!("{name} {}", i + 1)
            } else {
                name.clone()
            };
            if !is_track_name(&t.file_name) {
                problems.push(format!(
                    "{person}: geçersiz dosya adı ({}), birleştirmeye girmedi.",
                    t.file_name
                ));
                continue;
            }
            let path = folder.join(&t.file_name);
            if !path.exists() {
                problems.push(format!("{person}: {} gelmedi.", t.file_name));
                continue;
            }
            out.push(Source {
                person,
                path,
                placement,
                gaps: gaps.clone(),
                owner: people.len() - 1,
                track: i + 1,
            });
        }
    }
    out
}

/// A recorder track name inside the guest's folder: `track-….wav`, no path parts.
fn is_track_name(name: &str) -> bool {
    name.starts_with("track-")
        && name.ends_with(".wav")
        && name != MANIFEST_FILE
        && !name.contains(['/', '\\', ':'])
        && !name.contains("..")
}

fn frames_s(frames: f64) -> f64 {
    frames / f64::from(SAMPLE_RATE)
}

fn safe(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':') || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.').to_string();
    if trimmed.is_empty() {
        "Kişi".to_string()
    } else {
        trimmed
    }
}

fn report_line(source: &Source, file: String) -> SourceReport {
    let p = source.placement;
    SourceReport {
        file,
        person: source.person.clone(),
        offset_ms: p.offset_ms(),
        drift_ppm: p.drift_ppm(),
        confidence: p.confidence,
        method: p.method,
        uncertainty_ms: p.uncertainty_ms,
        gaps_s: source.gaps.clone(),
    }
}

fn spec() -> hound::WavSpec {
    hound::WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: BIT_DEPTH,
        sample_format: hound::SampleFormat::Int,
    }
}

fn to_i24(s: f32) -> i32 {
    (s * FULL_SCALE)
        .round()
        .clamp(-FULL_SCALE, FULL_SCALE - 1.0) as i32
}

/// Writes the aligned track; returns how many of the source's frames could not be read.
fn write_aligned(src: &Path, dst: &Path, p: Placement, out_len: usize) -> Result<u64, MergeError> {
    let reader = hound::WavReader::open(src)?;
    let s = reader.spec();
    if s.channels != 1
        || s.sample_rate != SAMPLE_RATE
        || s.bits_per_sample != BIT_DEPTH
        || s.sample_format != hound::SampleFormat::Int
    {
        return Err(MergeError::Wav(hound::Error::Unsupported));
    }
    let expected = u64::from(reader.len());
    let mut read = 0u64;
    let input = reader
        .into_samples::<i32>()
        .map_while(Result::ok)
        .inspect(|_| read += 1)
        .map(|s| s as f32 / FULL_SCALE);
    let mut writer = hound::WavWriter::create(dst, spec())?;
    let mut failed = None;
    render_into(input, p.offset_frames, p.ratio, out_len, |s| {
        if failed.is_none()
            && let Err(e) = writer.write_sample(to_i24(s))
        {
            failed = Some(e);
        }
    });
    if let Some(e) = failed {
        return Err(e.into());
    }
    writer.finalize()?;
    // Input after the take's end is never pulled; only a short read counts.
    let needed = ((out_len as f64 - p.offset_frames) / p.ratio)
        .ceil()
        .max(0.0) as u64;
    Ok(expected.min(needed).saturating_sub(read))
}

/// Sums the aligned tracks block by block (they are equal length).
fn mix_blocks(
    files: &[PathBuf],
    out_len: usize,
    mut each: impl FnMut(&[f32]) -> Result<(), MergeError>,
) -> Result<(), MergeError> {
    let mut readers = files
        .iter()
        .map(|f| Ok(hound::WavReader::open(f)?.into_samples::<i32>()))
        .collect::<Result<Vec<_>, MergeError>>()?;
    let mut block = vec![0.0f32; BLOCK];
    let mut done = 0;
    while done < out_len {
        let n = BLOCK.min(out_len - done);
        block[..n].fill(0.0);
        for r in &mut readers {
            for slot in block[..n].iter_mut() {
                *slot += r.next().transpose()?.unwrap_or(0) as f32 / FULL_SCALE;
            }
        }
        each(&block[..n])?;
        done += n;
    }
    Ok(())
}

fn write_mix(
    files: &[PathBuf],
    dst: &Path,
    out_len: usize,
    opts: &Options,
) -> Result<Gain, MergeError> {
    let mut meter = Meter::default();
    mix_blocks(files, out_len, |b| {
        meter.add(b);
        Ok(())
    })?;
    let gain = meter.gain(opts.lufs, opts.true_peak);
    let factor = 10f32.powf(gain.gain_db as f32 / 20.0);
    let mut writer = hound::WavWriter::create(dst, spec())?;
    mix_blocks(files, out_len, |b| {
        for s in b {
            writer.write_sample(to_i24(s * factor))?;
        }
        Ok(())
    })?;
    writer.finalize()?;
    Ok(gain)
}

/// Audacity label track: `start<TAB>end<TAB>label`, seconds.
fn write_labels(host: &SessionManifest, dst: &Path) -> Result<(), MergeError> {
    let mut f = fs::File::create(dst)?;
    for m in &host.markers {
        let t = frames_s(m.at_frame as f64);
        let label = m.label.replace(['\t', '\n', '\r'], " ");
        writeln!(f, "{t:.6}\t{t:.6}\t{label}")?;
    }
    Ok(())
}

/// `teslim.part` becomes `teslim`; an earlier package is removed only after that.
fn replace_package(dir: &Path) -> Result<(), MergeError> {
    let (part, done, old) = (
        dir.join(PACKAGE_PART),
        dir.join(PACKAGE_DIR),
        dir.join(PACKAGE_OLD),
    );
    if old.exists() {
        fs::remove_dir_all(&old)?;
    }
    if done.exists() {
        fs::rename(&done, &old)?;
    }
    fs::rename(&part, &done)?;
    if old.exists() {
        fs::remove_dir_all(&old)?;
    }
    Ok(())
}

/// The take's video lanes and whose Mac each clip came from, for the program cut.
struct Cameras<'a> {
    clips: &'a [Clip],
    owners: &'a [usize],
    lanes: &'a [String],
}

impl Cameras<'_> {
    /// Lane of camera `index` on person `owner`'s Mac.
    fn lane(&self, owner: usize, index: u32) -> Option<usize> {
        let clip = self
            .clips
            .iter()
            .zip(self.owners)
            .find(|(c, o)| **o == owner && c.camera == index)?
            .0;
        self.lanes.iter().position(|l| *l == clip.label)
    }

    /// Speech in each written track decides the shots (see `program`).
    fn cut(
        &self,
        sources: &[Source],
        written: &[(usize, PathBuf)],
        layout: Option<&Layout>,
    ) -> Vec<Shot> {
        // One camera is not a cut: takes with a single lane get no program.
        if self.lanes.len() < 2 {
            return Vec::new();
        }
        let mut tracks = Vec::new();
        let mut close = Vec::new();
        for (si, path) in written {
            let s = &sources[*si];
            let camera = match (s.owner, layout) {
                (0, Some(l)) => l
                    .people
                    .iter()
                    .find(|p| p.track == s.track)
                    .and_then(|p| p.camera)
                    .and_then(|c| self.lane(0, c)),
                (owner, _) => self.lane(owner, 1),
            };
            let Ok(reader) = hound::WavReader::open(path) else {
                continue;
            };
            let samples = reader
                .into_samples::<i32>()
                .map(|x| x.map_or(0.0, |v| v as f32 / FULL_SCALE));
            tracks.push(levels(samples, SAMPLE_RATE));
            close.push(camera);
        }
        let wide = layout.and_then(Layout::wide).and_then(|i| self.lane(0, i));
        let spans = self.coverage();
        let covered = |lane: usize, w: usize| {
            let t = (w as f64 + 0.5) * WINDOW_S;
            spans[lane].iter().any(|(a, b)| t >= *a && t < *b)
        };
        cut(&speech(&tracks), WINDOW_S, &close, wide, &covered)
    }

    /// Package-time spans with footage, per lane.
    fn coverage(&self) -> Vec<Vec<(f64, f64)>> {
        self.lanes
            .iter()
            .map(|label| {
                self.clips
                    .iter()
                    .filter(|c| &c.label == label)
                    .map(|c| (c.start_s, c.start_s + c.duration_s))
                    .collect()
            })
            .collect()
    }
}

/// `label`, or `label (2)`, `label (3)` … when another camera already has it, so every
/// camera keeps its own lane (a guest named "Genel plan", two channels with one name).
fn unique_label(taken: &mut Vec<(String, (usize, u32))>, label: &str, key: (usize, u32)) -> String {
    let free = |name: &str, taken: &[(String, (usize, u32))]| {
        taken.iter().all(|(n, k)| n != name || *k == key)
    };
    let mut name = label.to_string();
    let mut n = 2;
    while !free(&name, taken) {
        name = format!("{label} ({n})");
        n += 1;
    }
    if !taken.iter().any(|(t, k)| *t == name && *k == key) {
        taken.push((name.clone(), key));
    }
    name
}
