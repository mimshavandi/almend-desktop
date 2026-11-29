//! Free time from busy intervals, worked out locally: no free/busy request to Microsoft.

use jiff::civil::Time;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

/// Working hours on each day, in a time zone.
#[derive(Debug, Clone)]
pub struct Day {
    pub start: Time,
    pub end: Time,
    pub tz: TimeZone,
}

/// Gaps of at least `min` in `[from, to)` that no busy interval covers, kept within the
/// working hours of each day when `day` is given. Busy intervals may overlap and be in any
/// order. At most `max` gaps, earliest first.
pub fn free_slots(
    from: Timestamp,
    to: Timestamp,
    busy: &[(Timestamp, Timestamp)],
    min: SignedDuration,
    day: Option<&Day>,
    max: usize,
) -> Vec<(Timestamp, Timestamp)> {
    let windows = match day {
        None => vec![(from, to)],
        Some(d) => working_windows(from, to, d),
    };
    let mut busy: Vec<_> = busy.iter().copied().filter(|(s, e)| s < e).collect();
    busy.sort();
    let mut out = Vec::new();
    for (ws, we) in windows {
        let mut cursor = ws;
        for &(bs, be) in &busy {
            if be <= cursor || bs >= we {
                continue;
            }
            if bs > cursor {
                push(&mut out, cursor, bs.min(we), min);
            }
            cursor = cursor.max(be);
            if cursor >= we {
                break;
            }
        }
        if cursor < we {
            push(&mut out, cursor, we, min);
        }
        if out.len() >= max {
            out.truncate(max);
            break;
        }
    }
    out
}

fn push(out: &mut Vec<(Timestamp, Timestamp)>, s: Timestamp, e: Timestamp, min: SignedDuration) {
    if s.duration_until(e) >= min {
        out.push((s, e));
    }
}

/// Each day's working hours, cut to `[from, to)`.
fn working_windows(from: Timestamp, to: Timestamp, d: &Day) -> Vec<(Timestamp, Timestamp)> {
    let mut out = Vec::new();
    let mut date = from.to_zoned_datetime(d.tz.clone()).date();
    // A range is at most a few weeks (the tool checks); the bound guards the loop anyway.
    for _ in 0..400 {
        let (Ok(s), Ok(e)) = (
            date.to_datetime(d.start).to_zoned_datetime(d.tz.clone()),
            date.to_datetime(d.end).to_zoned_datetime(d.tz.clone()),
        ) else {
            break;
        };
        let (s, e) = (s.timestamp().max(from), e.timestamp().min(to));
        if s >= to {
            break;
        }
        if s < e {
            out.push((s, e));
        }
        match date.tomorrow() {
            Ok(next) => date = next,
            Err(_) => break,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn gaps_between_overlapping_busy_times() {
        let busy = [
            (ts("2026-12-01T10:00:00Z"), ts("2026-12-01T11:00:00Z")),
            (ts("2026-12-01T10:30:00Z"), ts("2026-12-01T12:00:00Z")),
            (ts("2026-12-01T13:00:00Z"), ts("2026-12-01T13:10:00Z")),
        ];
        let got = free_slots(
            ts("2026-12-01T09:00:00Z"),
            ts("2026-12-01T14:00:00Z"),
            &busy,
            SignedDuration::from_mins(30),
            None,
            10,
        );
        assert_eq!(
            got,
            vec![
                (ts("2026-12-01T09:00:00Z"), ts("2026-12-01T10:00:00Z")),
                (ts("2026-12-01T12:00:00Z"), ts("2026-12-01T13:00:00Z")),
                (ts("2026-12-01T13:10:00Z"), ts("2026-12-01T14:00:00Z")),
            ]
        );
    }

    #[test]
    fn working_hours_in_a_time_zone() {
        let day = Day {
            start: Time::constant(9, 0, 0, 0),
            end: Time::constant(17, 0, 0, 0),
            tz: TimeZone::get("Europe/Berlin").unwrap(),
        };
        // 1 and 2 December; Berlin is UTC+1. Busy 09:00–16:30 Berlin on the first day.
        let busy = [(ts("2026-12-01T08:00:00Z"), ts("2026-12-01T15:30:00Z"))];
        let got = free_slots(
            ts("2026-12-01T00:00:00Z"),
            ts("2026-12-02T12:00:00Z"),
            &busy,
            SignedDuration::from_mins(60),
            Some(&day),
            10,
        );
        assert_eq!(
            got,
            vec![(ts("2026-12-02T08:00:00Z"), ts("2026-12-02T12:00:00Z"))],
            "the 30 minutes left on the first day are too short"
        );
    }

    #[test]
    fn at_most_max() {
        let got = free_slots(
            ts("2026-12-01T00:00:00Z"),
            ts("2026-12-08T00:00:00Z"),
            &[],
            SignedDuration::from_mins(30),
            Some(&Day {
                start: Time::constant(9, 0, 0, 0),
                end: Time::constant(10, 0, 0, 0),
                tz: TimeZone::UTC,
            }),
            3,
        );
        assert_eq!(got.len(), 3);
    }
}
