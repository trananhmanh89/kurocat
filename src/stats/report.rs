//! Totals for today, this week, this month, this year and all time, as menu text and as JSON
//! for the MCP `get_stats` tool.

use super::date::Date;
use super::model::{ActivityStats, AppUsage, StatsData};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// A span of days to add up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period {
    /// Only today.
    Today,
    /// Monday of this week up to today.
    Week,
    /// The first of this month up to today.
    Month,
    /// 1 January of this year up to today.
    Year,
    /// Every day ever counted.
    All,
}

impl Period {
    /// All periods, shortest first.
    pub const ALL: [Period; 5] = [Period::Today, Period::Week, Period::Month, Period::Year, Period::All];

    /// Menu title of the period.
    ///
    /// @return For example "This week".
    pub fn title(&self) -> &'static str {
        match self {
            Period::Today => "Today",
            Period::Week => "This week",
            Period::Month => "This month",
            Period::Year => "This year",
            Period::All => "All time",
        }
    }

    /// Key of the period in the MCP result.
    ///
    /// @return For example "week".
    pub fn json_key(&self) -> &'static str {
        match self {
            Period::Today => "today",
            Period::Week => "week",
            Period::Month => "month",
            Period::Year => "year",
            Period::All => "all",
        }
    }

    /// First day of the period.
    ///
    /// @param today Today's date.
    /// @return The first day, or None for all time.
    pub fn first_day(&self, today: Date) -> Option<Date> {
        match self {
            Period::Today => Some(today),
            Period::Week => Some(today.start_of_week()),
            Period::Month => Some(Date::new(today.year, today.month, 1)),
            Period::Year => Some(Date::new(today.year, 1, 1)),
            Period::All => None,
        }
    }
}

/// The totals of one period.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Summary {
    /// Input while not playing.
    pub work: ActivityStats,
    /// Input while playing.
    pub game: ActivityStats,
    /// Input per app.
    pub apps: BTreeMap<String, AppUsage>,
    /// Days with any input.
    pub active_days: u64,
}

impl Summary {
    /// The apps with the most input.
    ///
    /// @param limit How many apps to return at most.
    /// @return (exe name, usage), most input first.
    pub fn top_apps(&self, limit: usize) -> Vec<(String, AppUsage)> {
        let mut apps: Vec<(String, AppUsage)> = Vec::new();
        for (name, usage) in &self.apps {
            apps.push((name.clone(), usage.clone()));
        }
        sort_apps_by_use(&mut apps);
        apps.truncate(limit);
        apps
    }

    /// The games played, longest first.
    ///
    /// @param limit How many games to return at most.
    /// @return (exe name, usage) of apps counted as games.
    pub fn top_games(&self, limit: usize) -> Vec<(String, AppUsage)> {
        let mut games: Vec<(String, AppUsage)> = Vec::new();
        for (name, usage) in &self.apps {
            if usage.game {
                games.push((name.clone(), usage.clone()));
            }
        }
        sort_apps_by_use(&mut games);
        games.truncate(limit);
        games
    }
}

/// Sorts apps by foreground time, then by key presses plus clicks, most used first.
///
/// @param apps The apps to sort.
fn sort_apps_by_use(apps: &mut [(String, AppUsage)]) {
    apps.sort_by(|left, right| {
        let left_actions = left.1.keys + left.1.clicks;
        let right_actions = right.1.keys + right.1.clicks;
        right
            .1
            .seconds
            .cmp(&left.1.seconds)
            .then(right_actions.cmp(&left_actions))
            .then(left.0.cmp(&right.0))
    });
}

/// A friendlier name for some game exes whose file name does not say which game they are.
///
/// @param exe The exe name.
/// @return The game's name, or the exe name itself.
pub fn display_name(exe: &str) -> String {
    let name = match exe.to_lowercase().as_str() {
        "client-win64-shipping.exe" => "Wuthering Waves",
        "deltaforceclient-win64-shipping.exe" => "Delta Force",
        "valorant-win64-shipping.exe" => "Valorant",
        "tslgame.exe" => "PUBG",
        "r5apex.exe" | "r5apex_dx12.exe" => "Apex Legends",
        "yuanshen.exe" | "genshinimpact.exe" => "Genshin Impact",
        "starrail.exe" => "Honkai: Star Rail",
        "zenlesszonezero.exe" => "Zenless Zone Zero",
        _ => "",
    };
    if name.is_empty() {
        exe.to_string()
    } else {
        name.to_string()
    }
}

/// Writes a number of seconds as hours and minutes.
///
/// @param seconds The seconds.
/// @return For example "3h 05m", "42m" or "0m".
pub fn format_seconds(seconds: u64) -> String {
    format_minutes(seconds / 60)
}

/// Adds up the days of a period.
///
/// @param data The statistics.
/// @param period Which days to add.
/// @param today Today's date.
/// @return The totals.
pub fn summarize(data: &StatsData, period: Period, today: Date) -> Summary {
    let first_day = period.first_day(today);
    let mut summary = Summary::default();
    for (key, day) in &data.days {
        let Some(date) = Date::parse(key) else {
            continue;
        };
        if date > today {
            continue;
        }
        if let Some(first) = first_day {
            if date < first {
                continue;
            }
        }
        summary.work.add(&day.work);
        summary.game.add(&day.game);
        for (name, usage) in &day.apps {
            let total = summary.apps.entry(name.clone()).or_default();
            total.keys += usage.keys;
            total.clicks += usage.clicks;
            total.seconds += usage.seconds;
            total.game = total.game || usage.game;
        }
        let used = !day.work.is_empty()
            || !day.game.is_empty()
            || day.work.foreground_seconds > 0
            || day.game.foreground_seconds > 0;
        if used {
            summary.active_days += 1;
        }
    }
    summary
}

/// Writes a number with thousands separators.
///
/// @param value The number.
/// @return For example "12,345".
pub fn format_count(value: u64) -> String {
    let digits = value.to_string();
    let mut result = String::new();
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            result.push(',');
        }
        result.push(character);
    }
    result
}

/// Writes a number of minutes as hours and minutes.
///
/// @param minutes The minutes.
/// @return For example "3h 05m" or "42m".
pub fn format_minutes(minutes: u64) -> String {
    if minutes < 60 {
        format!("{}m", minutes)
    } else {
        format!("{}h {:02}m", minutes / 60, minutes % 60)
    }
}

/// A readable name for a key.
///
/// @param vk The virtual-key code.
/// @return For example "Space", "E" or "Enter".
pub fn key_name(vk: u32) -> String {
    let named = match vk {
        0x08 => "Backspace",
        0x09 => "Tab",
        0x0D => "Enter",
        0x10D => "Num Enter",
        0x10 | 0xA0 => "Shift",
        0xA1 => "Right Shift",
        0x11 | 0xA2 => "Ctrl",
        0xA3 => "Right Ctrl",
        0x12 | 0xA4 => "Alt",
        0xA5 => "Right Alt",
        0x14 => "Caps Lock",
        0x1B => "Esc",
        0x20 => "Space",
        0x21 => "Page Up",
        0x22 => "Page Down",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0x2C => "Print Screen",
        0x2D => "Insert",
        0x2E => "Delete",
        0x5B | 0x5C => "Win",
        0x5D => "Menu",
        0xBA => ";",
        0xBB => "=",
        0xBC => ",",
        0xBD => "-",
        0xBE => ".",
        0xBF => "/",
        0xC0 => "`",
        0xDB => "[",
        0xDC => "\\",
        0xDD => "]",
        0xDE => "'",
        _ => "",
    };
    if !named.is_empty() {
        return named.to_string();
    }
    if (0x30..=0x39).contains(&vk) || (0x41..=0x5A).contains(&vk) {
        if let Some(character) = char::from_u32(vk) {
            return character.to_string();
        }
    }
    if (0x60..=0x69).contains(&vk) {
        return format!("Num {}", vk - 0x60);
    }
    if (0x70..=0x87).contains(&vk) {
        return format!("F{}", vk - 0x6F);
    }
    format!("Key 0x{:02X}", vk)
}

/// The counts of one activity as JSON.
///
/// @param stats The counts.
/// @return A JSON object.
fn activity_json(stats: &ActivityStats) -> Value {
    let mut top_keys: Vec<Value> = Vec::new();
    for (vk, count) in stats.top_keys(15) {
        top_keys.push(json!({ "key": key_name(vk), "vk": vk, "count": count }));
    }
    json!({
        "keys": stats.keys,
        "words": stats.words,
        "clicks": stats.clicks(),
        "leftClicks": stats.left_clicks,
        "rightClicks": stats.right_clicks,
        "middleClicks": stats.middle_clicks,
        "scrollSteps": stats.scroll_steps,
        "activeMinutes": stats.active_minutes,
        "foregroundMinutes": stats.foreground_seconds / 60,
        "averageApm": stats.average_apm(),
        "peakApm": stats.peak_apm,
        "busiestHour": stats.busiest_hour(),
        "topKeys": top_keys,
    })
}

/// A period's totals as JSON.
///
/// @param summary The totals.
/// @param period The period.
/// @param today Today's date.
/// @return A JSON object.
pub fn summary_json(summary: &Summary, period: Period, today: Date) -> Value {
    let mut apps: Vec<Value> = Vec::new();
    for (name, usage) in summary.top_apps(15) {
        apps.push(json!({
            "app": name,
            "name": display_name(&name),
            "minutes": usage.seconds / 60,
            "keys": usage.keys,
            "clicks": usage.clicks,
            "game": usage.game,
            "inputNotVisible": usage.input_not_visible(),
        }));
    }
    let from = match period.first_day(today) {
        Some(first) => Some(first.key()),
        None => None,
    };
    json!({
        "from": from,
        "to": today.key(),
        "activeDays": summary.active_days,
        "work": activity_json(&summary.work),
        "game": activity_json(&summary.game),
        "topApps": apps,
    })
}

/// Per-day totals for the last days, oldest first, for charts.
///
/// @param data The statistics.
/// @param today Today's date.
/// @param day_count How many days, today included.
/// @return A JSON array with one object per day (days without input included, with zeros).
pub fn daily_json(data: &StatsData, today: Date, day_count: u32) -> Value {
    let mut days: Vec<Value> = Vec::new();
    for offset in (0..day_count as i64).rev() {
        let date = today.add_days(-offset);
        let key = date.key();
        let (work, game) = match data.days.get(&key) {
            Some(day) => (day.work.clone(), day.game.clone()),
            None => (ActivityStats::default(), ActivityStats::default()),
        };
        days.push(json!({
            "date": key,
            "work": { "keys": work.keys, "words": work.words, "clicks": work.clicks(), "activeMinutes": work.active_minutes, "foregroundMinutes": work.foreground_seconds / 60 },
            "game": { "keys": game.keys, "clicks": game.clicks(), "activeMinutes": game.active_minutes, "peakApm": game.peak_apm, "foregroundMinutes": game.foreground_seconds / 60 },
        }));
    }
    Value::Array(days)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::model::{input_looks_hidden, DayStats};

    /// A day with some work keys.
    fn day_with_keys(keys: u64) -> DayStats {
        let mut day = DayStats::default();
        day.work.keys = keys;
        day
    }

    #[test]
    fn periods_pick_the_right_days() {
        let mut data = StatsData::default();
        data.days.insert("2025-12-31".to_string(), day_with_keys(1));
        data.days.insert("2026-11-30".to_string(), day_with_keys(10));
        data.days.insert("2026-12-01".to_string(), day_with_keys(100));
        data.days.insert("2026-12-07".to_string(), day_with_keys(1000));
        data.days.insert("2026-12-08".to_string(), day_with_keys(10000));
        let today = Date::new(2026, 12, 8);
        assert_eq!(summarize(&data, Period::Today, today).work.keys, 10000);
        assert_eq!(summarize(&data, Period::Week, today).work.keys, 11000);
        assert_eq!(summarize(&data, Period::Month, today).work.keys, 11100);
        assert_eq!(summarize(&data, Period::Year, today).work.keys, 11110);
        assert_eq!(summarize(&data, Period::All, today).work.keys, 11111);
        assert_eq!(summarize(&data, Period::All, today).active_days, 5);
    }

    #[test]
    fn numbers_and_durations_read_well() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1000), "1,000");
        assert_eq!(format_count(1234567), "1,234,567");
        assert_eq!(format_minutes(42), "42m");
        assert_eq!(format_minutes(185), "3h 05m");
    }

    #[test]
    fn keys_have_names() {
        assert_eq!(key_name(0x20), "Space");
        assert_eq!(key_name(0x45), "E");
        assert_eq!(key_name(0x31), "1");
        assert_eq!(key_name(0x70), "F1");
        assert_eq!(key_name(0x61), "Num 1");
    }

    #[test]
    fn games_with_hidden_keys_keep_play_time() {
        let mut day = DayStats::default();
        day.game.foreground_seconds = 4500;
        day.apps.insert(
            "Client-Win64-Shipping.exe".to_string(),
            AppUsage { keys: 0, clicks: 0, seconds: 4500, game: true },
        );
        let mut data = StatsData::default();
        data.days.insert("2026-12-08".to_string(), day);
        let summary = summarize(&data, Period::Today, Date::new(2026, 12, 8));
        let games = summary.top_games(4);
        assert_eq!(games.len(), 1);
        assert_eq!(display_name(&games[0].0), "Wuthering Waves");
        assert!(games[0].1.input_not_visible());
        assert!(input_looks_hidden(summary.game.actions(), summary.game.foreground_seconds));
    }

    #[test]
    fn daily_series_fills_missing_days() {
        let mut data = StatsData::default();
        data.days.insert("2026-12-08".to_string(), day_with_keys(5));
        let series = daily_json(&data, Date::new(2026, 12, 8), 3);
        let days = series.as_array().unwrap();
        assert_eq!(days.len(), 3);
        assert_eq!(days[0]["date"], "2026-12-06");
        assert_eq!(days[2]["work"]["keys"], 5);
    }
}
