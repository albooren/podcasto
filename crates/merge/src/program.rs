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
/// Speech is at least this far above the track's own noise floor (its quiet windows).
const ABOVE_NOISE_DB: f64 = 12.0;
/// A track is speaking only within this many dB of the loudest track in that window, so
/// one speaker's bleed into the other microphones is not their speech.
const DOMINANCE_DB: f64 = 10.0;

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

/// Level (dBFS RMS) of each `WINDOW_S` window, read as a stream.
pub fn levels(samples: impl Iterator<Item = f32>, rate: u32) -> Vec<f64> {
    let n = ((f64::from(rate) * WINDOW_S).round() as usize).max(1);
    let mut out = Vec::new();
    let (mut power, mut count) = (0.0f64, 0usize);
    for s in samples {
        power += f64::from(s).powi(2);
        count += 1;
        if count == n {
            out.push(db(power / n as f64));
            (power, count) = (0.0, 0);
        }
    }
    if count > 0 {
        out.push(db(power / count as f64));
    }
    out
}

fn db(power: f64) -> f64 {
    10.0 * power.max(1e-12).log10()
}

/// Speech per window of one track on its own.
pub fn activity(samples: &[f32], rate: u32) -> Vec<bool> {
    speech(&[levels(samples.iter().copied(), rate)]).remove(0)
}

/// Speech per window of each track: above its own noise floor and -50 dBFS, and close to
/// the loudest track of that window. Pauses under 0.3 s are bridged; runs under 0.8 s
/// are dropped.
pub fn speech(levels: &[Vec<f64>]) -> Vec<Vec<bool>> {
    let len = levels.iter().map(Vec::len).max().unwrap_or(0);
    let loudest: Vec<f64> = (0..len)
        .map(|t| {
            levels
                .iter()
                .filter_map(|l| l.get(t).copied())
                .fold(f64::NEG_INFINITY, f64::max)
        })
        .collect();
    levels
        .iter()
        .map(|track| {
            let mut sorted = track.clone();
            sorted.sort_by(f64::total_cmp);
            let noise = sorted
                .get(((sorted.len().max(1) - 1) as f64 * 0.1).round() as usize)
                .copied()
                .unwrap_or(FLOOR_DB);
            let threshold = FLOOR_DB.max(noise + ABOVE_NOISE_DB);
            let mut active: Vec<bool> = track
                .iter()
                .zip(&loudest)
                .map(|(l, top)| *l > threshold && *l >= top - DOMINANCE_DB)
                .collect();
            fill_gaps(&mut active, (BRIDGE_S / WINDOW_S).round() as usize);
            drop_short(&mut active, (MIN_SPEECH_S / WINDOW_S).round() as usize);
            active
        })
        .collect()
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
/// lane, `wide` the wide shot's lane, `covered(lane, window)` whether that lane has
/// footage then (a lane without footage is never chosen; one running out is left at
/// once). Empty when no camera is ever available.
pub fn cut(
    active: &[Vec<bool>],
    window_s: f64,
    close: &[Option<usize>],
    wide: Option<usize>,
    covered: &dyn Fn(usize, usize) -> bool,
) -> Vec<Shot> {
    let len = active.iter().map(Vec::len).max().unwrap_or(0);
    let lanes: Vec<usize> = wide
        .into_iter()
        .chain(close.iter().flatten().copied())
        .collect();
    let speaking = |t: usize| -> Vec<usize> {
        (0..active.len())
            .filter(|p| active[*p].get(t).copied().unwrap_or(false))
            .collect()
    };
    let has = |lane: Option<usize>, t: usize| lane.filter(|l| covered(*l, t));
    // Any lane with footage now: the wide shot first.
    let fallback = |t: usize| lanes.iter().copied().find(|l| covered(*l, t));
    let mut shots: Vec<Shot> = Vec::new();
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
        let lasted = |since: Option<usize>| since.map_or(0.0, |s| (t - s) as f64 * window_s);
        let current = shots.last().map(|s| s.camera).filter(|c| covered(*c, t));
        let wide_now = has(wide, t);
        let desire = match now.as_slice() {
            [p] => has(close.get(*p).copied().flatten(), t)
                .or(wide_now)
                .or(current),
            [] if lasted(silence_since) >= SILENCE_S - 1e-9 => wide_now.or(current),
            [_, _, ..] if lasted(overlap_since) > OVERLAP_S + 1e-9 => wide_now.or(current),
            _ => current,
        }
        .or_else(|| fallback(t));
        let at = t as f64 * window_s;
        let Some(desire) = desire else {
            // No footage anywhere: end the current shot.
            if let Some(last) = shots.last_mut().filter(|s| s.end_s <= s.start_s) {
                last.end_s = at;
            }
            continue;
        };
        match shots.last_mut() {
            Some(last) if last.end_s > last.start_s => {
                // The previous shot was closed by a gap in the footage.
                shots.push(Shot {
                    start_s: at,
                    end_s: at,
                    camera: desire,
                });
            }
            Some(last) if last.camera == desire => {}
            Some(last) if current.is_some() && at - last.start_s < MIN_SHOT_S - 1e-9 => {}
            Some(last) => {
                last.end_s = at;
                shots.push(Shot {
                    start_s: at,
                    end_s: at,
                    camera: desire,
                });
            }
            None => shots.push(Shot {
                start_s: at,
                end_s: at,
                camera: desire,
            }),
        }
    }
    if let Some(last) = shots.last_mut().filter(|s| s.end_s <= s.start_s) {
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
