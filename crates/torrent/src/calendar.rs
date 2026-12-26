//! Calendar days for air dates: whole days since 1970-01-01, counted on the
//! viewer's own calendar.

/// Seconds in a day.
const DAY: u64 = 86_400;

/// The day it is now where the viewer is.
#[must_use]
pub fn today() -> i64 {
    day_of(&jiff::ZonedDateTime::now().date().to_string())
        .unwrap_or_else(|| i64::try_from(crate::library::now_secs() / DAY).unwrap_or(i64::MAX))
}

/// The year now.
#[must_use]
pub fn this_year() -> u16 {
    u16::try_from(ymd(today()).0).unwrap_or(2026)
}

/// The viewer's day and clock time (`9:00 PM`) at `stamp`, seconds since 1970.
#[must_use]
pub fn local_time(stamp: i64) -> Option<(i64, String)> {
    let zoned = jiff::Timestamp::from_second(stamp)
        .ok()?
        .to_zoned_datetime(jiff::tz::TimeZone::system());
    Some((
        day_of(&zoned.date().to_string())?,
        zoned.strftime("%-I:%M %p").to_string(),
    ))
}

/// The viewer's day and hour of the day at `stamp`, seconds since 1970.
#[must_use]
pub fn local_day_and_hour(stamp: u64) -> (i64, usize) {
    i64::try_from(stamp)
        .ok()
        .and_then(|stamp| jiff::Timestamp::from_second(stamp).ok())
        .map(|at| at.to_zoned_datetime(jiff::tz::TimeZone::system()))
        .and_then(|at| {
            Some((
                day_of(&at.date().to_string())?,
                usize::try_from(at.hour()).ok()?,
            ))
        })
        .unwrap_or_default()
}

/// The day `date` falls on: `2024-03-01`, or an ISO 8601 time that starts with
/// one (`2024-03-01T07:00:00.000Z`).
#[must_use]
pub fn day_of(date: &str) -> Option<i64> {
    let date = date.get(..10)?;
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// Year, month (1–12) and day of the month (1–31) of `day`.
#[must_use]
pub fn ymd(day: i64) -> (i64, u32, u32) {
    // Howard Hinnant's civil_from_days.
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (
        y,
        u32::try_from(m).unwrap_or(1),
        u32::try_from(d).unwrap_or(1),
    )
}

/// `Today`, `Tomorrow`, `Yesterday`, else `Fri 12 Dec`.
#[must_use]
pub fn label(day: i64, today: i64) -> String {
    match day - today {
        0 => "Today".to_owned(),
        1 => "Tomorrow".to_owned(),
        -1 => "Yesterday".to_owned(),
        _ => {
            const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
            const MONTHS: [&str; 12] = [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ];
            // 1970-01-01 was a Thursday.
            let weekday = usize::try_from((day + 3).rem_euclid(7)).unwrap_or(0);
            let (_, month, date) = ymd(day);
            let month = MONTHS
                .get(month.saturating_sub(1) as usize)
                .copied()
                .unwrap_or("");
            format!("{} {date} {month}", WEEKDAYS[weekday])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows has no time zone files of its own; without any, times are UTC.
    #[test]
    fn time_zones_are_known() -> Result<(), jiff::Error> {
        jiff::tz::TimeZone::try_system()?;
        let nepal = jiff::tz::TimeZone::get("Asia/Kathmandu")?;
        let noon = jiff::Timestamp::from_second(1_766_750_400)?.to_zoned_datetime(nepal);
        assert_eq!(noon.strftime("%-I:%M %p").to_string(), "5:45 PM");
        Ok(())
    }

    #[test]
    fn tells_the_local_clock_time() {
        let (day, time) = local_time(1_752_195_600).unwrap_or_default();
        assert!(
            (day - 20_280).abs() <= 1,
            "within a day of 2025-07-11: {day}"
        );
        assert!(time.ends_with("AM") || time.ends_with("PM"), "{time}");
    }

    #[test]
    fn counts_days_both_ways() {
        assert_eq!(day_of("1970-01-01"), Some(0));
        assert_eq!(day_of("2000-03-01"), Some(11_017));
        assert_eq!(day_of("2024-02-29T23:59:00.000Z"), Some(19_782));
        assert_eq!(day_of("2024-13-01"), None);
        assert_eq!(day_of("soon"), None);
        assert_eq!(ymd(19_782), (2024, 2, 29));
        for day in [-1000, 0, 11_017, 19_782, 20_427, 60_000] {
            let (y, m, d) = ymd(day);
            assert_eq!(day_of(&format!("{y:04}-{m:02}-{d:02}")), Some(day));
        }
    }

    #[test]
    fn labels_days_near_today() {
        let today = 20_427; // Friday 5 December 2025
        assert_eq!(label(today, today), "Today");
        assert_eq!(label(today + 1, today), "Tomorrow");
        assert_eq!(label(today - 1, today), "Yesterday");
        assert_eq!(label(today + 6, today), "Thu 11 Dec");
    }
}
