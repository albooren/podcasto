//! `podcasto`: list input devices, record every channel to its own WAV, repair after a
//! crash, merge a take with its guests' files.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use recorder::cpal_source::{CpalSource, list_input_devices};
use recorder::engine::{RecordConfig, Recorder, SessionSummary};
use recorder::manifest::SessionState;
use recorder::repair::{RECOVERED_REASON, repair_session};
use recorder::source::{AudioSource, SyntheticSource};
use recorder::tracks::SAMPLE_RATE;

#[derive(Parser)]
#[command(
    name = "podcasto",
    version,
    about = "Podcasto local multi-track recorder"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List audio input devices
    Devices,
    /// Record every input channel to its own 48 kHz / 24-bit WAV
    Record {
        /// Session directory to create (must not exist or be empty)
        #[arg(long)]
        out: PathBuf,
        /// Input device name or part of it (default: system input)
        #[arg(long, conflicts_with = "synthetic")]
        device: Option<String>,
        /// Record the built-in test tone with this many channels instead of a device
        #[arg(long, value_name = "CHANNELS", value_parser = clap::value_parser!(u16).range(1..))]
        synthetic: Option<u16>,
        /// Comma-separated track labels, one per channel
        #[arg(long, value_delimiter = ',')]
        labels: Vec<String>,
        /// Stop after this many seconds (default: until Ctrl-C)
        #[arg(long, value_name = "SECONDS", value_parser = parse_seconds)]
        duration: Option<Duration>,
        /// Keep recording even if the input delivers only digital silence
        #[arg(long)]
        allow_silence: bool,
    },
    /// Make every track readable again after an unclean shutdown
    Repair {
        /// Session directory
        session_dir: PathBuf,
    },
    /// Align guest takes (konuklar/) to the host's and write the delivery package (teslim/)
    Merge {
        /// The host's session directory
        session_dir: PathBuf,
        /// Integrated loudness target of the mixdown, LUFS
        #[arg(long, default_value_t = -16.0, allow_negative_numbers = true)]
        lufs: f64,
        /// True-peak ceiling of the mixdown, dBTP
        #[arg(long, default_value_t = -1.0, allow_negative_numbers = true)]
        true_peak: f64,
    },
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(1)
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    match cli.command {
        Command::Devices => devices(),
        Command::Record {
            out,
            device,
            synthetic,
            labels,
            duration,
            allow_silence,
        } => record(RecordArgs {
            out,
            device,
            synthetic,
            labels,
            duration,
            allow_silence,
        }),
        Command::Repair { session_dir } => repair(&session_dir),
        Command::Merge {
            session_dir,
            lufs,
            true_peak,
        } => merge_take(&session_dir, merge::Options { lufs, true_peak }),
    }
}

fn devices() -> Result<ExitCode> {
    for d in list_input_devices()? {
        let mark = if d.is_default { '*' } else { ' ' };
        if let Some(reason) = &d.unavailable {
            println!("{mark} {}  unavailable: {reason}", d.name);
            continue;
        }
        let rates = d
            .sample_rates
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        println!("{mark} {}  {} ch  {rates} Hz", d.name, d.max_channels);
    }
    Ok(ExitCode::SUCCESS)
}

fn format_duration(frames: u64) -> String {
    let ms = frames * 1000 / u64::from(SAMPLE_RATE);
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

fn state_name(state: SessionState) -> &'static str {
    match state {
        SessionState::Recording => "recording",
        SessionState::Finished => "finished",
        SessionState::Failed => "failed",
    }
}

fn parse_seconds(value: &str) -> Result<Duration, String> {
    let secs: f64 = value
        .parse()
        .map_err(|_| format!("\"{value}\" is not a number of seconds"))?;
    if !secs.is_finite() || secs <= 0.0 {
        return Err(format!(
            "duration must be a positive number of seconds, got {value}"
        ));
    }
    Duration::try_from_secs_f64(secs).map_err(|e| e.to_string())
}

struct RecordArgs {
    out: PathBuf,
    device: Option<String>,
    synthetic: Option<u16>,
    labels: Vec<String>,
    duration: Option<Duration>,
    allow_silence: bool,
}

fn record(args: RecordArgs) -> Result<ExitCode> {
    let RecordArgs {
        out,
        device,
        synthetic,
        labels,
        duration,
        allow_silence,
    } = args;
    let source: Box<dyn AudioSource> = match synthetic {
        Some(channels) => Box::new(SyntheticSource::new(channels)),
        None => Box::new(CpalSource::open(device.as_deref())?),
    };
    let channels = source.channels();
    let name = source.device_name();
    let labels = labels
        .into_iter()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    let cfg = RecordConfig {
        out_dir: out.clone(),
        labels,
        silence_timeout: if allow_silence {
            None
        } else {
            RecordConfig::default().silence_timeout
        },
        ..RecordConfig::default()
    };

    let interrupted = Arc::new(AtomicBool::new(false));
    {
        let flag = Arc::clone(&interrupted);
        let dir = out.clone();
        ctrlc::set_handler(move || {
            if note_interrupt(&flag) {
                eprintln!(
                    "\nInterrupted again: exiting without finalizing. Run `podcasto repair \"{}\"` to recover the tracks.",
                    dir.display()
                );
                std::process::exit(130);
            }
        })
        .context("installing Ctrl-C handler")?;
    }
    let recorder = Recorder::start(source, cfg)?;
    println!(
        "Recording {channels} channels from \"{name}\" to {} — Ctrl-C to stop",
        out.display()
    );
    let started = Instant::now();
    while !interrupted.load(Ordering::Acquire)
        && recorder.is_running()
        && duration.is_none_or(|l| started.elapsed() < l)
    {
        thread::sleep(Duration::from_millis(20));
    }
    let summary = recorder.stop()?;
    print_summary(&summary);
    Ok(match summary.state {
        SessionState::Failed => ExitCode::from(2),
        _ => ExitCode::SUCCESS,
    })
}

/// Records an interrupt; true when one was already pending (the user asked twice).
fn note_interrupt(flag: &AtomicBool) -> bool {
    flag.swap(true, Ordering::AcqRel)
}

fn print_summary(s: &SessionSummary) {
    println!(
        "Recorded {}, {} frames, {} dropped, state {}",
        format_duration(s.frames_written),
        s.frames_written,
        s.dropped_frames,
        state_name(s.state)
    );
    if let Some(reason) = &s.stop_reason {
        println!("Stop reason: {reason}");
    }
    if let Some(err) = &s.manifest_error {
        eprintln!(
            "warning: session.json could not be updated ({err}); the tracks are complete, run `podcasto repair` on the session to rewrite it"
        );
    }
}

fn file_label(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn repair(dir: &Path) -> Result<ExitCode> {
    let result = repair_session(dir)?;
    for track in &result.tracks {
        let name = file_label(&track.file);
        if let Some(error) = &track.error {
            eprintln!("{name}: error: {error}");
        } else if track.changed {
            println!(
                "{name}: {} → {} frames",
                track.header_frames, track.recovered_frames
            );
        } else {
            println!("{name}: ok");
        }
    }
    for track in &result.tracks {
        if let Some(frames) = track.trimmed_to {
            println!(
                "{}: trimmed {} → {frames} frames to align tracks",
                file_label(&track.file),
                track.recovered_frames
            );
        }
    }
    match result.state {
        Some(SessionState::Failed) => println!("session.json: marked failed ({RECOVERED_REASON})"),
        Some(SessionState::Finished) => {
            println!("session.json: tracks were complete, marked finished")
        }
        _ => {}
    }
    Ok(if result.failures > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn merge_take(dir: &Path, opts: merge::Options) -> Result<ExitCode> {
    let report = merge::merge(dir, &opts)?;
    for s in &report.sources {
        let uncertainty = s
            .uncertainty_ms
            .map_or_else(|| "unknown".to_string(), |u| format!("±{u:.1} ms"));
        println!(
            "{}: {}  offset {:+.1} ms, drift {:+.1} ppm, {:?} ({uncertainty})",
            s.file, s.person, s.offset_ms, s.drift_ppm, s.confidence
        );
    }
    for p in &report.problems {
        eprintln!("left out: {p}");
    }
    let l = &report.loudness;
    match l.lufs_after {
        Some(lufs) => println!(
            "karisim.wav: {lufs:.1} LUFS, {:.1} dBTP (gain {:+.1} dB{})",
            l.true_peak_after_db.unwrap_or(f64::NEG_INFINITY),
            l.gain_db,
            if l.limited_by_peak {
                ", limited by true peak"
            } else {
                ""
            }
        ),
        None => println!("karisim.wav: silent"),
    }
    println!("package: {}", report.dir.display());
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_interrupt_forces_exit() {
        let flag = AtomicBool::new(false);
        assert!(!note_interrupt(&flag), "first Ctrl-C must stop cleanly");
        assert!(flag.load(Ordering::Acquire));
        assert!(note_interrupt(&flag), "second Ctrl-C must force exit");
    }
}
