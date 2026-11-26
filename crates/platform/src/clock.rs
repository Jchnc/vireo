//! The local time zone, which the standard library does not know.

#![allow(unsafe_code)]

/// How many seconds the local time is ahead of UTC now, daylight saving time included: 3600
/// for an hour east, and negative to the west. It is 0 where the system does not say.
pub fn local_utc_offset_seconds() -> i64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        /// The value `GetTimeZoneInformation` returns while daylight saving time is on.
        const DAYLIGHT: u32 = 2;
        // SAFETY: the structure is plain numbers, for which all zeros is a valid value, and the
        // call only fills it in.
        unsafe {
            let mut zone: TIME_ZONE_INFORMATION = std::mem::zeroed();
            let state = GetTimeZoneInformation(&raw mut zone);
            let bias = i64::from(zone.Bias)
                + if state == DAYLIGHT {
                    i64::from(zone.DaylightBias)
                } else {
                    i64::from(zone.StandardBias)
                };
            // The system gives minutes to add to local time to get UTC.
            -bias * 60
        }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn the_offset_is_a_sane_number_of_seconds() {
        let offset = local_utc_offset_seconds();
        assert!(offset.abs() <= 14 * 3600, "{offset}");
        assert_eq!(offset % 60, 0);
    }
}
