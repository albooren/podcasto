//! Free space on the volume that holds a session, for the "disk time left" display.

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::RecorderError;
use crate::tracks::{BIT_DEPTH, SAMPLE_RATE};

/// Bytes available to this user on the volume holding `path` (or its nearest existing
/// ancestor, so a session folder that does not exist yet can be checked).
pub fn free_bytes(path: &Path) -> Result<u64, RecorderError> {
    let existing = path.ancestors().find(|p| p.exists()).ok_or_else(|| {
        std::io::Error::other(format!("{} has no existing ancestor", path.display()))
    })?;
    let c_path = CString::new(existing.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::other("path contains a NUL byte"))?;
    // SAFETY: statvfs only writes into the zeroed struct we own; the path is NUL-terminated.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(u64::from(stat.f_bavail).saturating_mul(stat.f_frsize))
}

/// Whole seconds of recording that fit in `free_bytes` for `channels` 24-bit tracks.
pub fn seconds_left(free_bytes: u64, channels: u16) -> u64 {
    let bytes_per_second = u64::from(channels) * u64::from(BIT_DEPTH / 8) * u64::from(SAMPLE_RATE);
    free_bytes.checked_div(bytes_per_second).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_left_math() {
        assert_eq!(seconds_left(288_000, 2), 1);
        assert_eq!(seconds_left(287_999, 2), 0);
        assert_eq!(seconds_left(1_000_000, 0), 0);
    }

    #[test]
    fn free_bytes_of_temp_dir_is_positive() {
        let dir = tempfile::tempdir().unwrap();
        assert!(free_bytes(dir.path()).unwrap() > 0);
    }

    #[test]
    fn free_bytes_uses_existing_ancestor() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("not yet").join("created");
        assert_eq!(
            free_bytes(&missing).unwrap() / 1_000_000,
            free_bytes(dir.path()).unwrap() / 1_000_000
        );
    }
}
