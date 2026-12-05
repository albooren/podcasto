//! One mono 48 kHz / 24-bit WAV per input channel.

use std::fs::{File, OpenOptions};
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::RecorderError;
use crate::convert::deinterleave_picked;
use crate::repair::{lock_exclusive, trim_wav};

/// Session sample rate; every track is written at this rate.
pub const SAMPLE_RATE: u32 = 48_000;
/// Session bit depth (signed integer PCM).
pub const BIT_DEPTH: u16 = 24;
/// Most frames a mono 24-bit WAV can hold: its data size is a 32-bit field (≈ 8 h 17 min).
pub const MAX_WAV_FRAMES: u64 = (u32::MAX as u64 - 4096) / 3;

/// One input channel and the file it is recorded to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackSpec {
    /// 1-based input channel number.
    pub index: u16,
    pub label: String,
    pub file_name: String,
}

/// Lowercase ASCII for a letter or digit, Turkish letters transliterated; `None` otherwise.
fn slug_char(c: char) -> Option<char> {
    Some(match c {
        'ç' | 'Ç' => 'c',
        'ğ' | 'Ğ' => 'g',
        'ı' | 'İ' | 'î' | 'Î' => 'i',
        'ö' | 'Ö' => 'o',
        'ş' | 'Ş' => 's',
        'ü' | 'Ü' | 'û' | 'Û' => 'u',
        'â' | 'Â' => 'a',
        c if c.is_ascii_alphanumeric() => c.to_ascii_lowercase(),
        _ => return None,
    })
}

/// `track-01-<slug>.wav`: ASCII letters and digits kept lowercase, Turkish letters
/// transliterated (ç→c, ğ→g, ı/İ→i, ö→o, ş→s, ü→u), anything else becomes one `-`
/// between words; a label without letters or digits becomes `ch`.
pub fn track_file_name(index: u16, label: &str) -> String {
    let mut slug = String::new();
    for c in label.chars() {
        match slug_char(c) {
            Some(c) => slug.push(c),
            None if !slug.is_empty() && !slug.ends_with('-') => slug.push('-'),
            None => {}
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        slug = "ch".to_string();
    }
    format!("track-{index:02}-{slug}.wav")
}

type Writer = hound::WavWriter<BufWriter<File>>;

/// The open WAV writers of one recording, one per channel.
pub struct TrackSet {
    writers: Vec<Writer>,
    paths: Vec<PathBuf>,
    scratch: Vec<Vec<i32>>,
    /// Samples per incoming frame (the input's channel count).
    stride: usize,
    /// Position in an incoming frame of each track's channel.
    picks: Vec<usize>,
    frames_written: u64,
}

impl TrackSet {
    /// Creates every track file and locks it against `repair` while recording; fails
    /// without touching anything if one already exists.
    pub fn create(dir: &Path, specs: &[TrackSpec]) -> Result<TrackSet, RecorderError> {
        Self::create_for_input(dir, specs, specs.len())
    }

    /// Like [`TrackSet::create`] for an input `input_channels` wide, of which only the
    /// channels named by the specs' `index` are written.
    pub fn create_for_input(
        dir: &Path,
        specs: &[TrackSpec],
        input_channels: usize,
    ) -> Result<TrackSet, RecorderError> {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: SAMPLE_RATE,
            bits_per_sample: BIT_DEPTH,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writers = Vec::with_capacity(specs.len());
        let mut paths = Vec::with_capacity(specs.len());
        for track in specs {
            let path = dir.join(&track.file_name);
            let file = OpenOptions::new()
                .write(true)
                .read(true)
                .create_new(true)
                .open(&path)?;
            lock_exclusive(&file, &path)?;
            writers.push(hound::WavWriter::new(BufWriter::new(file), spec)?);
            paths.push(path);
        }
        Ok(TrackSet {
            scratch: vec![Vec::new(); writers.len()],
            stride: input_channels,
            picks: specs.iter().map(|s| usize::from(s.index) - 1).collect(),
            writers,
            paths,
            frames_written: 0,
        })
    }

    /// Writes interleaved frames (one sample per input channel per frame).
    pub fn write_interleaved(&mut self, data: &[f32]) -> Result<(), RecorderError> {
        let stride = self.stride;
        if stride == 0 || self.writers.is_empty() {
            return Ok(());
        }
        deinterleave_picked(data, stride, &self.picks, &mut self.scratch);
        for (writer, samples) in self.writers.iter_mut().zip(&self.scratch) {
            for &s in samples {
                writer.write_sample(s)?;
            }
        }
        self.frames_written += (data.len() / stride) as u64;
        Ok(())
    }

    /// Appends `frames` frames of digital silence to every track.
    pub fn write_silence(&mut self, frames: u64) -> Result<(), RecorderError> {
        for writer in &mut self.writers {
            for _ in 0..frames {
                writer.write_sample(0i32)?;
            }
        }
        self.frames_written += frames;
        Ok(())
    }

    /// Pushes buffered data to disk and rewrites every header to the current length.
    pub fn flush(&mut self) -> Result<(), RecorderError> {
        for writer in &mut self.writers {
            writer.flush()?;
        }
        Ok(())
    }

    /// Finalizes every file, then trims any track that got ahead of the others (an I/O
    /// error part-way through a batch) so all tracks end on the same frame. All writers
    /// are finalized even if one fails; the first error is returned.
    pub fn finalize(self) -> Result<(), RecorderError> {
        let shortest = self.writers.iter().map(Writer::len).min().unwrap_or(0);
        let mut first_err: Option<RecorderError> = None;
        let mut ahead = Vec::new();
        for (writer, path) in self.writers.into_iter().zip(self.paths) {
            let len = writer.len();
            match writer.finalize() {
                Ok(()) if len > shortest => ahead.push(path),
                Ok(()) => {}
                Err(e) => {
                    first_err.get_or_insert(e.into());
                }
            }
        }
        for path in ahead {
            if let Err(e) = trim_wav(&path, u64::from(shortest)) {
                first_err.get_or_insert(e);
            }
        }
        first_err.map_or(Ok(()), Err)
    }

    /// Frames written per track so far.
    pub fn frames_written(&self) -> u64 {
        self.frames_written
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::Path;

    pub(crate) fn temp_dir() -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix("podcasto test ")
            .tempdir()
            .unwrap()
    }

    pub(crate) fn specs(labels: &[&str]) -> Vec<TrackSpec> {
        labels
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let index = i as u16 + 1;
                TrackSpec {
                    index,
                    label: l.to_string(),
                    file_name: track_file_name(index, l),
                }
            })
            .collect()
    }

    fn read_all(path: &Path) -> (hound::WavSpec, Vec<i32>) {
        let mut r = hound::WavReader::open(path).unwrap();
        let spec = r.spec();
        (spec, r.samples::<i32>().map(Result::unwrap).collect())
    }

    #[test]
    fn file_names() {
        assert_eq!(track_file_name(1, "Sen"), "track-01-sen.wav");
        assert_eq!(track_file_name(12, "Deniz Ö."), "track-12-deniz-o.wav");
        assert_eq!(track_file_name(3, "  "), "track-03-ch.wav");
    }

    #[test]
    fn turkish_labels_are_transliterated() {
        assert_eq!(track_file_name(1, "Çağrı"), "track-01-cagri.wav");
        assert_eq!(track_file_name(2, "  Şule!  "), "track-02-sule.wav");
        assert_eq!(track_file_name(3, "İLKER Işık"), "track-03-ilker-isik.wav");
        assert_eq!(
            track_file_name(4, "Gönül & Ümit"),
            "track-04-gonul-umit.wav"
        );
        assert_eq!(track_file_name(5, "-?-"), "track-05-ch.wav");
    }

    #[test]
    fn finalize_trims_tracks_to_equal_length() {
        let dir = temp_dir();
        let specs = specs(&["a", "b"]);
        let mut set = TrackSet::create(dir.path(), &specs).unwrap();
        set.write_interleaved(&vec![0.5; 480 * 2]).unwrap();
        // An I/O error part-way through a batch leaves the first track ahead.
        for _ in 0..100 {
            set.writers[0].write_sample(7i32).unwrap();
        }
        set.finalize().unwrap();
        assert_eq!(read_all(&dir.path().join(&specs[0].file_name)).1.len(), 480);
        assert_eq!(read_all(&dir.path().join(&specs[1].file_name)).1.len(), 480);
    }

    #[test]
    fn open_tracks_are_locked() {
        let dir = temp_dir();
        let specs = specs(&["a"]);
        let set = TrackSet::create(dir.path(), &specs).unwrap();
        let other = File::open(dir.path().join(&specs[0].file_name)).unwrap();
        assert!(other.try_lock().is_err());
        set.finalize().unwrap();
        assert!(other.try_lock().is_ok());
    }

    #[test]
    fn writes_one_mono_file_per_channel() {
        let dir = temp_dir();
        let specs = specs(&["a", "b"]);
        let mut set = TrackSet::create(dir.path(), &specs).unwrap();
        let frame = [0.5f32, -0.25];
        let data: Vec<f32> = frame.iter().copied().cycle().take(480 * 2).collect();
        set.write_interleaved(&data).unwrap();
        assert_eq!(set.frames_written(), 480);
        set.finalize().unwrap();

        let (spec, a) = read_all(&dir.path().join(&specs[0].file_name));
        assert_eq!(
            (spec.channels, spec.sample_rate, spec.bits_per_sample),
            (1, 48_000, 24)
        );
        assert_eq!(spec.sample_format, hound::SampleFormat::Int);
        assert_eq!(a.len(), 480);
        assert!(a.iter().all(|&s| s == 4_194_304));
        let (_, b) = read_all(&dir.path().join(&specs[1].file_name));
        assert!(b.len() == 480 && b.iter().all(|&s| s == -2_097_152));
    }

    #[test]
    fn create_fails_if_file_exists() {
        let dir = temp_dir();
        let specs = specs(&["a"]);
        std::fs::write(dir.path().join(&specs[0].file_name), b"keep").unwrap();
        assert!(TrackSet::create(dir.path(), &specs).is_err());
        assert_eq!(
            std::fs::read(dir.path().join(&specs[0].file_name)).unwrap(),
            b"keep"
        );
    }
}
