//! Which backups stay. Automatic ones thin out with their age, so a mistake
//! of last week can still be undone. Those that the user made are kept apart
//! and never give way to automatic ones.
use std::cmp::Reverse;
use time::OffsetDateTime;

/// Kept of the automatic backups: the newest, the last one of each day and
/// the last one of each week.
const NEWEST: usize = 6;
const DAYS: usize = 7;
const WEEKS: usize = 4;
/// Kept of the backups that the user made.
const MANUAL: usize = 10;

/// In the order in which backups go when the space runs out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Rung {
    Surplus,
    Damaged,
    Hour,
    Week,
    Day,
}

/// The rungs of automatic backups, sorted from the newest to the oldest.
pub(super) fn automatic(stamps: &[OffsetDateTime]) -> Vec<Rung> {
    let mut days = Periods::new(DAYS);
    let mut weeks = Periods::new(WEEKS);
    let rung = |(index, stamp): (usize, &OffsetDateTime)| {
        // Day zero of this count is a Monday.
        let day = stamp.date().to_julian_day();
        let (of_day, of_week) = (days.last_of(day), weeks.last_of(day.div_euclid(7)));
        match (of_day, of_week) {
            (true, _) => Rung::Day,
            (_, true) => Rung::Week,
            _ if index < NEWEST => Rung::Hour,
            _ => Rung::Surplus,
        }
    };
    stamps.iter().enumerate().map(rung).collect()
}

/// The rungs of backups that the user made, sorted in the same way.
pub(super) fn manual(count: usize) -> Vec<Rung> {
    let rung = |index| {
        if index < MANUAL {
            Rung::Day
        } else {
            Rung::Surplus
        }
    };
    (0..count).map(rung).collect()
}

/// The latest periods that have a backup.
struct Periods {
    left: usize,
    current: Option<i32>,
}
impl Periods {
    fn new(left: usize) -> Self {
        Self {
            left,
            current: None,
        }
    }
    /// Is this the last backup of one of these periods?
    fn last_of(&mut self, period: i32) -> bool {
        if self.left == 0 || self.current == Some(period) {
            return false;
        }
        self.current = Some(period);
        self.left -= 1;
        true
    }
}

/// The positions of the backups that go, so that one of `next` bytes fits.
pub(super) fn leaving(held: &[(Rung, u64)], next: u64, limit: u64) -> Vec<usize> {
    let mut total = held.iter().fold(next, |sum, row| sum.saturating_add(row.1));
    let mut order: Vec<_> = (0..held.len()).collect();
    order.sort_by_key(|&index| (held[index].0, Reverse(index)));
    order.retain(|&index| {
        let (rung, bytes) = held[index];
        let goes = rung == Rung::Surplus || total > limit;
        if goes {
            total = total.saturating_sub(bytes);
        }
        goes
    });
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::{Duration, format_description::well_known::Rfc3339};

    const MIB: u64 = 1024 * 1024;

    fn at(text: &str) -> OffsetDateTime {
        OffsetDateTime::parse(text, &Rfc3339).unwrap()
    }

    /// Hours since `start` of the backups left after one every hour.
    fn after(hours: i64) -> Vec<i64> {
        let start = at("2026-10-05T00:30:00Z");
        let mut kept: Vec<i64> = Vec::new();
        for hour in 0..=hours {
            kept.insert(0, hour);
            let stamps: Vec<_> = kept.iter().map(|h| start + Duration::hours(*h)).collect();
            let held: Vec<_> = automatic(&stamps)
                .into_iter()
                .map(|rung| (rung, 1))
                .collect();
            for index in leaving(&held, 0, u64::MAX) {
                kept[index] = -1;
            }
            kept.retain(|hour| *hour >= 0);
        }
        kept
    }

    #[test]
    fn two_months_of_hourly_backups_leave_hours_days_and_weeks() {
        // The last one is on a Thursday at 14:30.
        let last = 60 * 24 - 10;
        let kept = after(last);
        assert_eq!(kept[..6], [0, 1, 2, 3, 4, 5].map(|n| last - n));
        let evening = last - 15;
        let days: Vec<_> = (0..6).map(|n| evening - 24 * n).collect();
        assert_eq!(kept[6..12], days);
        // One of those days is a Sunday. Only Sundays are left before it.
        let sunday = evening - 24 * 3;
        assert_eq!(kept[12..], [sunday - 24 * 7, sunday - 24 * 14]);
    }

    #[test]
    fn a_pause_does_not_use_up_days_or_weeks() {
        let now = at("2026-12-23T09:00:00Z");
        let ages = [0, 1, 40, 41, 80, 200, 300];
        let stamps: Vec<_> = ages
            .iter()
            .map(|days| now - Duration::days(*days))
            .collect();
        assert_eq!(automatic(&stamps), [Rung::Day; 7]);
        assert_eq!(automatic(&[]), []);
    }

    #[test]
    fn space_is_taken_from_the_hours_first_and_damage_before_that() {
        let held = [
            Rung::Day,
            Rung::Hour,
            Rung::Hour,
            Rung::Day,
            Rung::Week,
            Rung::Damaged,
        ]
        .map(|rung| (rung, 20 * MIB));
        assert_eq!(leaving(&held, 8 * MIB, 128 * MIB), Vec::<usize>::new());
        assert_eq!(leaving(&held, 9 * MIB, 128 * MIB), [5]);
        assert_eq!(leaving(&held, 60 * MIB, 128 * MIB), [5, 2, 1]);
        assert_eq!(leaving(&held, 128 * MIB, 128 * MIB), [5, 2, 1, 4, 3, 0]);
        // What the rules drop goes even when there is room.
        let held = [(Rung::Day, MIB), (Rung::Surplus, MIB)];
        assert_eq!(leaving(&held, MIB, 128 * MIB), [1]);
    }

    #[test]
    fn the_user_keeps_ten_backups() {
        let rungs = manual(12);
        assert_eq!(rungs.iter().filter(|rung| **rung == Rung::Day).count(), 10);
        assert_eq!(rungs[10..], [Rung::Surplus; 2]);
    }
}
