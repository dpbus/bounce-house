use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::units::SampleRate;

/// Each sample is a 32-bit float.
const BYTES_PER_SAMPLE: u64 = 4;

/// Bytes free on the disk holding `path`, or on the nearest folder
/// above it that exists.
pub fn free_bytes(path: &Path) -> Option<u64> {
    let existing = path.ancestors().find(|p| p.exists())?;
    let c_path = CString::new(existing.as_os_str().as_bytes()).ok()?;
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: c_path is a valid NUL-terminated string and stats is a
    // properly sized, writable statvfs.
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stats) } != 0 {
        return None;
    }
    Some(stats.f_bavail as u64 * stats.f_frsize as u64)
}

/// How long `free` bytes last recording `tracks` mono tracks.
pub fn recordable_secs(free: u64, rate: SampleRate, tracks: usize) -> u64 {
    let per_sec = u64::from(rate.0) * BYTES_PER_SAMPLE * tracks.max(1) as u64;
    free / per_sec.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_shrinks_with_more_tracks() {
        let rate = SampleRate(48_000);
        let hour_of_one_track = 48_000 * 4 * 3600;
        assert_eq!(recordable_secs(hour_of_one_track, rate, 1), 3600);
        assert_eq!(recordable_secs(hour_of_one_track, rate, 4), 900);
    }

    #[test]
    fn free_space_is_found_above_a_missing_folder() {
        let dir = tempfile::tempdir().unwrap();
        assert!(free_bytes(&dir.path().join("not/yet/made")).is_some_and(|b| b > 0));
    }
}
