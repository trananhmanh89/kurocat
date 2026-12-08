//! Local calendar dates for the statistics: today's date, day keys ("2026-12-08") and the
//! start of the week, month and year. No time-zone library is needed: Windows gives the local
//! time and the rest is plain calendar arithmetic.

/// A calendar date in local time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    /// Full year, e.g. 2026.
    pub year: i32,
    /// Month, 1 to 12.
    pub month: u32,
    /// Day of the month, 1 to 31.
    pub day: u32,
}

/// The local date and time of day, to the minute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    /// Today's date.
    pub date: Date,
    /// Hour, 0 to 23.
    pub hour: u32,
    /// Minute, 0 to 59.
    pub minute: u32,
}

impl LocalTime {
    /// Reads the current local time from Windows.
    ///
    /// @return The local date, hour and minute.
    pub fn now() -> LocalTime {
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        use windows_sys::Win32::Foundation::SYSTEMTIME;

        let mut system_time = SYSTEMTIME {
            wYear: 0,
            wMonth: 0,
            wDayOfWeek: 0,
            wDay: 0,
            wHour: 0,
            wMinute: 0,
            wSecond: 0,
            wMilliseconds: 0,
        };
        unsafe {
            GetLocalTime(&mut system_time);
        }
        LocalTime {
            date: Date {
                year: system_time.wYear as i32,
                month: system_time.wMonth as u32,
                day: system_time.wDay as u32,
            },
            hour: system_time.wHour as u32,
            minute: system_time.wMinute as u32,
        }
    }

    /// A number that grows by one every minute. Two times in the same minute give the same
    /// number, which is how "active minutes" and actions per minute are counted.
    ///
    /// @return Minutes since 1970-01-01 00:00 local time.
    pub fn minute_number(&self) -> i64 {
        self.date.days_since_epoch() * 1440 + self.hour as i64 * 60 + self.minute as i64
    }
}

impl Date {
    /// Creates a date.
    ///
    /// @param year Full year.
    /// @param month Month, 1 to 12.
    /// @param day Day of the month.
    /// @return The date.
    pub fn new(year: i32, month: u32, day: u32) -> Date {
        Date { year, month, day }
    }

    /// Reads a day key written by [`Date::key`].
    ///
    /// @param text A date as "YYYY-MM-DD".
    /// @return The date, or None when the text is not a valid date.
    pub fn parse(text: &str) -> Option<Date> {
        let mut parts = text.trim().split('-');
        let year = parts.next()?.parse::<i32>().ok()?;
        let month = parts.next()?.parse::<u32>().ok()?;
        let day = parts.next()?.parse::<u32>().ok()?;
        if parts.next().is_some() {
            return None;
        }
        if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
            return None;
        }
        Some(Date { year, month, day })
    }

    /// The key used for this day in the statistics file.
    ///
    /// @return The date as "YYYY-MM-DD".
    pub fn key(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// Counts days from 1970-01-01 (which gives 0) to this date.
    ///
    /// @return The day number; negative before 1970.
    pub fn days_since_epoch(&self) -> i64 {
        let year = if self.month <= 2 { self.year as i64 - 1 } else { self.year as i64 };
        let era = if year >= 0 { year } else { year - 399 } / 400;
        let year_of_era = year - era * 400;
        let month = self.month as i64;
        let month_from_march = if month > 2 { month - 3 } else { month + 9 };
        let day_of_year = (153 * month_from_march + 2) / 5 + self.day as i64 - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        era * 146097 + day_of_era - 719468
    }

    /// Turns a day number from [`Date::days_since_epoch`] back into a date.
    ///
    /// @param days Days since 1970-01-01.
    /// @return The date.
    pub fn from_days_since_epoch(days: i64) -> Date {
        let shifted = days + 719468;
        let era = if shifted >= 0 { shifted } else { shifted - 146096 } / 146097;
        let day_of_era = shifted - era * 146097;
        let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let month_from_march = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
        let month = if month_from_march < 10 { month_from_march + 3 } else { month_from_march - 9 };
        let year = year_of_era + era * 400 + if month <= 2 { 1 } else { 0 };
        Date { year: year as i32, month: month as u32, day: day as u32 }
    }

    /// Moves the date by a number of days.
    ///
    /// @param days Days to add (negative to go back).
    /// @return The new date.
    pub fn add_days(&self, days: i64) -> Date {
        Date::from_days_since_epoch(self.days_since_epoch() + days)
    }

    /// Day of the week.
    ///
    /// @return 0 for Monday up to 6 for Sunday.
    pub fn weekday_from_monday(&self) -> u32 {
        // 1970-01-01 was a Thursday.
        (self.days_since_epoch() + 3).rem_euclid(7) as u32
    }

    /// The Monday of this date's week (weeks start on Monday).
    ///
    /// @return The Monday on or before this date.
    pub fn start_of_week(&self) -> Date {
        self.add_days(-(self.weekday_from_monday() as i64))
    }
}

/// Reports whether a year has 29 February.
///
/// @param year Full year.
/// @return True for a leap year.
fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Number of days in a month.
///
/// @param year Full year.
/// @param month Month, 1 to 12.
/// @return 28 to 31.
fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_numbers_round_trip() {
        assert_eq!(Date::new(1970, 1, 1).days_since_epoch(), 0);
        assert_eq!(Date::new(2000, 3, 1).days_since_epoch(), 11017);
        for days in [-1000, -1, 0, 59, 60, 11016, 11017, 20000, 20795] {
            let date = Date::from_days_since_epoch(days);
            assert_eq!(date.days_since_epoch(), days);
        }
        assert_eq!(Date::new(2024, 2, 28).add_days(1), Date::new(2024, 2, 29));
        assert_eq!(Date::new(2026, 12, 31).add_days(1), Date::new(2027, 1, 1));
    }

    #[test]
    fn weeks_start_on_monday() {
        // 2026-12-08 is a Tuesday.
        let tuesday = Date::new(2026, 12, 8);
        assert_eq!(tuesday.weekday_from_monday(), 1);
        assert_eq!(tuesday.start_of_week(), Date::new(2026, 12, 7));
        let sunday = Date::new(2026, 12, 13);
        assert_eq!(sunday.start_of_week(), Date::new(2026, 12, 7));
        // A week that crosses the new year.
        assert_eq!(Date::new(2027, 1, 1).start_of_week(), Date::new(2026, 12, 28));
    }

    #[test]
    fn keys_parse_and_format() {
        let date = Date::new(2026, 3, 5);
        assert_eq!(date.key(), "2026-03-05");
        assert_eq!(Date::parse("2026-03-05"), Some(date));
        assert_eq!(Date::parse("2026-02-30"), None);
        assert_eq!(Date::parse("2026-13-01"), None);
        assert_eq!(Date::parse("hello"), None);
    }
}
