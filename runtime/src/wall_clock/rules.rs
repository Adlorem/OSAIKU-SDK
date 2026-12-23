//! What a place does with its clock: single changes of the past, and from some
//! moment on a rule that repeats every year or no summer time at all.
use super::days;

/// Month, week (the fifth is the last one), day from Sunday, and minutes from
/// its midnight by the clock that is about to change. They may lie outside it.
pub(super) struct Change(pub u8, pub u8, pub u8, pub i16);
impl Change {
    fn utc(&self, year: i64, offset: i16) -> i64 {
        let &Self(month, week, weekday, minutes) = self;
        let first = days(year, month, 1);
        // 1970-01-01 was a Thursday.
        let day =
            first + (i64::from(weekday) - first - 4).rem_euclid(7) + (i64::from(week) - 1) * 7;
        let next = days(year + i64::from(month / 12), month % 12 + 1, 1);
        let day = if day < next { day } else { day - 7 };
        day * 86_400 + (i64::from(minutes) - i64::from(offset)) * 60
    }
}

/// Offsets are minutes east of UTC.
pub(super) struct Rules {
    /// The rule holds from this UTC second on.
    pub since: u32,
    pub standard: i16,
    /// The offset in summer, its start and its end.
    pub summer: Option<(i16, Change, Change)>,
    /// UTC seconds of the changes before the rule, with the new offsets.
    pub past: &'static [(u32, i16)],
}
impl Rules {
    pub fn offset_minutes(&self, utc: i64) -> i16 {
        if let (true, Some(first)) = (utc < i64::from(self.since), self.past.first()) {
            let done = self.past.partition_point(|c| i64::from(c.0) <= utc);
            return self.past[..done].last().unwrap_or(first).1;
        }
        let Some((summer, start, end)) = &self.summer else {
            return self.standard;
        };
        let local = utc + i64::from(self.standard) * 60;
        let (year, ..) = super::calendar(local.div_euclid(86_400));
        let (start, end) = (start.utc(year, self.standard), end.utc(year, *summer));
        // South of the equator the summer lies across the new year.
        let lit = if start < end {
            (start..end).contains(&utc)
        } else {
            !(end..start).contains(&utc)
        };
        if lit {
            *summer
        } else {
            self.standard
        }
    }
}
