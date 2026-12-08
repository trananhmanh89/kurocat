//! Which app is in the foreground, and whether it is a game.
//!
//! This never opens another process: the process id comes from the window, and the exe name
//! from the system's process list (the same list Task Manager shows). Nothing is read from a
//! game's memory, so anti-cheat software has nothing to object to. Full-screen detection only
//! looks at the window's size and style.

use windows_sys::Win32::Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE, RECT};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, GWL_STYLE,
    WS_CAPTION,
};

/// Exe names of popular games. Compared in lower case.
const KNOWN_GAMES: [&str; 32] = [
    "cs2.exe",
    "csgo.exe",
    "dota2.exe",
    "league of legends.exe",
    "leagueoflegends.exe",
    "gta5.exe",
    "gta5_enhanced.exe",
    "r5apex.exe",
    "r5apex_dx12.exe",
    "overwatch.exe",
    "genshinimpact.exe",
    "yuanshen.exe",
    "starrail.exe",
    "zenlesszonezero.exe",
    "minecraft.windows.exe",
    "robloxplayerbeta.exe",
    "eldenring.exe",
    "tslgame.exe",
    "rocketleague.exe",
    "rainbowsix.exe",
    "rainbowsix_vulkan.exe",
    "destiny2.exe",
    "cod.exe",
    "cyberpunk2077.exe",
    "witcher3.exe",
    "bg3.exe",
    "bg3_dx11.exe",
    "hollow_knight.exe",
    "stardew valley.exe",
    "terraria.exe",
    "osu!.exe",
    "valheim.exe",
];

/// Apps that are never games even when full screen: browsers (full-screen video), video
/// players, editors, presentations and parts of Windows. Compared in lower case.
const NEVER_GAMES: [&str; 33] = [
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "opera_gx.exe",
    "vivaldi.exe",
    "browser.exe",
    "coccoc.exe",
    "arc.exe",
    "vlc.exe",
    "mpc-hc.exe",
    "mpc-hc64.exe",
    "mpc-be64.exe",
    "potplayer.exe",
    "potplayermini.exe",
    "potplayermini64.exe",
    "wmplayer.exe",
    "video.ui.exe",
    "microsoft.media.player.exe",
    "powerpnt.exe",
    "code.exe",
    "devenv.exe",
    "windowsterminal.exe",
    "explorer.exe",
    "startmenuexperiencehost.exe",
    "searchhost.exe",
    "searchapp.exe",
    "shellexperiencehost.exe",
    "lockapp.exe",
    "textinputhost.exe",
    "obs64.exe",
    "photos.exe",
];

/// Window classes of the desktop and the taskbar. While one of them is in the foreground, the
/// app the user was using before keeps counting (opening the tray menu should not count as a
/// switch to Explorer).
const SHELL_CLASSES: [&str; 6] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
];

/// What the statistics need to know about the foreground window.
#[derive(Debug, Clone, PartialEq)]
pub struct ForegroundInfo {
    /// The process id.
    pub process_id: u32,
    /// The exe name, e.g. "chrome.exe".
    pub exe: String,
    /// True when the window covers its whole monitor without a title bar, or Windows reports an
    /// exclusive full-screen Direct3D app.
    pub fullscreen: bool,
}

/// Remembers the last process id and its exe name, so the process list is only read when the
/// foreground process changes.
#[derive(Debug, Default)]
pub struct ExeNameCache {
    process_id: u32,
    exe: String,
}

/// Reads the foreground window.
///
/// @param own_process_id This process's id; KuroCat's own windows (the pet, its menus) are skipped.
/// @param cache The exe name cache.
/// @return The foreground app, or None when there is none, it is KuroCat or the desktop or
///         taskbar, or its name cannot be found.
pub fn read_foreground(own_process_id: u32, cache: &mut ExeNameCache) -> Option<ForegroundInfo> {
    let window = unsafe { GetForegroundWindow() };
    if window.is_null() {
        return None;
    }
    let mut process_id: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(window, &mut process_id);
    }
    if process_id == 0 || process_id == own_process_id {
        return None;
    }
    if is_shell_window(window) {
        return None;
    }
    if cache.process_id != process_id || cache.exe.is_empty() {
        cache.exe = exe_name_from_process_list(process_id)?;
        cache.process_id = process_id;
    }
    Some(ForegroundInfo {
        process_id,
        exe: cache.exe.clone(),
        fullscreen: is_fullscreen_window(window) || direct3d_fullscreen_running(),
    })
}

/// Decides whether an app counts as a game. The user's own lists win, then the built-in lists,
/// then full-screen detection.
///
/// @param exe The exe name (any case).
/// @param fullscreen Whether the app is full screen.
/// @param game_apps Exe names the user marked as games (lower case).
/// @param non_game_apps Exe names the user marked as not games (lower case).
/// @return True when input to this app counts as game input.
pub fn classify_as_game(exe: &str, fullscreen: bool, game_apps: &[String], non_game_apps: &[String]) -> bool {
    let name = exe.to_lowercase();
    if non_game_apps.iter().any(|listed| *listed == name) {
        return false;
    }
    if game_apps.iter().any(|listed| *listed == name) {
        return true;
    }
    if KNOWN_GAMES.contains(&name.as_str()) {
        return true;
    }
    // Unreal Engine names its shipped game exes like this (e.g. "Client-Win64-Shipping.exe").
    if name.ends_with("-win64-shipping.exe") || name.ends_with("-wingdk-shipping.exe") {
        return true;
    }
    if NEVER_GAMES.contains(&name.as_str()) {
        return false;
    }
    fullscreen
}

/// Reports whether a window belongs to the desktop or the taskbar.
///
/// @param window The window.
/// @return True for shell windows.
fn is_shell_window(window: HWND) -> bool {
    let mut buffer = [0u16; 128];
    let length = unsafe { GetClassNameW(window, buffer.as_mut_ptr(), buffer.len() as i32) };
    if length <= 0 {
        return false;
    }
    let class_name = String::from_utf16_lossy(&buffer[..length as usize]);
    SHELL_CLASSES.contains(&class_name.as_str())
}

/// Reports whether a window covers its whole monitor and has no title bar. A maximized window
/// keeps its title bar, so it never counts (even with an auto-hiding taskbar).
///
/// @param window The window.
/// @return True for a borderless full-screen window.
fn is_fullscreen_window(window: HWND) -> bool {
    let style = unsafe { GetWindowLongPtrW(window, GWL_STYLE) } as u32;
    if style & WS_CAPTION == WS_CAPTION {
        return false;
    }
    let mut window_rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    if unsafe { GetWindowRect(window, &mut window_rect) } == 0 {
        return false;
    }
    let monitor = unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) };
    if monitor.is_null() {
        return false;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        rcMonitor: RECT { left: 0, top: 0, right: 0, bottom: 0 },
        rcWork: RECT { left: 0, top: 0, right: 0, bottom: 0 },
        dwFlags: 0,
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return false;
    }
    let screen = info.rcMonitor;
    window_rect.left <= screen.left
        && window_rect.top <= screen.top
        && window_rect.right >= screen.right
        && window_rect.bottom >= screen.bottom
}

/// Asks Windows whether an exclusive full-screen Direct3D app (usually a game) is running.
///
/// @return True when Windows reports one.
fn direct3d_fullscreen_running() -> bool {
    let mut state = 0;
    let result = unsafe { SHQueryUserNotificationState(&mut state) };
    result == 0 && state == QUNS_RUNNING_D3D_FULL_SCREEN
}

/// Finds a process's exe name in the system's process list, without opening the process.
///
/// @param process_id The process id.
/// @return The exe name, or None when the process is not in the list.
fn exe_name_from_process_list(process_id: u32) -> Option<String> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
        return None;
    }
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut found: Option<String> = None;
    let mut has_entry = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    while has_entry {
        if entry.th32ProcessID == process_id {
            let length = entry.szExeFile.iter().position(|unit| *unit == 0).unwrap_or(entry.szExeFile.len());
            found = Some(String::from_utf16_lossy(&entry.szExeFile[..length]));
            break;
        }
        has_entry = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }
    unsafe {
        CloseHandle(snapshot);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_lists_win_over_built_in_rules() {
        let games = vec!["notepad.exe".to_string()];
        let not_games = vec!["cs2.exe".to_string()];
        assert!(classify_as_game("Notepad.exe", false, &games, &not_games));
        assert!(!classify_as_game("cs2.exe", true, &games, &not_games));
    }

    #[test]
    fn known_games_and_unreal_exes_are_games() {
        assert!(classify_as_game("cs2.exe", false, &[], &[]));
        assert!(classify_as_game("Client-Win64-Shipping.exe", false, &[], &[]));
        assert!(classify_as_game("VALORANT-Win64-Shipping.exe", false, &[], &[]));
    }

    #[test]
    fn full_screen_counts_except_for_browsers_and_players() {
        assert!(classify_as_game("SomeIndieGame.exe", true, &[], &[]));
        assert!(!classify_as_game("SomeIndieGame.exe", false, &[], &[]));
        assert!(!classify_as_game("chrome.exe", true, &[], &[]));
        assert!(!classify_as_game("vlc.exe", true, &[], &[]));
    }

    #[test]
    fn built_in_lists_are_lower_case() {
        for name in KNOWN_GAMES.iter().chain(NEVER_GAMES.iter()) {
            assert_eq!(*name, name.to_lowercase());
        }
    }
}
