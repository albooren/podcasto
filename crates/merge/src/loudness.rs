//! Integrated loudness (BS.1770 / EBU R128) and true peak of the mixdown, and the gain
//! that meets a target without passing a true-peak ceiling.

use ebur128::{EbuR128, Mode};
use recorder::tracks::SAMPLE_RATE;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Gain {
    pub gain_db: f64,
    /// The true-peak ceiling, not the loudness target, set the gain.
    pub limited_by_peak: bool,
    /// After the gain; `None` for a silent mix.
    pub lufs_after: Option<f64>,
    pub true_peak_after_db: Option<f64>,
}

/// Measures a mono mix fed in blocks.
pub struct Meter(Option<EbuR128>);

impl Default for Meter {
    fn default() -> Self {
        Meter(EbuR128::new(1, SAMPLE_RATE, Mode::I | Mode::TRUE_PEAK).ok())
    }
}

impl Meter {
    pub fn add(&mut self, block: &[f32]) {
        if let Some(m) = &mut self.0
            && m.add_frames_f32(block).is_err()
        {
            self.0 = None;
        }
    }

    /// The gain for `target_lufs`, lowered if needed so the true peak stays at or below
    /// `max_true_peak_db`. A silent (or unmeasurable) mix gets 0 dB.
    pub fn gain(&self, target_lufs: f64, max_true_peak_db: f64) -> Gain {
        let measured = self.0.as_ref().and_then(|m| {
            let lufs = m.loudness_global().ok()?;
            let peak = m.true_peak(0).ok()?;
            (lufs.is_finite() && peak > 0.0).then(|| (lufs, 20.0 * peak.log10()))
        });
        let Some((lufs, peak_db)) = measured else {
            return Gain {
                gain_db: 0.0,
                limited_by_peak: false,
                lufs_after: None,
                true_peak_after_db: None,
            };
        };
        let (by_loudness, by_peak) = (target_lufs - lufs, max_true_peak_db - peak_db);
        let gain_db = by_loudness.min(by_peak);
        Gain {
            gain_db,
            limited_by_peak: by_peak < by_loudness,
            lufs_after: Some(lufs + gain_db),
            true_peak_after_db: Some(peak_db + gain_db),
        }
    }
}

/// [`Meter::gain`] for a whole mix in memory.
pub fn gain_for(target_lufs: f64, max_true_peak_db: f64, mix: &[f32]) -> Gain {
    let mut meter = Meter::default();
    meter.add(mix);
    meter.gain(target_lufs, max_true_peak_db)
}
