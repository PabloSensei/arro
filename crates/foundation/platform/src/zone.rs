//! The offset of the local zone from UTC, for the times that the interface shows as the clock
//! of the user. The system gives it, so the zone and its daylight saving rules are the ones
//! of the machine.

/// The offset of the local zone from UTC in minutes, east of UTC, at the moment `seconds`
/// counted from 1970. `None` where the system cannot give it, and a time must then be shown
/// without its clock.
#[cfg(windows)]
pub fn zone_minutes_at(seconds: i64) -> Option<i32> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime;

    /// FILETIME counts 100-nanosecond ticks from 1601-01-01, which is this many seconds
    /// before 1970-01-01.
    const EPOCH_OFFSET_SECONDS: i64 = 11_644_473_600;
    const TICKS_PER_SECOND: u64 = 10_000_000;

    let since = u64::try_from(seconds.checked_add(EPOCH_OFFSET_SECONDS)?).ok()?;
    let ticks = since.checked_mul(TICKS_PER_SECOND)?;
    let utc = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut local = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    // SAFETY: both pointers name a FILETIME that lives for this call; the system reads the
    // first and writes the second. The conversion uses the zone that is set now.
    let converted = unsafe { FileTimeToLocalFileTime(&utc, &mut local) };
    if converted == 0 {
        return None;
    }
    let local_ticks = (u64::from(local.dwHighDateTime) << 32) | u64::from(local.dwLowDateTime);
    let difference = local_ticks as i64 - ticks as i64;
    Some((difference / TICKS_PER_SECOND as i64 / 60) as i32)
}

/// The offset of the local zone from UTC in minutes, east of UTC, at the moment `seconds`
/// counted from 1970. `None` where the system cannot give it, and a time must then be shown
/// without its clock.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn zone_minutes_at(seconds: i64) -> Option<i32> {
    let time = libc::time_t::try_from(seconds).ok()?;
    let mut parts = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: `localtime_r` reads `time` and, when it returns the pointer, has written the
    // whole `tm` that `parts` points to.
    let parts = unsafe {
        if libc::localtime_r(&time, parts.as_mut_ptr()).is_null() {
            return None;
        }
        parts.assume_init()
    };
    Some((parts.tm_gmtoff / 60) as i32)
}

/// The offset of the local zone from UTC in minutes, east of UTC, at the moment `seconds`
/// counted from 1970. `None` where the system cannot give it, and a time must then be shown
/// without its clock.
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn zone_minutes_at(_seconds: i64) -> Option<i32> {
    None
}

#[cfg(test)]
mod tests {
    use super::zone_minutes_at;

    #[test]
    fn the_offset_of_a_moment_lies_between_the_zones_of_the_world() {
        let Some(minutes) = zone_minutes_at(1_700_000_000) else {
            return;
        };
        assert!((-12 * 60..=14 * 60).contains(&minutes), "{minutes}");
    }

    #[test]
    fn windows_and_the_unix_systems_give_the_offset() {
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        assert!(zone_minutes_at(1_700_000_000).is_some());
    }
}
