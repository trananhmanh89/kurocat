//! What the statistics store and how each input event is counted.
//!
//! [`StatsData`] is the content of `stats.json`: one entry per local day, each split into work and
//! game. [`Recorder`] turns input events into those counts. It never stores which keys were
//! pressed in which order, only how often each key was pressed, so typed text cannot be rebuilt.

use super::date::{Date, LocalTime};
use crate::input_hook::InputEvent;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Version of the file format, written into `stats.json`.
pub const FORMAT_VERSION: u32 = 1;

/// Most apps kept per day. When a day has more, the app with the least input is merged into
/// [`OTHER_APPS`], so a day never grows without limit.
const MAX_APPS_PER_DAY: usize = 60;

/// Name used for apps merged together because a day had too many.
pub const OTHER_APPS: &str = "(other apps)";

/// Name used for input typed into a password field: which app it went to is not recorded.
pub const UNKNOWN_APP: &str = "(unknown)";

/// Decides whether input was hidden from KuroCat: more than a minute of use with fewer than
/// one key press or click per minute. Anyone really playing or typing does far more.
///
/// @param actions Key presses plus clicks that were seen.
/// @param seconds Foreground seconds.
/// @return True when the input looks hidden.
pub fn input_looks_hidden(actions: u64, seconds: u64) -> bool {
    seconds > 60 && actions * 60 < seconds
}

/// Counts for one kind of activity (work or game) over some time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ActivityStats {
    /// Physical key presses (auto-repeat while a key is held is not counted).
    pub keys: u64,
    /// Estimated number of typed words.
    pub words: u64,
    /// Left mouse button presses.
    pub left_clicks: u64,
    /// Right mouse button presses.
    pub right_clicks: u64,
    /// Middle mouse button presses.
    pub middle_clicks: u64,
    /// Mouse wheel steps (one notch of a normal wheel is one step).
    pub scroll_steps: u64,
    /// Minutes in which there was at least one key press, click or scroll.
    pub active_minutes: u64,
    /// Seconds an app of this kind was in the foreground while the user was not away. This is
    /// counted even when the keys cannot be seen (a game running as administrator).
    pub foreground_seconds: u64,
    /// Most key presses plus clicks within one minute.
    pub peak_apm: u64,
    /// How often each key was pressed, by Windows virtual-key code. Keys typed into password
    /// fields are not included.
    pub per_key: BTreeMap<u32, u64>,
    /// Key presses plus clicks for each hour of the day (24 entries, hour 0 first).
    pub per_hour: Vec<u64>,
}

impl ActivityStats {
    /// All mouse button presses.
    ///
    /// @return Left, right and middle clicks together.
    pub fn clicks(&self) -> u64 {
        self.left_clicks + self.right_clicks + self.middle_clicks
    }

    /// Key presses and clicks together.
    ///
    /// @return The number of actions.
    pub fn actions(&self) -> u64 {
        self.keys + self.clicks()
    }

    /// Average actions per active minute.
    ///
    /// @return Actions divided by active minutes, rounded; 0 when there were no active minutes.
    pub fn average_apm(&self) -> u64 {
        if self.active_minutes == 0 {
            0
        } else {
            (self.actions() as f64 / self.active_minutes as f64).round() as u64
        }
    }

    /// Reports whether nothing was counted.
    ///
    /// @return True when there were no key presses, clicks or scrolls.
    pub fn is_empty(&self) -> bool {
        self.actions() == 0 && self.scroll_steps == 0
    }

    /// Adds another period's counts to this one (used to build week, month and year totals).
    ///
    /// @param other The counts to add.
    pub fn add(&mut self, other: &ActivityStats) {
        self.keys += other.keys;
        self.words += other.words;
        self.left_clicks += other.left_clicks;
        self.right_clicks += other.right_clicks;
        self.middle_clicks += other.middle_clicks;
        self.scroll_steps += other.scroll_steps;
        self.active_minutes += other.active_minutes;
        self.foreground_seconds += other.foreground_seconds;
        self.peak_apm = self.peak_apm.max(other.peak_apm);
        for (vk, count) in &other.per_key {
            *self.per_key.entry(*vk).or_insert(0) += count;
        }
        for (hour, count) in other.per_hour.iter().enumerate() {
            self.add_to_hour(hour as u32, *count);
        }
    }

    /// Adds actions to one hour of the day.
    ///
    /// @param hour Hour, 0 to 23.
    /// @param count Actions to add.
    fn add_to_hour(&mut self, hour: u32, count: u64) {
        if self.per_hour.len() < 24 {
            self.per_hour.resize(24, 0);
        }
        if let Some(slot) = self.per_hour.get_mut(hour as usize) {
            *slot += count;
        }
    }

    /// The hour of the day with the most actions.
    ///
    /// @return The hour (0 to 23), or None when nothing was counted.
    pub fn busiest_hour(&self) -> Option<u32> {
        let mut best: Option<(u32, u64)> = None;
        for (hour, count) in self.per_hour.iter().enumerate() {
            if *count == 0 {
                continue;
            }
            let better = match best {
                Some((_, best_count)) => *count > best_count,
                None => true,
            };
            if better {
                best = Some((hour as u32, *count));
            }
        }
        best.map(|(hour, _)| hour)
    }

    /// The most pressed keys.
    ///
    /// @param limit How many keys to return at most.
    /// @return (virtual-key code, presses), most pressed first.
    pub fn top_keys(&self, limit: usize) -> Vec<(u32, u64)> {
        let mut keys: Vec<(u32, u64)> = self.per_key.iter().map(|(vk, count)| (*vk, *count)).collect();
        keys.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(&right.0)));
        keys.truncate(limit);
        keys
    }
}

/// Input that went to one app.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppUsage {
    /// Key presses.
    pub keys: u64,
    /// Mouse button presses.
    pub clicks: u64,
    /// Seconds in the foreground while the user was not away.
    pub seconds: u64,
    /// True when the app was counted as a game (the last time it was used that day).
    pub game: bool,
}

impl AppUsage {
    /// Reports whether the app was used while almost none of its input was seen. For a game
    /// this usually means it runs as administrator, which hides its input from KuroCat. The
    /// click that brings the window to the front is still seen, so a few actions are allowed.
    ///
    /// @return True after more than a minute in the foreground with fewer than one key press or
    ///         click per minute.
    pub fn input_not_visible(&self) -> bool {
        input_looks_hidden(self.keys + self.clicks, self.seconds)
    }
}

/// Everything counted on one local day.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DayStats {
    /// Input while not playing a game.
    pub work: ActivityStats,
    /// Input while a game was in the foreground.
    pub game: ActivityStats,
    /// Input per app, keyed by the app's exe name (e.g. "Code.exe").
    pub apps: BTreeMap<String, AppUsage>,
}

impl DayStats {
    /// Adds input to an app, merging the smallest app into [`OTHER_APPS`] when the day already
    /// lists too many.
    ///
    /// @param app The exe name.
    /// @param keys Key presses to add.
    /// @param clicks Clicks to add.
    /// @param game Whether the app counts as a game.
    /// @param seconds Foreground seconds to add.
    fn add_app_usage(&mut self, app: &str, keys: u64, clicks: u64, seconds: u64, game: bool) {
        if !self.apps.contains_key(app) && self.apps.len() >= MAX_APPS_PER_DAY {
            self.merge_smallest_app();
        }
        let usage = self.apps.entry(app.to_string()).or_default();
        usage.keys += keys;
        usage.clicks += clicks;
        usage.seconds += seconds;
        usage.game = game;
    }

    /// Moves the app with the least use into [`OTHER_APPS`].
    fn merge_smallest_app(&mut self) {
        let mut smallest: Option<(String, u64)> = None;
        for (name, usage) in &self.apps {
            if name == OTHER_APPS {
                continue;
            }
            let total = usage.keys + usage.clicks + usage.seconds;
            let smaller = match &smallest {
                Some((_, smallest_total)) => total < *smallest_total,
                None => true,
            };
            if smaller {
                smallest = Some((name.clone(), total));
            }
        }
        let Some((name, _)) = smallest else {
            return;
        };
        if let Some(removed) = self.apps.remove(&name) {
            let other = self.apps.entry(OTHER_APPS.to_string()).or_default();
            other.keys += removed.keys;
            other.clicks += removed.clicks;
            other.seconds += removed.seconds;
        }
    }
}

/// The whole statistics file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StatsData {
    /// File format version.
    pub version: u32,
    /// One entry per local day, keyed by "YYYY-MM-DD".
    pub days: BTreeMap<String, DayStats>,
}

impl Default for StatsData {
    /// An empty statistics file.
    ///
    /// @return No days yet.
    fn default() -> Self {
        StatsData { version: FORMAT_VERSION, days: BTreeMap::new() }
    }
}

/// The app in the foreground, as the statistics see it.
#[derive(Debug, Clone, PartialEq)]
pub struct CurrentApp {
    /// The app's exe name, e.g. "chrome.exe".
    pub exe: String,
    /// True when the app counts as a game.
    pub is_game: bool,
}

/// Keys that never start or end a word on their own: modifiers and toggles.
///
/// @param vk The virtual-key code.
/// @return True for Shift, Ctrl, Alt, Windows and Caps Lock.
fn is_modifier_key(vk: u32) -> bool {
    matches!(vk, 0x10 | 0x11 | 0x12 | 0x14 | 0x5B | 0x5C | 0xA0..=0xA5)
}

/// Keys that type part of a word: letters and digits (also on the numpad).
///
/// @param vk The virtual-key code.
/// @return True for A-Z, 0-9 and numpad 0-9.
fn is_word_key(vk: u32) -> bool {
    matches!(vk, 0x30..=0x39 | 0x41..=0x5A | 0x60..=0x69)
}

/// Keys that fix a typo inside a word without ending it.
///
/// @param vk The virtual-key code.
/// @return True for Backspace.
fn is_correction_key(vk: u32) -> bool {
    vk == 0x08
}

/// Turns input events into counts. Holds a little state between events: the current app, the
/// word being typed, held modifier keys and the actions in the current minute.
#[derive(Debug, Clone)]
pub struct Recorder {
    /// The counts, as saved to `stats.json`.
    pub data: StatsData,
    /// True when `data` changed since it was last saved.
    pub dirty: bool,
    /// The foreground app (None until the first check).
    current_app: Option<CurrentApp>,
    /// True while letters or digits were typed since the last word boundary.
    in_word: bool,
    /// Ctrl, Alt or Windows keys that are held, by virtual-key code.
    held_modifiers: Vec<u32>,
    /// (minute number, is game) of the last minute counted as active, for work and for game.
    last_active_minute: [Option<i64>; 2],
    /// (minute number, actions in that minute), for work and for game.
    minute_actions: [(i64, u64); 2],
    /// Foreground milliseconds not yet added as a whole second.
    foreground_carry_ms: u64,
}

impl Recorder {
    /// Creates a recorder that adds to existing counts.
    ///
    /// @param data Counts loaded from disk (or empty).
    /// @return The recorder.
    pub fn new(data: StatsData) -> Recorder {
        Recorder {
            data,
            dirty: false,
            current_app: None,
            in_word: false,
            held_modifiers: Vec::new(),
            last_active_minute: [None, None],
            minute_actions: [(i64::MIN, 0), (i64::MIN, 0)],
            foreground_carry_ms: 0,
        }
    }

    /// Adds time to the foreground app: to its own total and to the work or game total. Call it
    /// regularly with the time since the last call, but only while the user is not away.
    ///
    /// @param elapsed_ms Milliseconds since the last call.
    /// @param now The local time.
    pub fn add_foreground_time(&mut self, elapsed_ms: u64, now: LocalTime) {
        let Some(app) = self.current_app.clone() else {
            return;
        };
        self.foreground_carry_ms += elapsed_ms;
        let seconds = self.foreground_carry_ms / 1000;
        if seconds == 0 {
            return;
        }
        self.foreground_carry_ms %= 1000;
        self.activity_mut(now.date, app.is_game).foreground_seconds += seconds;
        self.day_mut(now.date).add_app_usage(&app.exe, 0, 0, seconds, app.is_game);
        self.dirty = true;
    }

    /// The foreground app as last reported.
    ///
    /// @return The app, or None before the first check.
    pub fn current_app(&self) -> Option<&CurrentApp> {
        self.current_app.as_ref()
    }

    /// Tells the recorder which app is in the foreground. Switching apps ends the word being
    /// typed.
    ///
    /// @param app The foreground app.
    /// @param now The local time.
    pub fn set_current_app(&mut self, app: CurrentApp, now: LocalTime) {
        let changed = match &self.current_app {
            Some(current) => current.exe != app.exe,
            None => true,
        };
        if changed {
            self.finish_word_if_typing(now);
            // A key-up can be lost while focus moves (for example Alt+Tab into a game that
            // swallows it), so start the new app with no modifier held.
            self.held_modifiers.clear();
        }
        self.current_app = Some(app);
    }

    /// Whether input right now counts as game input.
    ///
    /// @return True while a game is in the foreground.
    fn playing_game(&self) -> bool {
        match &self.current_app {
            Some(app) => app.is_game,
            None => false,
        }
    }

    /// Counts one input event.
    ///
    /// @param input The event from the hooks.
    /// @param now The local time of the event.
    pub fn record(&mut self, input: &InputEvent, now: LocalTime) {
        match input {
            InputEvent::KeyDown { vk, repeat, injected, .. } => {
                if *repeat || *injected {
                    return;
                }
                self.record_key(*vk, now);
            }
            InputEvent::KeyUp { vk, .. } => {
                self.held_modifiers.retain(|held| held != vk);
            }
            InputEvent::PrivacyTyping { injected } => {
                if *injected {
                    return;
                }
                // A password: count the press, but not which key, which app or any word.
                // Key-ups are not reported in a password field, so forget held modifiers too.
                self.in_word = false;
                self.held_modifiers.clear();
                let game = self.playing_game();
                let stats = self.activity_mut(now.date, game);
                stats.keys += 1;
                self.count_action(now, game);
                self.add_app(now.date, UNKNOWN_APP, 1, 0, game);
            }
            InputEvent::MouseDown { button } => {
                self.finish_word_if_typing(now);
                let game = self.playing_game();
                let stats = self.activity_mut(now.date, game);
                match button.as_str() {
                    "left" => stats.left_clicks += 1,
                    "right" => stats.right_clicks += 1,
                    "middle" => stats.middle_clicks += 1,
                    _ => return,
                }
                self.count_action(now, game);
                let app = self.current_app_name();
                self.add_app(now.date, &app, 0, 1, game);
            }
            InputEvent::MouseWheel { delta } => {
                let steps = ((*delta as i32).abs() / 120).max(1) as u64;
                let game = self.playing_game();
                self.activity_mut(now.date, game).scroll_steps += steps;
                self.count_active_minute(now, game);
                self.dirty = true;
            }
            InputEvent::MouseUp { .. } | InputEvent::MouseMove { .. } => {}
        }
    }

    /// Counts a physical key press.
    ///
    /// @param vk The virtual-key code.
    /// @param now The local time.
    fn record_key(&mut self, vk: u32, now: LocalTime) {
        let game = self.playing_game();
        let shortcut = !self.held_modifiers.is_empty();
        if matches!(vk, 0x11 | 0x12 | 0x5B | 0x5C | 0xA2..=0xA5) && !self.held_modifiers.contains(&vk) {
            self.held_modifiers.push(vk);
        }

        if game {
            // Keys in a game are not typing.
            self.in_word = false;
        } else if is_modifier_key(vk) || is_correction_key(vk) {
            // Neither starts nor ends a word.
        } else if is_word_key(vk) && !shortcut {
            self.in_word = true;
        } else {
            self.finish_word_if_typing(now);
        }

        let stats = self.activity_mut(now.date, game);
        stats.keys += 1;
        *stats.per_key.entry(vk).or_insert(0) += 1;
        self.count_action(now, game);
        let app = self.current_app_name();
        self.add_app(now.date, &app, 1, 0, game);
    }

    /// Counts a word if letters or digits were typed since the last boundary.
    ///
    /// @param now The local time.
    fn finish_word_if_typing(&mut self, now: LocalTime) {
        if !self.in_word {
            return;
        }
        self.in_word = false;
        self.activity_mut(now.date, false).words += 1;
        self.dirty = true;
    }

    /// Name of the foreground app for the per-app counts.
    ///
    /// @return The exe name, or [`UNKNOWN_APP`] before the first check.
    fn current_app_name(&self) -> String {
        match &self.current_app {
            Some(app) => app.exe.clone(),
            None => UNKNOWN_APP.to_string(),
        }
    }

    /// Adds input to the per-app counts of a day.
    ///
    /// @param date The day.
    /// @param app The exe name.
    /// @param keys Key presses.
    /// @param clicks Clicks.
    /// @param game Whether the app counts as a game.
    fn add_app(&mut self, date: Date, app: &str, keys: u64, clicks: u64, game: bool) {
        self.day_mut(date).add_app_usage(app, keys, clicks, 0, game);
        self.dirty = true;
    }

    /// Counts an action (key press or click) for the hour, the active minutes and the
    /// actions-per-minute peak.
    ///
    /// @param now The local time.
    /// @param game True for game input.
    fn count_action(&mut self, now: LocalTime, game: bool) {
        self.count_active_minute(now, game);
        let slot = if game { 1 } else { 0 };
        let minute = now.minute_number();
        let (counted_minute, count) = self.minute_actions[slot];
        let new_count = if counted_minute == minute { count + 1 } else { 1 };
        self.minute_actions[slot] = (minute, new_count);
        let stats = self.activity_mut(now.date, game);
        stats.peak_apm = stats.peak_apm.max(new_count);
        stats.add_to_hour(now.hour, 1);
        self.dirty = true;
    }

    /// Counts the current minute as active once.
    ///
    /// @param now The local time.
    /// @param game True for game input.
    fn count_active_minute(&mut self, now: LocalTime, game: bool) {
        let slot = if game { 1 } else { 0 };
        let minute = now.minute_number();
        if self.last_active_minute[slot] == Some(minute) {
            return;
        }
        self.last_active_minute[slot] = Some(minute);
        self.activity_mut(now.date, game).active_minutes += 1;
    }

    /// The counts of a day, created when missing.
    ///
    /// @param date The day.
    /// @return The day's counts.
    fn day_mut(&mut self, date: Date) -> &mut DayStats {
        self.data.days.entry(date.key()).or_default()
    }

    /// The work or game counts of a day, created when missing.
    ///
    /// @param date The day.
    /// @param game True for the game counts.
    /// @return The counts.
    fn activity_mut(&mut self, date: Date, game: bool) -> &mut ActivityStats {
        let day = self.day_mut(date);
        if game {
            &mut day.game
        } else {
            &mut day.work
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fixed time for tests.
    fn at(hour: u32, minute: u32) -> LocalTime {
        LocalTime { date: Date::new(2026, 12, 8), hour, minute }
    }

    /// A physical key press.
    fn key(vk: u32) -> InputEvent {
        InputEvent::KeyDown { vk, scan: 0, repeat: false, injected: false }
    }

    /// A key release.
    fn key_up(vk: u32) -> InputEvent {
        InputEvent::KeyUp { vk, scan: 0 }
    }

    /// Types text made of capital letters and spaces.
    fn type_text(recorder: &mut Recorder, text: &str, time: LocalTime) {
        for character in text.chars() {
            recorder.record(&key(character as u32), time);
        }
    }

    /// A recorder with a foreground app.
    fn recorder_in(exe: &str, is_game: bool) -> Recorder {
        let mut recorder = Recorder::new(StatsData::default());
        recorder.set_current_app(CurrentApp { exe: exe.to_string(), is_game }, at(8, 0));
        recorder
    }

    #[test]
    fn counts_keys_words_and_ignores_repeats_and_injected_keys() {
        let mut recorder = recorder_in("Code.exe", false);
        type_text(&mut recorder, "HELLO WORLD ", at(9, 0));
        recorder.record(&InputEvent::KeyDown { vk: 0x41, scan: 0, repeat: true, injected: false }, at(9, 0));
        recorder.record(&InputEvent::KeyDown { vk: 0x41, scan: 0, repeat: false, injected: true }, at(9, 0));

        let day = &recorder.data.days["2026-12-08"];
        assert_eq!(day.work.keys, 12);
        assert_eq!(day.work.words, 2);
        assert_eq!(day.work.per_key[&0x20], 2);
        assert_eq!(day.apps["Code.exe"].keys, 12);
        assert!(day.game.is_empty());
    }

    #[test]
    fn backspace_keeps_the_word_and_shortcuts_do_not_start_one() {
        let mut recorder = recorder_in("notepad.exe", false);
        type_text(&mut recorder, "TEZ", at(9, 0));
        recorder.record(&key(0x08), at(9, 0));
        type_text(&mut recorder, "ST ", at(9, 0));
        // Ctrl+S after the word, then Space: no extra word.
        recorder.record(&key(0xA2), at(9, 0));
        recorder.record(&key(0x53), at(9, 0));
        recorder.record(&key_up(0xA2), at(9, 0));
        recorder.record(&key(0x20), at(9, 0));
        assert_eq!(recorder.data.days["2026-12-08"].work.words, 1);
    }

    #[test]
    fn a_click_or_app_switch_ends_the_word() {
        let mut recorder = recorder_in("chrome.exe", false);
        type_text(&mut recorder, "HI", at(9, 0));
        recorder.record(&InputEvent::MouseDown { button: "left".to_string() }, at(9, 0));
        type_text(&mut recorder, "OK", at(9, 0));
        recorder.set_current_app(CurrentApp { exe: "Code.exe".to_string(), is_game: false }, at(9, 0));
        let day = &recorder.data.days["2026-12-08"];
        assert_eq!(day.work.words, 2);
        assert_eq!(day.work.left_clicks, 1);
        assert_eq!(day.apps["chrome.exe"].clicks, 1);
    }

    #[test]
    fn game_input_is_counted_apart_without_words() {
        let mut recorder = recorder_in("VALORANT-Win64-Shipping.exe", true);
        type_text(&mut recorder, "WASD ", at(21, 0));
        recorder.record(&InputEvent::MouseDown { button: "left".to_string() }, at(21, 0));
        recorder.record(&InputEvent::MouseDown { button: "right".to_string() }, at(21, 1));
        let day = &recorder.data.days["2026-12-08"];
        assert_eq!(day.game.keys, 5);
        assert_eq!(day.game.words, 0);
        assert_eq!(day.game.clicks(), 2);
        assert_eq!(day.game.active_minutes, 2);
        assert_eq!(day.game.peak_apm, 6);
        assert_eq!(day.game.per_hour[21], 7);
        assert!(day.work.is_empty());
        assert!(day.apps["VALORANT-Win64-Shipping.exe"].game);
    }

    #[test]
    fn password_typing_counts_presses_only() {
        let mut recorder = recorder_in("chrome.exe", false);
        for _ in 0..8 {
            recorder.record(&InputEvent::PrivacyTyping { injected: false }, at(9, 0));
        }
        recorder.record(&InputEvent::PrivacyTyping { injected: true }, at(9, 0));
        let day = &recorder.data.days["2026-12-08"];
        assert_eq!(day.work.keys, 8);
        assert!(day.work.per_key.is_empty());
        assert_eq!(day.work.words, 0);
        assert_eq!(day.apps[UNKNOWN_APP].keys, 8);
        assert!(!day.apps.contains_key("chrome.exe"));
    }

    #[test]
    fn scrolls_count_wheel_steps() {
        let mut recorder = recorder_in("chrome.exe", false);
        recorder.record(&InputEvent::MouseWheel { delta: -240 }, at(9, 0));
        recorder.record(&InputEvent::MouseWheel { delta: 30 }, at(9, 0));
        assert_eq!(recorder.data.days["2026-12-08"].work.scroll_steps, 3);
    }

    #[test]
    fn too_many_apps_are_merged() {
        let mut recorder = recorder_in("first.exe", false);
        for index in 0..(MAX_APPS_PER_DAY + 5) {
            recorder.set_current_app(CurrentApp { exe: format!("app{}.exe", index), is_game: false }, at(9, 0));
            recorder.record(&key(0x41), at(9, 0));
        }
        let day = &recorder.data.days["2026-12-08"];
        assert!(day.apps.len() <= MAX_APPS_PER_DAY + 1);
        let total: u64 = day.apps.values().map(|usage| usage.keys).sum();
        assert_eq!(total, (MAX_APPS_PER_DAY + 5) as u64);
    }

    #[test]
    fn foreground_time_goes_to_the_app_and_its_kind() {
        let mut recorder = recorder_in("Client-Win64-Shipping.exe", true);
        for _ in 0..250 {
            recorder.add_foreground_time(500, at(21, 0));
        }
        recorder.set_current_app(CurrentApp { exe: "Code.exe".to_string(), is_game: false }, at(21, 3));
        recorder.add_foreground_time(1700, at(21, 3));
        let day = &recorder.data.days["2026-12-08"];
        assert_eq!(day.game.foreground_seconds, 125);
        assert_eq!(day.apps["Client-Win64-Shipping.exe"].seconds, 125);
        assert!(day.apps["Client-Win64-Shipping.exe"].input_not_visible());
        assert_eq!(day.work.foreground_seconds, 1);
        assert_eq!(day.apps["Code.exe"].seconds, 1);
    }

    #[test]
    fn hidden_input_allows_the_focus_click() {
        // Two minutes of Wuthering Waves where only the click that focused it was seen.
        let usage = AppUsage { keys: 0, clicks: 1, seconds: 119, game: true };
        assert!(usage.input_not_visible());
        // Real play: many actions per minute.
        assert!(!input_looks_hidden(300, 119));
        // Too short to tell.
        assert!(!input_looks_hidden(0, 45));
    }

    #[test]
    fn totals_add_up() {
        let mut first = ActivityStats { keys: 10, peak_apm: 50, ..Default::default() };
        first.per_key.insert(0x41, 4);
        first.add_to_hour(9, 10);
        let mut second = ActivityStats { keys: 5, left_clicks: 2, peak_apm: 70, ..Default::default() };
        second.per_key.insert(0x41, 1);
        second.add_to_hour(9, 7);
        first.add(&second);
        assert_eq!(first.keys, 15);
        assert_eq!(first.actions(), 17);
        assert_eq!(first.peak_apm, 70);
        assert_eq!(first.per_key[&0x41], 5);
        assert_eq!(first.busiest_hour(), Some(9));
    }
}
