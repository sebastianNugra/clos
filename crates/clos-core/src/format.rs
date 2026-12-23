//! Human-readable amounts, durations and dates.

use alloc::format;
use alloc::string::String;

/// Formats an amount of memory with a unit that keeps it short.
pub fn size(bytes: u64) -> String {
    const KIB: u64 = 1 << 10;
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;
    let with_tenths = |unit: u64, name: &str| {
        let tenths = (u128::from(bytes) * 10 + u128::from(unit) / 2) / u128::from(unit);
        format!("{}.{} {name}", tenths / 10, tenths % 10)
    };
    match bytes {
        GIB.. => with_tenths(GIB, "GiB"),
        _ if bytes >= 10 * MIB => format!("{} MiB", bytes / MIB),
        MIB.. => with_tenths(MIB, "MiB"),
        KIB.. => format!("{} KiB", bytes / KIB),
        1 => String::from("1 byte"),
        _ => format!("{bytes} bytes"),
    }
}

/// Formats a duration with its two most significant units.
pub fn duration(ms: u64) -> String {
    let seconds = ms / 1000;
    let (minutes, hours, days) = (seconds / 60, seconds / 3600, seconds / 86400);
    if days > 0 {
        format!("{days} d {} h", hours % 24)
    } else if hours > 0 {
        format!("{hours} h {} min", minutes % 60)
    } else if minutes > 0 {
        format!("{minutes} min {} s", seconds % 60)
    } else {
        format!("{seconds} s")
    }
}

/// Calendar date and time in UTC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime {
    pub year: i64,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl DateTime {
    /// Converts seconds since 1970-01-01, ignoring leap seconds like Unix does.
    pub fn from_unix(timestamp: i64) -> Self {
        let (days, seconds) = (timestamp.div_euclid(86400), timestamp.rem_euclid(86400));
        // Counts days from 0000-03-01 so that the leap day ends the year.
        // Algorithm: https://howardhinnant.github.io/date_algorithms.html
        let days = days + 719_468;
        let era = days.div_euclid(146_097);
        let day_of_era = days.rem_euclid(146_097);
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted_month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
        let month = if shifted_month < 10 {
            shifted_month + 3
        } else {
            shifted_month - 9
        };
        Self {
            year: year_of_era + era * 400 + i64::from(month <= 2),
            month: month as u8,
            day: day as u8,
            hour: (seconds / 3600) as u8,
            minute: (seconds / 60 % 60) as u8,
            second: (seconds % 60) as u8,
        }
    }

    pub fn date(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    pub fn time(&self) -> String {
        format!("{:02}:{:02}:{:02}", self.hour, self.minute, self.second)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_short() {
        assert_eq!(size(0), "0 bytes");
        assert_eq!(size(1), "1 byte");
        assert_eq!(size(4096), "4 KiB");
        assert_eq!(size(3 * 1024 * 1024 / 2), "1.5 MiB");
        assert_eq!(size(512 * 1024 * 1024), "512 MiB");
        assert_eq!(size(5 * 1024 * 1024 * 1024 / 2), "2.5 GiB");
        assert!(size(u64::MAX).ends_with("GiB"));
    }

    #[test]
    fn durations_use_two_units() {
        assert_eq!(duration(999), "0 s");
        assert_eq!(duration(61_000), "1 min 1 s");
        assert_eq!(duration(3_600_000), "1 h 0 min");
        assert_eq!(duration(90_000_000), "1 d 1 h");
    }

    #[test]
    fn dates_match_known_timestamps() {
        let text = |timestamp| {
            let time = DateTime::from_unix(timestamp);
            format!("{} {}", time.date(), time.time())
        };
        assert_eq!(text(0), "1970-01-01 00:00:00");
        assert_eq!(text(-1), "1969-12-31 23:59:59");
        assert_eq!(text(951_782_400), "2000-02-29 00:00:00");
        assert_eq!(text(1_709_251_199), "2024-02-29 23:59:59");
        assert_eq!(text(1_735_689_600), "2025-01-01 00:00:00");
        assert_eq!(text(4_107_542_400), "2100-03-01 00:00:00");
    }
}
