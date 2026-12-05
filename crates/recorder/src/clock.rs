//! Monotonic host clock (keeps counting across sleep, never jumps with NTP).

use std::sync::OnceLock;

use mach2::mach_time::{mach_continuous_time, mach_timebase_info};

fn timebase() -> (u64, u64) {
    static TIMEBASE: OnceLock<(u64, u64)> = OnceLock::new();
    *TIMEBASE.get_or_init(|| {
        let mut info = mach_timebase_info { numer: 0, denom: 0 };
        // SAFETY: `info` is a valid, writable timebase struct for the duration of the call.
        let status = unsafe { mach_timebase_info(&mut info) };
        if status != 0 || info.denom == 0 {
            // Apple Silicon and Intel both report a valid timebase; 1/1 is the documented fallback.
            (1, 1)
        } else {
            (u64::from(info.numer), u64::from(info.denom))
        }
    })
}

/// Nanoseconds on `mach_absolute_time` (stops during sleep): the base of CoreAudio host
/// times and cpal's `StreamInstant`. Only for measuring how long ago such a time was.
pub fn absolute_now_ns() -> u64 {
    // SAFETY: `mach_absolute_time` has no preconditions.
    let ticks = unsafe { mach2::mach_time::mach_absolute_time() };
    let (numer, denom) = timebase();
    (u128::from(ticks) * u128::from(numer) / u128::from(denom)) as u64
}

/// Nanoseconds on the monotonic, sleep-inclusive host clock.
pub fn now_ns() -> u64 {
    // SAFETY: `mach_continuous_time` has no preconditions.
    let ticks = unsafe { mach_continuous_time() };
    let (numer, denom) = timebase();
    (u128::from(ticks) * u128::from(numer) / u128::from(denom)) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_is_monotonic_and_in_nanoseconds() {
        let a = now_ns();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let b = now_ns();
        let d = b - a;
        assert!((19_000_000..200_000_000).contains(&d), "{d}");
    }
}
