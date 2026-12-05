//! Sample conversion: f32 [-1, 1] to signed 24-bit, and deinterleaving.

const I24_MAX: f32 = 8_388_607.0;

/// Converts a float sample to signed 24-bit. Clips outside [-1, 1]; NaN becomes silence.
pub fn f32_to_i24(x: f32) -> i32 {
    if x.is_nan() {
        return 0;
    }
    (x.clamp(-1.0, 1.0) * I24_MAX).round() as i32
}

/// Splits interleaved frames into one 24-bit buffer per channel.
///
/// Each `out[c]` is cleared first. A trailing partial frame is ignored.
pub fn deinterleave_into(data: &[f32], channels: usize, out: &mut [Vec<i32>]) {
    for buf in out.iter_mut() {
        buf.clear();
    }
    if channels == 0 {
        return;
    }
    for frame in data.chunks_exact(channels) {
        for (buf, &sample) in out.iter_mut().zip(frame) {
            buf.push(f32_to_i24(sample));
        }
    }
}

/// Like [`deinterleave_into`] for frames `stride` samples wide, keeping only the samples
/// at `picks` (0-based positions in a frame), one output buffer per pick.
pub fn deinterleave_picked(data: &[f32], stride: usize, picks: &[usize], out: &mut [Vec<i32>]) {
    for buf in out.iter_mut() {
        buf.clear();
    }
    if stride == 0 {
        return;
    }
    for frame in data.chunks_exact(stride) {
        for (buf, &pick) in out.iter_mut().zip(picks) {
            buf.push(f32_to_i24(frame[pick]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_scale_positive() {
        assert_eq!(f32_to_i24(1.0), 8_388_607);
    }

    #[test]
    fn full_scale_negative() {
        assert_eq!(f32_to_i24(-1.0), -8_388_607);
    }

    #[test]
    fn half_scale_rounds() {
        assert_eq!(f32_to_i24(0.5), 4_194_304);
    }

    #[test]
    fn clips_out_of_range() {
        assert_eq!(f32_to_i24(1.7), 8_388_607);
        assert_eq!(f32_to_i24(-3.0), -8_388_607);
    }

    #[test]
    fn nan_is_silence() {
        assert_eq!(f32_to_i24(f32::NAN), 0);
    }

    #[test]
    fn deinterleaves_two_channels() {
        let mut out = vec![Vec::new(), Vec::new()];
        deinterleave_into(&[1.0, -1.0, 0.0, 0.5, 0.25], 2, &mut out);
        assert_eq!(out[0], vec![8_388_607, 0]);
        assert_eq!(out[1], vec![-8_388_607, 4_194_304]);
    }
}
