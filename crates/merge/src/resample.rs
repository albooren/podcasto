//! Band-limited resampling onto the host timeline: windowed sinc, 32 taps, a polyphase
//! table with linear interpolation between phases.

use std::sync::OnceLock;

const HALF: i64 = 16;
const TAPS: usize = 32;
const PHASES: usize = 512;
/// Input kept behind the read position before the buffer is compacted.
const KEEP: usize = 1 << 16;

fn table() -> &'static Vec<[f32; TAPS]> {
    static TABLE: OnceLock<Vec<[f32; TAPS]>> = OnceLock::new();
    TABLE.get_or_init(|| {
        (0..=PHASES)
            .map(|p| {
                let phase = p as f64 / PHASES as f64;
                let mut row = [0.0f64; TAPS];
                for (t, w) in row.iter_mut().enumerate() {
                    // Tap t weighs input k + t − 15 for a position k + phase.
                    let x = (t as i64 - (HALF - 1)) as f64 - phase;
                    *w = sinc(x) * window(x);
                }
                let sum: f64 = row.iter().sum();
                row.map(|w| (w / sum) as f32)
            })
            .collect()
    })
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        let px = std::f64::consts::PI * x;
        px.sin() / px
    }
}

/// Blackman–Harris over [−16, 16].
fn window(x: f64) -> f64 {
    let z = (x + HALF as f64) / (2 * HALF) as f64;
    if !(0.0..=1.0).contains(&z) {
        return 0.0;
    }
    let t = 2.0 * std::f64::consts::PI * z;
    0.35875 - 0.48829 * t.cos() + 0.14128 * (2.0 * t).cos() - 0.01168 * (3.0 * t).cos()
}

/// Streams `out_len` output samples, where output `n` is the input at
/// `(n − offset) / ratio`; zero outside the input. A whole-frame offset with ratio 1
/// copies samples exactly.
pub fn render_into<I, F>(input: I, offset: f64, ratio: f64, out_len: usize, out: F)
where
    I: Iterator<Item = f32>,
    F: FnMut(f32),
{
    if ratio == 1.0 && offset.fract() == 0.0 {
        shift(input, offset as i64, out_len, out);
    } else {
        interpolate(input, offset, ratio, out_len, out);
    }
}

/// Collects [`render_into`].
pub fn render(input: &[f32], offset: f64, ratio: f64, out_len: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(out_len);
    render_into(input.iter().copied(), offset, ratio, out_len, |s| {
        out.push(s)
    });
    out
}

fn shift<I: Iterator<Item = f32>, F: FnMut(f32)>(
    input: I,
    offset: i64,
    out_len: usize,
    mut out: F,
) {
    let lead = offset.clamp(0, out_len as i64) as usize;
    let skip = (-offset).max(0) as usize;
    for _ in 0..lead {
        out(0.0);
    }
    let mut written = lead;
    for s in input.skip(skip).take(out_len - lead) {
        out(s);
        written += 1;
    }
    for _ in written..out_len {
        out(0.0);
    }
}

struct Window<I> {
    input: I,
    buf: Vec<f32>,
    /// Input index of `buf[0]`.
    base: i64,
    done: bool,
}

impl<I: Iterator<Item = f32>> Window<I> {
    /// The `TAPS` input samples starting at `first`, zero outside the input.
    fn taps(&mut self, first: i64) -> [f32; TAPS] {
        let last = first + TAPS as i64 - 1;
        // Far ahead of what is buffered: skip the input without keeping it.
        let end = self.base + self.buf.len() as i64;
        if first - end > KEEP as i64 && !self.done {
            let skip = (first - end) as usize;
            self.buf.clear();
            if self.input.nth(skip - 1).is_none() {
                self.done = true;
            }
            self.base = first;
        }
        while self.base + (self.buf.len() as i64) <= last && !self.done {
            match self.input.next() {
                Some(s) => self.buf.push(s),
                None => self.done = true,
            }
        }
        let mut out = [0.0f32; TAPS];
        let end = self.base + self.buf.len() as i64;
        let (from, to) = (first.max(self.base), (last + 1).min(end));
        if from < to {
            let src = &self.buf[(from - self.base) as usize..(to - self.base) as usize];
            out[(from - first) as usize..(to - first) as usize].copy_from_slice(src);
        }
        out
    }

    /// Drops input more than [`KEEP`] samples behind `i`.
    fn forget_before(&mut self, i: i64) {
        let behind = i - self.base;
        if behind > 2 * KEEP as i64 {
            let drop = (behind as usize - KEEP).min(self.buf.len());
            self.buf.drain(..drop);
            self.base += drop as i64;
        }
    }
}

fn interpolate<I, F>(input: I, offset: f64, ratio: f64, out_len: usize, mut out: F)
where
    I: Iterator<Item = f32>,
    F: FnMut(f32),
{
    let table = table();
    let mut w = Window {
        input,
        buf: Vec::new(),
        base: 0,
        done: false,
    };
    for n in 0..out_len {
        let u = (n as f64 - offset) / ratio;
        let k = u.floor() as i64;
        if k + HALF < 0 || (w.done && k - HALF >= w.base + w.buf.len() as i64) {
            out(0.0);
            continue;
        }
        let pos = (u - k as f64) * PHASES as f64;
        let p = (pos.floor() as usize).min(PHASES - 1);
        let mix = (pos - p as f64) as f32;
        let (lo, hi) = (&table[p], &table[p + 1]);
        let x = w.taps(k - (HALF - 1));
        let mut acc = 0.0f32;
        for t in 0..TAPS {
            acc += x[t] * (lo[t] + (hi[t] - lo[t]) * mix);
        }
        out(acc);
        w.forget_before(k - HALF);
    }
}
