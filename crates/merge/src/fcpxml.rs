//! `proje.fcpxml`: the aligned WAVs and the video segments on one timeline, for Final
//! Cut Pro and DaVinci Resolve. Media is referenced where it lies (no copies). Every
//! time is a whole number of sequence frames.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

use crate::program::Shot;
use crate::video::Clip;

/// Video lane names in timeline order (one lane per camera).
pub fn lanes(video: &[Clip]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in video {
        if !out.contains(&c.label) {
            out.push(c.label.clone());
        }
    }
    out
}

/// The program's inputs: the cut over `video`'s lanes and the mix it plays under.
pub struct Program<'a> {
    pub shots: &'a [Shot],
    pub mix: &'a Path,
}

/// One aligned WAV of the package (starts at 0, as long as the package).
pub struct AudioClip<'a> {
    pub name: &'a str,
    pub path: &'a Path,
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// `file://` URL with every byte outside the unreserved set and `/` percent-encoded.
pub fn file_url(path: &Path) -> String {
    let mut out = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

struct Grid(i64);

impl Grid {
    fn frames(&self, seconds: f64) -> i64 {
        (seconds * self.0 as f64).round() as i64
    }
    fn t(&self, frames: i64) -> String {
        if frames == 0 {
            "0s".into()
        } else {
            format!("{frames}/{}s", self.0)
        }
    }
}

pub fn write(
    path: &Path,
    title: &str,
    length_s: f64,
    audio: &[AudioClip],
    video: &[Clip],
    program: Option<Program>,
) -> io::Result<()> {
    let fps = video
        .first()
        .map(|c| c.fps.round() as i64)
        .filter(|f| *f > 0)
        .unwrap_or(30);
    let grid = Grid(fps);
    let (w, h) = video
        .first()
        .map(|c| (c.width, c.height))
        .filter(|(w, h)| *w > 0 && *h > 0)
        .unwrap_or((1920, 1080));
    let total = grid.frames(length_s);
    let mut res = String::new();
    let mut lanes = String::new();
    let _ = writeln!(
        res,
        r#"    <format id="f0" frameDuration="1/{fps}s" width="{w}" height="{h}"/>"#
    );
    for (i, a) in audio.iter().enumerate() {
        let id = format!("a{}", i + 1);
        let _ = writeln!(
            res,
            r#"    <asset id="{id}" name="{n}" start="0s" duration="{d}" hasAudio="1" audioSources="1" audioChannels="1" audioRate="48000"><media-rep kind="original-media" src="{u}"/></asset>"#,
            n = escape(a.name),
            d = grid.t(total),
            u = escape(&file_url(a.path)),
        );
        let _ = writeln!(
            lanes,
            r#"          <asset-clip ref="{id}" lane="-{l}" offset="0s" name="{n}" duration="{d}" audioRole="dialogue"/>"#,
            l = i + 1,
            n = escape(a.name),
            d = grid.t(total),
        );
    }
    let names = self::lanes(video);
    for (i, c) in video.iter().enumerate() {
        let lane = names
            .iter()
            .position(|p| *p == c.label)
            .map_or(1, |k| k + 1);
        let id = format!("v{}", i + 1);
        let fid = format!("f{}", i + 1);
        let media = grid.frames(c.duration_s);
        let mut start = grid.frames(c.start_s);
        let mut trim = 0;
        if start < 0 {
            trim = -start;
            start = 0;
        }
        let duration = (media - trim).min(total - start);
        let name = format!(
            "{} {}",
            c.label,
            c.path.file_name().unwrap_or_default().to_string_lossy()
        );
        let _ = writeln!(
            res,
            r#"    <format id="{fid}" frameDuration="1/{f}s" width="{cw}" height="{ch}"/>"#,
            f = c.fps.round().max(1.0) as i64,
            cw = c.width.max(1),
            ch = c.height.max(1),
        );
        let _ = writeln!(
            res,
            r#"    <asset id="{id}" name="{n}" start="0s" duration="{d}" hasVideo="1" format="{fid}"><media-rep kind="original-media" src="{u}"/></asset>"#,
            n = escape(&name),
            d = grid.t(media),
            u = escape(&file_url(&c.path)),
        );
        if duration <= 0 {
            continue;
        }
        let start_attr = if trim > 0 {
            format!(r#" start="{}""#, grid.t(trim))
        } else {
            String::new()
        };
        let _ = writeln!(
            lanes,
            r#"          <asset-clip ref="{id}" lane="{lane}" offset="{o}" name="{n}"{start_attr} duration="{d}"/>"#,
            o = grid.t(start),
            n = escape(&name),
            d = grid.t(duration),
        );
    }
    let mut projects = project(&escape(title), &grid.t(total), &lanes);
    if let Some(p) = program {
        let _ = writeln!(
            res,
            r#"    <asset id="m" name="karisim" start="0s" duration="{d}" hasAudio="1" audioSources="1" audioChannels="1" audioRate="48000"><media-rep kind="original-media" src="{u}"/></asset>"#,
            d = grid.t(total),
            u = escape(&file_url(p.mix)),
        );
        let mut cut = String::new();
        let _ = writeln!(
            cut,
            r#"          <asset-clip ref="m" lane="-1" offset="0s" name="karisim" duration="{}" audioRole="dialogue"/>"#,
            grid.t(total)
        );
        for shot in p.shots {
            program_pieces(&mut cut, &grid, shot, &names, video, total);
        }
        projects += &project("Program (otomatik)", &grid.t(total), &cut);
    }
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fcpxml>
<fcpxml version="1.10">
  <resources>
{res}  </resources>
  <library>
    <event name="Podcasto">
{projects}    </event>
  </library>
</fcpxml>
"#
    );
    fs::write(path, xml)
}

fn project(name: &str, duration: &str, lanes: &str) -> String {
    format!(
        r#"      <project name="{name}">
        <sequence format="f0" duration="{duration}" tcStart="0s" tcFormat="NDF" audioLayout="mono" audioRate="48k">
          <spine>
            <gap name="Podcasto" offset="0s" start="0s" duration="{duration}">
{lanes}            </gap>
          </spine>
        </sequence>
      </project>
"#
    )
}

/// The parts of one shot's camera that cover the shot, on lane 1.
fn program_pieces(
    out: &mut String,
    grid: &Grid,
    shot: &Shot,
    names: &[String],
    video: &[Clip],
    total: i64,
) {
    let Some(label) = names.get(shot.camera) else {
        return;
    };
    let (from, to) = (
        grid.frames(shot.start_s),
        grid.frames(shot.end_s).min(total),
    );
    for (i, c) in video.iter().enumerate().filter(|(_, c)| &c.label == label) {
        let c_from = grid.frames(c.start_s);
        let c_to = c_from + grid.frames(c.duration_s);
        let (a, b) = (from.max(c_from).max(0), to.min(c_to));
        if b <= a {
            continue;
        }
        let _ = writeln!(
            out,
            r#"          <asset-clip ref="v{id}" lane="1" offset="{o}" name="{n}" start="{s}" duration="{d}"/>"#,
            id = i + 1,
            o = grid.t(a),
            n = escape(label),
            s = grid.t(a - c_from),
            d = grid.t(b - a),
        );
    }
}
