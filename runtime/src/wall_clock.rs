//! The desktop clock and its presentation zone. Applications can display UTC
//! file timestamps in the same local calendar as the taskbar and Notepad's F5.
pub const SYSCALL: u64 = 416;

#[rustfmt::skip]
mod places;
mod rules;
mod warsaw;

/// Desktop presentation zone: a plain offset, or a place with the changes of its
/// clock. Zero also works in a freshly zeroed UI state.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(transparent)]
pub struct Zone(u16);
impl Zone {
    pub const UNKNOWN: Self = Self(0);
    pub const UTC: Self = Self(1441);
    /// The first place of the table.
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
        if raw < Self::WARSAW.wire() + places::NAMES.len() as u64 {
            Self(raw as u16)
        } else {
            Self::UNKNOWN
        }
    }
    pub fn offset_minutes(self, utc_seconds: i64) -> Option<i16> {
        match self {
            Self::UNKNOWN => None,
            Self::WARSAW if utc_seconds < warsaw::END => Some(warsaw::offset_minutes(utc_seconds)),
            Self(raw) => Some(match self.rules() {
                Some(rules) => rules.offset_minutes(utc_seconds),
                None => raw as i16 - 1441,
            }),
        }
    }
    /// The offset outside summer time.
    pub fn standard_minutes(self) -> Option<i16> {
        match self.rules() {
            Some(rules) => Some(rules.standard),
            None => self.offset_minutes(0),
        }
    }
    /// Every place of the IANA time zone database.
    pub fn places() -> impl Iterator<Item = Self> {
        (Self::WARSAW.0..).take(places::NAMES.len()).map(Self)
    }
    /// As the database calls a place, `Europe/Warsaw`; none for a plain offset.
    pub fn name(self) -> Option<&'static str> {
        places::NAMES.get(self.place()?).copied()
    }
    fn place(self) -> Option<usize> {
        self.0.checked_sub(Self::WARSAW.0).map(usize::from)
    }
    fn rules(self) -> Option<&'static rules::Rules> {
        Some(&places::RULES[usize::from(*places::PLACE_RULES.get(self.place()?)?)])
    }
    /// The UTC second of a second on the clock of this zone, none in the hour
    /// that a change to summer time skips. An hour that comes twice in autumn is
    /// the one with the offset of the UTC second `now`, or else the first one.
    pub fn utc_seconds(self, local: i64, now: i64) -> Option<i64> {
        // Without a zone the desktop shows UTC.
        let offset = |utc| i64::from(self.offset_minutes(utc).unwrap_or(0)) * 60;
        // A day away from a change the offset is still, or already, the other one.
        [now, local - 86_400, local + 86_400]
            .into_iter()
            .map(|near| local - offset(near))
            .find(|utc| utc + offset(*utc) == local)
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

/// Days from 1970-01-01 to a date of the calendar.
pub const fn days(year: i64, month: u8, day: u8) -> i64 {
    // March begins the counted year, so a leap day is its last one.
    let (year, month) = if month > 2 {
        (year, month as i64 - 3)
    } else {
        (year - 1, month as i64 + 9)
    };
    let of_era = year.rem_euclid(400);
    let of_year = (153 * month + 2) / 5 + day as i64 - 1;
    year.div_euclid(400) * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

pub const GET_ZONE: u64 = 1;
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn zone() -> Zone {
    // SAFETY: this operation exchanges scalar values only.
    Zone::from_wire(unsafe { crate::raw::syscall(SYSCALL, [GET_ZONE, 0, 0, 0, 0]) } as u64)
}

/// Choose the desktop zone; needs `permission::DATE_TIME_WRITE`. The clock
/// follows at once and the storage owner saves the choice shortly afterwards.
pub const SET_ZONE: u64 = 2;
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn set_zone(zone: Zone) -> Result<(), isize> {
    // SAFETY: this operation exchanges scalar values only.
    match unsafe { crate::raw::syscall(SYSCALL, [SET_ZONE, zone.wire(), 0, 0, 0]) } as isize {
        0 => Ok(()),
        error => Err(error),
    }
}

/// The person's choices about the clock, as the system saves them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Clock {
    pub zone: Zone,
    /// The person sets the time; time servers do not change it.
    pub by_hand: bool,
}
impl Clock {
    pub const INITIAL: Self = Self {
        zone: Zone::UNKNOWN,
        by_hand: false,
    };
}

/// Choose who sets the clock: the person with 1, time servers with 0. Needs
/// `permission::DATE_TIME_WRITE`, and is saved as the zone is.
pub const SET_BY_HAND: u64 = 4;
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn set_by_hand(by_hand: bool) -> Result<(), isize> {
    // SAFETY: this operation exchanges scalar values only.
    match unsafe { crate::raw::syscall(SYSCALL, [SET_BY_HAND, by_hand.into(), 0, 0, 0]) } as isize {
        0 => Ok(()),
        error => Err(error),
    }
}

/// Set the clock to a UTC second since 1970, while the person sets it. The
/// clock of the computer follows. Needs `permission::DATE_TIME_WRITE`.
pub const SET_TIME: u64 = 5;
/// The clock of the computer has two digits of a year: 2000 to 2099.
pub const SETTABLE: core::ops::Range<i64> = days(2000, 1, 1) * 86_400..days(2100, 1, 1) * 86_400;
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn set_time(utc_seconds: i64) -> Result<(), isize> {
    // SAFETY: this operation exchanges scalar values only.
    match unsafe { crate::raw::syscall(SYSCALL, [SET_TIME, utc_seconds as u64, 0, 0, 0]) } as isize
    {
        0 => Ok(()),
        error => Err(error),
    }
}

/// Where the shown time comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// No clock at all.
    None,
    /// The clock of the computer, read once when the system started.
    Computer,
    /// A time server.
    Network,
    /// The person sets it by hand.
    Person,
}
impl Origin {
    pub const fn wire(self) -> u64 {
        self as u64
    }
    pub const fn from_wire(raw: u64) -> Self {
        match raw {
            1 => Self::Computer,
            2 => Self::Network,
            3 => Self::Person,
            _ => Self::None,
        }
    }
}
pub const GET_ORIGIN: u64 = 3;
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn origin() -> Origin {
    // SAFETY: this operation exchanges scalar values only.
    Origin::from_wire(unsafe { crate::raw::syscall(SYSCALL, [GET_ORIGIN, 0, 0, 0, 0]) } as u64)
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

/// Microseconds of UTC since 1970.
pub const UTC_SYSCALL: u64 = 419;
/// The time of now, the same for every zone; none when the system has no clock.
/// Prefer it to `now` for a conversion: an hour of local time can come twice.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn utc_micros() -> Option<i64> {
    // SAFETY: no pointers; the kernel only returns a value.
    let value = unsafe { crate::raw::syscall(UTC_SYSCALL, [0; 5]) } as i64;
    (value >= 0).then_some(value)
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
    fn a_place_changes_its_clock_as_the_database_says() {
        let place = |name| Zone::places().find(|z| z.name() == Some(name)).unwrap();
        let at = |y, m, d, hour: i64| days(y, m, d) * 86_400 + hour * 3600;
        for (name, utc, before, after) in [
            ("Europe/London", at(2026, 3, 29, 1), 0, 60),
            ("America/New_York", at(2026, 11, 1, 6), -240, -300),
            // Its summer lies across the new year.
            ("Australia/Sydney", at(2026, 10, 3, 16), 600, 660),
            ("Australia/Sydney", at(2027, 4, 3, 16), 660, 600),
            ("Asia/Kathmandu", at(2026, 6, 1, 0), 345, 345),
            // Moscow kept its summer time from 2011 to 2014.
            ("Europe/Moscow", at(2014, 10, 25, 22), 240, 180),
        ] {
            let zone = place(name);
            let seen = [utc - 1, utc].map(|t| zone.offset_minutes(t).unwrap());
            assert_eq!(seen, [before, after], "{name}");
            assert_eq!(Zone::from_wire(zone.wire()), zone);
        }
        assert_eq!(Zone::places().next(), Some(Zone::WARSAW));
        assert_eq!(Zone::WARSAW.name(), Some("Europe/Warsaw"));
        assert_eq!((Zone::UTC.name(), Zone::UNKNOWN.name()), (None, None));
        let end = Zone::places().last().unwrap().wire();
        assert_eq!(Zone::from_wire(end + 1), Zone::UNKNOWN);
    }
    #[test]
    fn the_old_history_of_warsaw_meets_the_table() {
        for t in [warsaw::END - 1, warsaw::END, days(2000, 1, 1) * 86_400] {
            assert_eq!(Zone::WARSAW.offset_minutes(t), Some(60));
        }
        assert_eq!(
            Zone::WARSAW.offset_minutes(days(1996, 7, 1) * 86_400),
            Some(120)
        );
    }
    #[test]
    fn a_local_time_finds_its_utc_second() {
        let at = |month, day, minute: i64| days(2026, month, day) * 86_400 + minute * 60;
        let (winter, summer) = (at(12, 22, 0), at(7, 1, 0));
        let warsaw = |local, now| Zone::WARSAW.utc_seconds(local, now);
        for now in [winter, summer] {
            assert_eq!(warsaw(at(12, 22, 787), now), Some(at(12, 22, 727)));
            assert_eq!(warsaw(at(7, 1, 787), now), Some(at(7, 1, 667)));
            // The clock goes from two to three o'clock in March.
            assert!(warsaw(at(3, 29, 119), now).is_some());
            assert_eq!(warsaw(at(3, 29, 120), now), None);
            assert_eq!(warsaw(at(3, 29, 179), now), None);
            assert_eq!(warsaw(at(3, 29, 180), now), Some(at(3, 29, 60)));
        }
        // Half past two comes twice in October; the second one is winter time.
        assert_eq!(warsaw(at(10, 25, 150), summer), Some(at(10, 25, 30)));
        assert_eq!(warsaw(at(10, 25, 150), winter), Some(at(10, 25, 90)));
        assert_eq!(Zone::UNKNOWN.utc_seconds(1000, 0), Some(1000));
    }
    #[test]
    fn the_time_of_now_keeps_its_utc_second_in_every_place() {
        // Also in the two hours of autumn that look the same.
        for zone in Zone::places().chain([Zone::UTC, Zone::fixed(-210).unwrap()]) {
            for utc in (days(2026, 1, 1) * 86_400..days(2027, 1, 1) * 86_400).step_by(1800) {
                let local = utc + i64::from(zone.offset_minutes(utc).unwrap()) * 60;
                assert_eq!(zone.utc_seconds(local, utc), Some(utc), "{:?}", zone.name());
            }
        }
    }
    #[test]
    fn days_undo_the_calendar() {
        assert_eq!(days(1970, 1, 1), 0);
        for day in (-800_000..800_000).step_by(17) {
            let (year, month, date) = calendar(day);
            assert_eq!(days(year, month, date), day);
        }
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
