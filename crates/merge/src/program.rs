//! The automatic program cut: who is speaking decides which camera the program shows.
//!
//! Speech comes from each person's aligned track, so it is in package time. The rules are
//! the UX doc's: a speaker for at least 0.8 s gets their close-up, two people speaking
//! for over a second or two seconds of silence go to the wide shot, and no shot is
//! shorter than 2.5 s.

use serde::Serialize;

/// Length of one activity window, seconds.
pub const WINDOW_S: f64 = 0.05;
/// Speech shorter than this is ignored ("hı hı", a laugh).
pub const MIN_SPEECH_S: f64 = 0.8;
/// Pauses shorter than this inside speech do not end it.
const BRIDGE_S: f64 = 0.3;
/// Two people speaking for longer than this go to the wide shot.
pub const OVERLAP_S: f64 = 1.0;
/// Silence this long goes to the wide shot.
pub const SILENCE_S: f64 = 2.0;
/// Shortest shot.
pub const MIN_SHOT_S: f64 = 2.5;
/// Windows quieter than this are never speech.
const FLOOR_DB: f64 = -50.0;
/// Speech is within this many dB of the track's loud windows.
const BELOW_LOUD_DB: f64 = 20.0;

/// One shot of the program: `camera` indexes the timeline's video lanes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shot {
    pub start_s: f64,
    pub end_s: f64,
    pub camera: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProgramShare {
    pub label: String,
    pub seconds: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProgramReport {
    pub cuts: usize,
    pub shots: Vec<ProgramShare>,
}

/// Speech per `WINDOW_S` window of one track.
pub fn activity(samples: &[f32], rate: u32) -> Vec<bool> {
    let n = ((f64::from(rate) * WINDOW_S).round() as usize).max(1);
    let levels: Vec<f64> = samples
        .chunks(n)
        .map(|w| {
            let power = w.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / w.len() as f64;
            10.0 * power.max(1e-12).log10()
        })
        .collect();
    if levels.is_empty() {
        return Vec::new();
    }
    let mut sorted = levels.clone();
    sorted.sort_by(f64::total_cmp);
    let loud = sorted[((sorted.len() - 1) as f64 * 0.9).round() as usize];
    let threshold = FLOOR_DB.max(loud - BELOW_LOUD_DB);
    let mut active: Vec<bool> = levels.iter().map(|l| *l > threshold).collect();
    fill_gaps(&mut active, (BRIDGE_S / WINDOW_S).round() as usize);
    drop_short(&mut active, (MIN_SPEECH_S / WINDOW_S).round() as usize);
    active
}

/// Runs of `value` as `(start, end)` window indices.
fn runs(v: &[bool], value: bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < v.len() {
        if v[i] == value {
            let start = i;
            while i < v.len() && v[i] == value {
                i += 1;
            }
            out.push((start, i));
        } else {
            i += 1;
        }
    }
    out
}

fn fill_gaps(v: &mut [bool], max: usize) {
    for (a, b) in runs(v, false) {
        if a > 0 && b < v.len() && b - a < max {
            v[a..b].fill(true);
        }
    }
}

fn drop_short(v: &mut [bool], min: usize) {
    for (a, b) in runs(v, true) {
        if b - a < min {
            v[a..b].fill(false);
        }
    }
}

/// The program cut. `active[p]` is person p's speech per window, `close[p]` their camera
/// lane, `wide` the wide shot's lane. Empty when no person and no wide shot has a camera.
pub fn cut(
    active: &[Vec<bool>],
    window_s: f64,
    close: &[Option<usize>],
    wide: Option<usize>,
) -> Vec<Shot> {
    let len = active.iter().map(Vec::len).max().unwrap_or(0);
    let Some(first) = wide.or_else(|| close.iter().flatten().next().copied()) else {
        return Vec::new();
    };
    let speaking = |t: usize| -> Vec<usize> {
        (0..active.len())
            .filter(|p| active[*p].get(t).copied().unwrap_or(false))
            .collect()
    };
    let solo =
        |p: usize, current: usize| close.get(p).copied().flatten().or(wide).unwrap_or(current);
    let initial = match speaking(0).as_slice() {
        [p] => solo(*p, first),
        _ => first,
    };
    let mut shots = vec![Shot {
        start_s: 0.0,
        end_s: 0.0,
        camera: initial,
    }];
    let (mut overlap_since, mut silence_since) = (None, Some(0usize));
    for t in 0..len {
        let now = speaking(t);
        overlap_since = if now.len() >= 2 {
            overlap_since.or(Some(t))
        } else {
            None
        };
        silence_since = if now.is_empty() {
            silence_since.or(Some(t))
        } else {
            None
        };
        let current = shots.last().map_or(initial, |s| s.camera);
        let lasted = |since: Option<usize>| since.map_or(0.0, |s| (t - s) as f64 * window_s);
        let desire = match now.as_slice() {
            [p] => solo(*p, current),
            [] if lasted(silence_since) >= SILENCE_S - 1e-9 => wide.unwrap_or(current),
            [_, _, ..] if lasted(overlap_since) > OVERLAP_S + 1e-9 => wide.unwrap_or(current),
            _ => current,
        };
        let at = t as f64 * window_s;
        let shot_start = shots.last().map_or(0.0, |s| s.start_s);
        if desire != current && at - shot_start >= MIN_SHOT_S - 1e-9 {
            if let Some(last) = shots.last_mut() {
                last.end_s = at;
            }
            shots.push(Shot {
                start_s: at,
                end_s: at,
                camera: desire,
            });
        }
    }
    if let Some(last) = shots.last_mut() {
        last.end_s = len as f64 * window_s;
    }
    shots.retain(|s| s.end_s > s.start_s);
    shots
}

/// Per-lane screen time and the number of cuts.
pub fn summary(shots: &[Shot], labels: &[String]) -> ProgramReport {
    let mut shares: Vec<ProgramShare> = Vec::new();
    for s in shots {
        let label = labels.get(s.camera).cloned().unwrap_or_default();
        match shares.iter_mut().find(|x| x.label == label) {
            Some(x) => x.seconds += s.end_s - s.start_s,
            None => shares.push(ProgramShare {
                label,
                seconds: s.end_s - s.start_s,
            }),
        }
    }
    ProgramReport {
        cuts: shots.len().saturating_sub(1),
        shots: shares,
    }
}

/// `gecisler.txt`: one line per shot, `HH:MM:SS.mmm<TAB>lane`.
pub fn cut_list(shots: &[Shot], labels: &[String]) -> String {
    shots
        .iter()
        .map(|s| {
            let ms = (s.start_s * 1000.0).round() as u64;
            format!(
                "{:02}:{:02}:{:02}.{:03}\t{}\n",
                ms / 3_600_000,
                ms / 60_000 % 60,
                ms / 1000 % 60,
                ms % 1000,
                labels.get(s.camera).map_or("", String::as_str)
            )
        })
        .collect()
}
