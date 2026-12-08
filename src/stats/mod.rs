//! Keyboard and mouse statistics: key presses, estimated words, clicks and scrolls per day,
//! split into work and games, with totals for the week, month and year.
//!
//! The counts are kept in `%APPDATA%\kuro-cat-pet\stats.json`, which only the running pet
//! writes (every 30 seconds and when it quits). Which app is in the foreground is checked twice a
//! second without opening the app's process (see [`foreground`]).
//!
//! Use [`start`] once at start-up, [`record_input`] for every input event, and [`save_now`]
//! before quitting. Menus use [`current_app`]; MCP uses [`mcp_report`].

pub mod date;
pub mod foreground;
pub mod model;
pub mod report;

use crate::app;
use crate::config::{app_data_dir, write_file_atomically};
use crate::input_hook::InputEvent;
use date::LocalTime;
use model::{CurrentApp, Recorder, StatsData};
use report::Period;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How often the foreground app is checked.
const FOREGROUND_CHECK_INTERVAL: Duration = Duration::from_millis(500);

/// How many foreground checks between two saves (60 × 0.5 s = 30 s).
const CHECKS_BETWEEN_SAVES: u32 = 60;

/// Longest gap between two checks that still counts as foreground time. Longer gaps happen
/// when the PC sleeps.
const MAX_COUNTED_GAP: Duration = Duration::from_secs(2);

/// After this long without any keyboard or mouse input the user counts as away, and foreground
/// time stops adding up.
const AWAY_AFTER: Duration = Duration::from_secs(180);

/// Reports whether the user has been away from the keyboard and mouse. Windows keeps the time of
/// the last input for the whole session, including input to games running as administrator,
/// whose keys KuroCat itself cannot see.
///
/// @return True after [`AWAY_AFTER`] without input.
fn user_is_away() -> bool {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return false;
    }
    let idle_ms = unsafe { GetTickCount() }.wrapping_sub(info.dwTime);
    idle_ms as u64 >= AWAY_AFTER.as_millis() as u64
}

/// The counts of the running pet. Not set in `--mcp` mode, which reads the file instead.
static RECORDER: OnceLock<Mutex<Recorder>> = OnceLock::new();

/// Mirrors the "count keys and clicks" setting, so recording does not need the settings lock.
static ENABLED: AtomicBool = AtomicBool::new(true);

/// Makes sure two saves never write the file at the same time.
static SAVE_LOCK: Mutex<()> = Mutex::new(());

/// Path of the statistics file.
///
/// @return `%APPDATA%\kuro-cat-pet\stats.json`.
pub fn stats_path() -> PathBuf {
    app_data_dir().join("stats.json")
}

/// Loads the statistics file. A file that cannot be read as statistics is renamed to
/// `stats.json.bad` (so it is not overwritten) and counting starts again from zero.
///
/// @return The saved counts, or empty counts.
fn load_from_disk() -> StatsData {
    let path = stats_path();
    let Ok(content) = std::fs::read_to_string(&path) else {
        return StatsData::default();
    };
    match serde_json::from_str::<StatsData>(&content) {
        Ok(data) => data,
        Err(_) => {
            let mut bad_name = path.as_os_str().to_owned();
            bad_name.push(".bad");
            let _ = std::fs::rename(&path, PathBuf::from(bad_name));
            StatsData::default()
        }
    }
}

/// Starts counting: loads the saved counts and starts the thread that watches the foreground
/// app and saves every 30 seconds. Call once, after the app state exists.
pub fn start() {
    let recorder = Recorder::new(load_from_disk());
    if RECORDER.set(Mutex::new(recorder)).is_err() {
        return;
    }
    ENABLED.store(app::settings().stats_enabled, Ordering::Relaxed);

    std::thread::spawn(move || {
        let own_process_id = std::process::id();
        let mut exe_cache = foreground::ExeNameCache::default();
        let mut checks: u32 = 0;
        let mut last_check = Instant::now();
        loop {
            std::thread::sleep(FOREGROUND_CHECK_INTERVAL);
            let elapsed = last_check.elapsed();
            last_check = Instant::now();
            let settings = app::settings();
            ENABLED.store(settings.stats_enabled, Ordering::Relaxed);
            let paused = app::state().paused_guard.load(Ordering::Relaxed);
            if settings.stats_enabled && !paused {
                let found = foreground::read_foreground(own_process_id, &mut exe_cache);
                let now = LocalTime::now();
                if let Some(lock) = RECORDER.get() {
                    if let Ok(mut recorder) = lock.lock() {
                        if let Some(info) = found {
                            let is_game = foreground::classify_as_game(
                                &info.exe,
                                info.fullscreen,
                                &settings.game_apps,
                                &settings.non_game_apps,
                            );
                            recorder.set_current_app(CurrentApp { exe: info.exe, is_game }, now);
                        }
                        // A long gap means the PC slept: that time is not use.
                        if elapsed <= MAX_COUNTED_GAP && !user_is_away() {
                            recorder.add_foreground_time(elapsed.as_millis() as u64, now);
                        }
                    }
                }
            }
            checks += 1;
            if checks >= CHECKS_BETWEEN_SAVES {
                checks = 0;
                save_now();
            }
        }
    });
}

/// Counts one input event. Does nothing before [`start`] or while counting is turned off.
///
/// @param input The event from the hooks.
pub fn record_input(input: &InputEvent) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    if matches!(input, InputEvent::MouseMove { .. } | InputEvent::MouseUp { .. }) {
        return;
    }
    let Some(lock) = RECORDER.get() else {
        return;
    };
    if let Ok(mut recorder) = lock.lock() {
        recorder.record(input, LocalTime::now());
    }
}

/// Writes the counts to disk if they changed since the last save.
pub fn save_now() {
    let Some(lock) = RECORDER.get() else {
        return;
    };
    let _save_guard = SAVE_LOCK.lock();
    let json_text = {
        let Ok(mut recorder) = lock.lock() else {
            return;
        };
        if !recorder.dirty {
            return;
        }
        let Ok(text) = serde_json::to_string(&recorder.data) else {
            return;
        };
        recorder.dirty = false;
        text
    };
    let path = stats_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if write_file_atomically(&path, &json_text).is_err() {
        // Try again at the next save.
        if let Ok(mut recorder) = lock.lock() {
            recorder.dirty = true;
        }
    }
}

/// The foreground app as the statistics last saw it.
///
/// @return The app, or None before the first check or in `--mcp` mode.
pub fn current_app() -> Option<CurrentApp> {
    let lock = RECORDER.get()?;
    let recorder = lock.lock().ok()?;
    recorder.current_app().cloned()
}

/// Switches the foreground app between "game" and "not a game", remembers the choice in the
/// settings and applies it right away.
///
/// @return A short message for a toast, or None when no app is known yet.
pub fn toggle_current_app_game() -> Option<String> {
    let app = current_app()?;
    let name = app.exe.to_lowercase();
    let make_game = !app.is_game;
    let listed_name = name.clone();
    app::change_settings(move |settings| {
        settings.game_apps.retain(|listed| *listed != listed_name);
        settings.non_game_apps.retain(|listed| *listed != listed_name);
        if make_game {
            settings.game_apps.push(listed_name);
        } else {
            settings.non_game_apps.push(listed_name);
        }
    });
    if let Some(lock) = RECORDER.get() {
        if let Ok(mut recorder) = lock.lock() {
            recorder.set_current_app(CurrentApp { exe: app.exe.clone(), is_game: make_game }, LocalTime::now());
        }
    }
    let message = if make_game {
        format!("{} now counts as a game", app.exe)
    } else {
        format!("{} no longer counts as a game", app.exe)
    };
    Some(message)
}

/// The counts to report: the live counts in the running pet, or the saved file in `--mcp` mode.
///
/// @return A copy of the counts.
fn data_for_report() -> StatsData {
    if let Some(lock) = RECORDER.get() {
        if let Ok(recorder) = lock.lock() {
            return recorder.data.clone();
        }
    }
    match std::fs::read_to_string(stats_path()) {
        Ok(content) => serde_json::from_str::<StatsData>(&content).unwrap_or_default(),
        Err(_) => StatsData::default(),
    }
}

/// The totals of one period, for the statistics window.
///
/// @param period Which days to add up.
/// @return (the totals, today's date).
pub fn summary_for(period: Period) -> (report::Summary, date::Date) {
    let data = data_for_report();
    let today = LocalTime::now().date;
    (report::summarize(&data, period, today), today)
}

/// The statistics as JSON for the MCP `get_stats` tool.
///
/// @param day_count How many recent days to list one by one (0 for none, at most 366).
/// @return A JSON object with the totals of every period and, if asked, a per-day series.
pub fn mcp_report(day_count: u32) -> Value {
    let data = data_for_report();
    let today = LocalTime::now().date;
    let settings = crate::config::load_settings();

    let mut periods = serde_json::Map::new();
    for period in Period::ALL {
        let summary = report::summarize(&data, period, today);
        periods.insert(period.json_key().to_string(), report::summary_json(&summary, period, today));
    }
    let current = match current_app() {
        Some(app) => json!({ "app": app.exe, "isGame": app.is_game }),
        None => Value::Null,
    };
    let mut result = json!({
        "enabled": settings.stats_enabled,
        "storagePath": stats_path().to_string_lossy(),
        "today": today.key(),
        "weekStartsOn": "Monday",
        "currentApp": current,
        "gameApps": settings.game_apps,
        "nonGameApps": settings.non_game_apps,
        "notes": "keys = physical key presses (held-key repeats and keys sent by software are not counted). \
                  words is an estimate from letters and digits followed by Space, Enter, punctuation, a click or \
                  an app switch; it is only counted outside games. Keys typed into password fields are counted \
                  but not which key or app. activeMinutes = minutes with any key press, click or scroll. \
                  APM = key presses plus clicks per minute. foregroundMinutes / minutes = time an app was in the \
                  foreground while the user was not away (no input for 3 minutes); it is counted even when a game \
                  runs as administrator and its keys cannot be seen (inputNotVisible).",
        "periods": Value::Object(periods),
    });
    if day_count > 0 {
        result["daily"] = report::daily_json(&data, today, day_count.min(366));
    }
    result
}
