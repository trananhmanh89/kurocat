//! Keeps a single KuroCat running: starting a new copy closes the old one.
//!
//! Call [`take_over_previous_instance`] once at start-up, before the window is created.
//! - An old copy with the same or lower rights is asked to quit, and is killed if it does not.
//! - An old copy that runs as administrator cannot be closed by a normal process, so the new copy
//!   starts itself again as administrator (UAC prompt) and exits. Declining the prompt keeps the
//!   old copy running.

use crate::events::WM_KUROCAT_QUIT;
use std::os::windows::ffi::OsStrExt;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, HANDLE, HWND, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId, PostMessageW, SW_SHOWNORMAL};

/// Name of the mutex that marks a running pet in this Windows session.
const MUTEX_NAME: &str = "Local\\KuroCatPetInstance";
/// Window class of the pet window (see `window.rs`).
const WINDOW_CLASS: &str = "KuroCatPetWindow";
/// Added to the command line of the copy started as administrator, so it never asks again.
const ELEVATED_RELAUNCH_FLAG: &str = "--elevated-relaunch";
/// How long the old copy gets to quit on its own before it is killed.
const QUIT_TIMEOUT: Duration = Duration::from_secs(3);
/// How long to look for the window of an old copy that is still starting up.
const FIND_WINDOW_TIMEOUT: Duration = Duration::from_secs(3);

/// Makes this process the only running pet.
///
/// @return True when this process should go on starting, false when it should exit
///         (it handed over to a copy started as administrator, or that was declined).
pub fn take_over_previous_instance() -> bool {
    let name = wide(MUTEX_NAME);
    let mutex: HANDLE = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    let error = unsafe { GetLastError() };

    if mutex.is_null() {
        if error == ERROR_ACCESS_DENIED {
            // Only an administrator copy creates a mutex that a normal process may not open.
            relaunch_as_administrator();
            return false;
        }
        // Without the mutex there is no way to tell; just start.
        return true;
    }

    // The mutex handle stays open for the life of the process; it marks this copy as running.
    if error == ERROR_ALREADY_EXISTS {
        close_previous_instance();
    }
    true
}

/// Asks the running pet to quit and waits until it is gone. Kills it if it does not quit in time.
fn close_previous_instance() {
    let Some(hwnd) = find_pet_window() else {
        return;
    };
    let mut process_id: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut process_id);
    }
    if process_id == 0 || process_id == std::process::id() {
        return;
    }

    let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, process_id) };
    unsafe {
        PostMessageW(hwnd, WM_KUROCAT_QUIT, 0, 0);
    }
    if process.is_null() {
        // Cannot wait on it; give it a moment to close its window and tray icon.
        std::thread::sleep(Duration::from_millis(800));
        return;
    }

    let timeout_ms = QUIT_TIMEOUT.as_millis() as u32;
    let wait_result = unsafe { WaitForSingleObject(process, timeout_ms) };
    if wait_result != WAIT_OBJECT_0 {
        eprintln!("[single-instance] the old KuroCat did not quit, killing it");
        unsafe {
            TerminateProcess(process, 1);
            WaitForSingleObject(process, 2000);
        }
    }
    unsafe {
        CloseHandle(process);
    }
}

/// Looks for the window of the running pet. An old copy that is still starting up may not have
/// created it yet, so this keeps looking for a short while.
///
/// @return The window, or None if none showed up.
fn find_pet_window() -> Option<HWND> {
    let class_name = wide(WINDOW_CLASS);
    let started_at = Instant::now();
    loop {
        let hwnd = unsafe { FindWindowW(class_name.as_ptr(), std::ptr::null()) };
        if !hwnd.is_null() {
            return Some(hwnd);
        }
        if started_at.elapsed() >= FIND_WINDOW_TIMEOUT {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Starts this exe again as administrator, with the same arguments. Does nothing when this
/// process is already an administrator copy or was itself started this way, so it can never loop.
fn relaunch_as_administrator() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let already_relaunched = arguments.iter().any(|argument| argument == ELEVATED_RELAUNCH_FLAG);
    if already_relaunched || crate::tray::win_is_elevated() {
        eprintln!("[single-instance] an administrator KuroCat is running and cannot be replaced");
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };

    let mut parameters_text = String::new();
    for argument in &arguments {
        parameters_text.push_str(&quote_argument(argument));
        parameters_text.push(' ');
    }
    parameters_text.push_str(ELEVATED_RELAUNCH_FLAG);

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: HWND,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }

    let verb = wide("runas");
    let file: Vec<u16> = exe.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let parameters = wide(&parameters_text);
    let directory: Option<Vec<u16>> = exe
        .parent()
        .map(|parent| parent.as_os_str().encode_wide().chain(std::iter::once(0)).collect());
    let directory_ptr = match directory.as_ref() {
        Some(buffer) => buffer.as_ptr(),
        None => std::ptr::null(),
    };
    // Blocks while the UAC prompt is open. Declining it returns an error; the old copy keeps running.
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            parameters.as_ptr(),
            directory_ptr,
            SW_SHOWNORMAL,
        );
    }
}

/// Quotes one command-line argument when it contains spaces or quotes.
///
/// @param argument The raw argument.
/// @return The argument, ready to join into a command line.
fn quote_argument(argument: &str) -> String {
    let needs_quotes = argument.is_empty() || argument.contains(' ') || argument.contains('\t') || argument.contains('"');
    if !needs_quotes {
        return argument.to_string();
    }
    format!("\"{}\"", argument.replace('"', "\\\""))
}

/// Converts text to a null-terminated UTF-16 buffer.
///
/// @param text The text.
/// @return The UTF-16 buffer, ending with 0.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_arguments_are_not_quoted() {
        assert_eq!(quote_argument("--demo"), "--demo");
    }

    #[test]
    fn arguments_with_spaces_or_quotes_are_quoted() {
        assert_eq!(quote_argument("a b"), "\"a b\"");
        assert_eq!(quote_argument("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(quote_argument(""), "\"\"");
    }
}
