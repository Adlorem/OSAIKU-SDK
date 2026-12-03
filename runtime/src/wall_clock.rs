//! The desktop clock and its presentation zone. Applications can display UTC
//! file timestamps in the same local calendar as the taskbar and Notepad's F5.
pub const SYSCALL: u64 = 416;

mod warsaw;

/// Desktop presentation zone. Zero also works in a freshly zeroed UI state.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(transparent)]
pub struct Zone(u16);
impl Zone {
    pub const UNKNOWN: Self = Self(0);
    pub const UTC: Self = Self(1441);
    pub const WARSAW: Self = Self(2882);
    pub fn fixed(minutes_east: i16) -> Option<Self> {
        (-1440..=1440)
            .contains(&minutes_east)
            .then(|| Self((1441 + i32::from(minutes_east)) as u16))
    }
    pub const fn wire(self) -> u64 {
        self.0 as u64
    }
    pub fn from_wire(raw: u64) -> Self {
        if raw <= Self::WARSAW.wire() {
            Self(raw as u16)
        } else {
            Self::UNKNOWN
        }
    }
    pub fn offset_minutes(self, utc_seconds: i64) -> Option<i16> {
        match self {
            Self::UNKNOWN => None,
            Self::WARSAW => Some(warsaw::offset_minutes(utc_seconds)),
            Self(raw) => Some(raw as i16 - 1441),
        }
    }
    /// UTC calendar fallback when the desktop has no known offset.
    pub fn date(self, utc_micros: i64) -> (i64, u8, u8) {
        let seconds = utc_micros.div_euclid(1_000_000);
        let offset = i64::from(self.offset_minutes(seconds).unwrap_or(0)) * 60;
        calendar((seconds + offset).div_euclid(86400))
    }
}

const fn calendar(days: i64) -> (i64, u8, u8) {
    let days = days + 719468;
    let era = days.div_euclid(146097);
    let day = days.rem_euclid(146097);
    let year = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let date = day - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 {
        (month + 3, 0)
    } else {
        (month - 9, 1)
    };
    (era * 400 + year + next, month as u8, date as u8)
}

pub const GET_ZONE: u64 = 1;
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn zone() -> Zone {
    // SAFETY: this operation exchanges scalar values only.
    Zone::from_wire(unsafe { crate::raw::syscall(SYSCALL, [GET_ZONE, 0, 0, 0, 0]) } as u64)
}

/// A wall-clock minute as the kernel reports it: minutes since 1970-01-01
/// 00:00 plus one, zero when there is no clock (no firmware time, or the
/// counter is not calibrated yet).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Minute(pub u64);
impl Minute {
    /// Year, month (1..=12), day (1..=31), hour and minute; None without a clock.
    pub const fn civil(self) -> Option<(u64, u8, u8, u8, u8)> {
        let Some(minute) = self.0.checked_sub(1) else {
            return None;
        };
        let (year, month, day) = calendar((minute / 1440) as i64);
        Some((
            year as u64,
            month,
            day,
            (minute / 60 % 24) as u8,
            (minute % 60) as u8,
        ))
    }
}

/// The current minute. `Ok(Minute(0))` means the system has no clock.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn now() -> Result<Minute, isize> {
    // SAFETY: no pointers; the kernel only returns a value.
    let value = unsafe { crate::raw::syscall(SYSCALL, [0; 5]) } as i64;
    if value < 0 {
        Err(value as isize)
    } else {
        Ok(Minute(value as u64))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn warsaw_uses_the_offset_at_each_timestamp() {
        let zone = Zone::WARSAW;
        for (utc, before, after) in [(1_774_746_000, 60, 120), (1_792_890_000, 120, 60)] {
            assert_eq!(zone.offset_minutes(utc - 1), Some(before));
            assert_eq!(zone.offset_minutes(utc), Some(after));
        }
        // The autumn change in 1995 was still in September, and in July 1970
        // Warsaw used standard time. The later EU schedule starts in 1996.
        assert_eq!(zone.offset_minutes(811_987_200), Some(60));
        assert_eq!(zone.offset_minutes(16_000_000), Some(60));
        assert_eq!(Zone::fixed(-300).unwrap().date(0), (1969, 12, 31));
        assert_eq!(Zone::fixed(330).unwrap().date(-1), (1970, 1, 1));
        assert_eq!(Zone::from_wire(u64::MAX), Zone::UNKNOWN);
    }
    #[test]
    fn civil_dates_follow_the_calendar() {
        assert_eq!(Minute(0).civil(), None);
        assert_eq!(Minute(1).civil(), Some((1970, 1, 1, 0, 0)));
        // 2024-02-29 13:45 is 28 488 285 minutes after the epoch.
        let days = 19_782u64; // 2024-02-29
        let m = Minute(days * 1440 + 13 * 60 + 45 + 1);
        assert_eq!(m.civil(), Some((2024, 2, 29, 13, 45)));
        let m = Minute(20_818 * 1440 + 23 * 60 + 59 + 1); // 2026-12-31
        assert_eq!(m.civil(), Some((2026, 12, 31, 23, 59)));
    }
}
