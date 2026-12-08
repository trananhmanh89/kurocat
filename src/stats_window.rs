//! The statistics window: tabs for today, this week, this month, this year and all time, with
//! tables of work and game totals, the most used apps, activity per hour and the most pressed
//! keys.
//!
//! It is an ordinary window with a title bar. Its content is drawn with the same [`Canvas`] as
//! the pet and refreshed every second while it is open. It lives on the UI thread, next to the
//! pet: open it with [`open`] (the menus do this).

use crate::stats::model::{input_looks_hidden, ActivityStats, AppUsage};
use crate::stats::report::{display_name, format_count, format_seconds, key_name, Period, Summary};
use crate::render::{Canvas, FontSpec, TextAlign, TextBaseline};
use std::cell::RefCell;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, SetDIBitsToDevice, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, MONITORINFO, MONITOR_DEFAULTTOPRIMARY, PAINTSTRUCT, ScreenToClient,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_LEFT, VK_RIGHT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos, IsIconic, KillTimer, LoadCursorW,
    LoadIconW, RegisterClassExW, SetCursor, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, HTCLIENT,
    IDC_ARROW, IDC_HAND, SWP_NOACTIVATE, SWP_NOZORDER, SW_RESTORE, SW_SHOW, WM_CLOSE, WM_DESTROY, WM_DPICHANGED,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_PAINT, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW,
    WS_CAPTION, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
};

/// Size of the content in logical pixels (at 100% display scale).
const CONTENT_WIDTH: f32 = 760.0;
/// Height of the content in logical pixels.
const CONTENT_HEIGHT: f32 = 610.0;

/// Timer that refreshes the numbers while the window is open.
const REFRESH_TIMER: usize = 1;
/// Refresh interval in milliseconds.
const REFRESH_MS: u32 = 1000;

/// Window style: title bar, close and minimize buttons, fixed size.
const WINDOW_STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;

// Colours.
const BACKGROUND: &str = "#f4f4f8";
const CARD: &str = "#ffffff";
const CARD_BORDER: &str = "#e3e3ec";
const TEXT: &str = "#1d2030";
const MUTED: &str = "#6c7184";
const ROW_LINE: &str = "#efeff4";
const ACCENT: &str = "#5b4fd6";
const ACCENT_SOFT: &str = "#e9e6fb";
const GAME: &str = "#d9534f";
const GAME_SOFT: &str = "#fbe7e6";
const WORK_BAR: &str = "#7a70e0";
const GAME_BAR: &str = "#ef8a86";

/// A clickable tab and where it was drawn, in logical pixels.
#[derive(Clone, Copy, Debug)]
struct TabArea {
    period: Period,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl TabArea {
    /// Reports whether a logical point is inside the tab.
    ///
    /// @param x Logical x.
    /// @param y Logical y.
    /// @return True when inside.
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }
}

/// Everything the window needs between messages.
struct StatsWindowState {
    hwnd: HWND,
    canvas: Canvas,
    period: Period,
    tabs: Vec<TabArea>,
    scale: f32,
}

thread_local! {
    static STATS_WINDOW: RefCell<Option<StatsWindowState>> = const { RefCell::new(None) };
}

/// Runs a function with the window state, unless it is missing or already in use.
///
/// @param action The function to run.
/// @return The function's result, or None.
fn with_state<R>(action: impl FnOnce(&mut StatsWindowState) -> R) -> Option<R> {
    STATS_WINDOW.with(|cell| match cell.try_borrow_mut() {
        Ok(mut guard) => guard.as_mut().map(action),
        Err(_) => None,
    })
}

/// Converts text to a null-terminated UTF-16 buffer.
///
/// @param text The text.
/// @return The buffer.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Opens the statistics window, or brings it to the front when it is already open. Must be
/// called on the UI thread.
pub fn open() {
    let existing = with_state(|state| state.hwnd);
    if let Some(hwnd) = existing {
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd);
        }
        return;
    }
    if let Err(message) = create_window() {
        eprintln!("KuroCat could not open the statistics window: {}", message);
    }
}

/// Registers the window class (once) and creates the window in the middle of the main screen.
///
/// @return Ok, or an error message.
fn create_window() -> Result<(), String> {
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let class_name = wide("KuroCatStatsWindow");
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(window_procedure),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: unsafe { LoadIconW(instance, 1 as _) },
        hCursor: unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) },
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    // Registering again after the window was closed once fails harmlessly.
    unsafe {
        RegisterClassExW(&class);
    }

    let title = wide("KuroCat · Statistics");
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WINDOW_STYLE,
            0,
            0,
            100,
            100,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return Err("CreateWindowExW failed".to_string());
    }

    let scale = window_scale(hwnd);
    STATS_WINDOW.with(|cell| {
        *cell.borrow_mut() = Some(StatsWindowState {
            hwnd,
            canvas: Canvas::new(1, 1),
            period: Period::Today,
            tabs: Vec::new(),
            scale,
        });
    });
    place_in_middle_of_screen(hwnd, scale);
    unsafe {
        SetTimer(hwnd, REFRESH_TIMER, REFRESH_MS, None);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
    Ok(())
}

/// The display scale of the window's monitor.
///
/// @param hwnd The window.
/// @return 1.0 at 100%, 1.5 at 150%, ...
fn window_scale(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    (dpi.max(96) as f32) / 96.0
}

/// Gives the window the outer size that fits the content at a scale.
///
/// @param scale The display scale.
/// @return (width, height) of the whole window in physical pixels.
fn outer_size(scale: f32) -> (i32, i32) {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: (CONTENT_WIDTH * scale).round() as i32,
        bottom: (CONTENT_HEIGHT * scale).round() as i32,
    };
    unsafe {
        AdjustWindowRectExForDpi(&mut rect, WINDOW_STYLE, 0, 0, (scale * 96.0).round() as u32);
    }
    (rect.right - rect.left, rect.bottom - rect.top)
}

/// Sizes the window and centres it on the main screen's work area.
///
/// @param hwnd The window.
/// @param scale The display scale.
fn place_in_middle_of_screen(hwnd: HWND, scale: f32) {
    let (width, height) = outer_size(scale);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        rcMonitor: RECT { left: 0, top: 0, right: 0, bottom: 0 },
        rcWork: RECT { left: 0, top: 0, right: 1280, bottom: 720 },
        dwFlags: 0,
    };
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        GetMonitorInfoW(monitor, &mut info);
    }
    let work = info.rcWork;
    let x = work.left + ((work.right - work.left) - width).max(0) / 2;
    let y = work.top + ((work.bottom - work.top) - height).max(0) / 2;
    unsafe {
        SetWindowPos(hwnd, std::ptr::null_mut(), x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// Reads the x and y of a mouse message, in physical client pixels.
///
/// @param lparam The message parameter.
/// @return (x, y).
fn mouse_position(lparam: LPARAM) -> (f32, f32) {
    let x = (lparam & 0xffff) as u16 as i16 as f32;
    let y = ((lparam >> 16) & 0xffff) as u16 as i16 as f32;
    (x, y)
}

impl StatsWindowState {
    /// Finds the tab under a point.
    ///
    /// @param physical_x Client x in physical pixels.
    /// @param physical_y Client y in physical pixels.
    /// @return The tab's period, or None.
    fn tab_at(&self, physical_x: f32, physical_y: f32) -> Option<Period> {
        let x = physical_x / self.scale;
        let y = physical_y / self.scale;
        for tab in &self.tabs {
            if tab.contains(x, y) {
                return Some(tab.period);
            }
        }
        None
    }

    /// Switches to the next or previous tab.
    ///
    /// @param step 1 for the next tab, -1 for the previous one.
    fn move_tab(&mut self, step: i32) {
        let count = Period::ALL.len() as i32;
        let mut index = 0;
        for (position, period) in Period::ALL.iter().enumerate() {
            if *period == self.period {
                index = position as i32;
            }
        }
        let next = (index + step).rem_euclid(count) as usize;
        self.period = Period::ALL[next];
    }

    /// Draws the content and copies it to the window.
    fn paint(&mut self) {
        let mut client = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe {
            GetClientRect(self.hwnd, &mut client);
        }
        let width = (client.right - client.left).max(1) as u32;
        let height = (client.bottom - client.top).max(1) as u32;
        if self.canvas.width() != width || self.canvas.height() != height {
            self.canvas.resize(width, height);
        }
        self.canvas.clear();
        self.canvas.save();
        self.canvas.scale(self.scale, self.scale);
        let (summary, today) = crate::stats::summary_for(self.period);
        let range = period_range_text(self.period, today);
        self.tabs = draw_content(&mut self.canvas, self.period, &summary, &range);
        self.canvas.restore();

        let mut bgra: Vec<u8> = Vec::with_capacity(self.canvas.pixels().len());
        for pixel in self.canvas.pixels().chunks_exact(4) {
            bgra.push(pixel[2]);
            bgra.push(pixel[1]);
            bgra.push(pixel[0]);
            bgra.push(255);
        }
        let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        unsafe {
            let mut paint: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(self.hwnd, &mut paint);
            SetDIBitsToDevice(
                dc,
                0,
                0,
                width,
                height,
                0,
                0,
                0,
                height,
                bgra.as_ptr() as *const core::ffi::c_void,
                &info,
                DIB_RGB_COLORS,
            );
            EndPaint(self.hwnd, &paint);
        }
    }
}

/// Text describing the days a period covers.
///
/// @param period The period.
/// @param today Today's date.
/// @return For example "7 Dec 2026 – 8 Dec 2026".
fn period_range_text(period: Period, today: crate::stats::date::Date) -> String {
    match period.first_day(today) {
        Some(first) if first == today => format_date(today),
        Some(first) => format!("{} – {}", format_date(first), format_date(today)),
        None => format!("Everything up to {}", format_date(today)),
    }
}

/// Writes a date like "8 Dec 2026".
///
/// @param date The date.
/// @return The text.
fn format_date(date: crate::stats::date::Date) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let month = MONTHS.get((date.month as usize).saturating_sub(1)).copied().unwrap_or("?");
    format!("{} {} {}", date.day, month, date.year)
}

/// Fills a rounded rectangle.
///
/// @param canvas Where to draw.
/// @param x Left.
/// @param y Top.
/// @param width Width.
/// @param height Height.
/// @param radius Corner radius.
/// @param color Fill colour.
fn fill_round_rect(canvas: &mut Canvas, x: f32, y: f32, width: f32, height: f32, radius: f32, color: &str) {
    canvas.set_fill_color(color);
    canvas.begin_path();
    canvas.round_rect(x, y, width, height, radius);
    canvas.fill();
}

/// Draws a card: a white rounded rectangle with a thin border.
///
/// @param canvas Where to draw.
/// @param x Left.
/// @param y Top.
/// @param width Width.
/// @param height Height.
fn draw_card(canvas: &mut Canvas, x: f32, y: f32, width: f32, height: f32) {
    fill_round_rect(canvas, x, y, width, height, 10.0, CARD_BORDER);
    fill_round_rect(canvas, x + 1.0, y + 1.0, width - 2.0, height - 2.0, 9.0, CARD);
}

/// Draws text with its left edge at x and its middle at y.
///
/// @param canvas Where to draw.
/// @param text The text.
/// @param x Left edge.
/// @param y Vertical middle.
/// @param font The font.
/// @param color The colour.
fn text_left(canvas: &mut Canvas, text: &str, x: f32, y: f32, font: FontSpec, color: &str) {
    canvas.set_font(font);
    canvas.set_fill_color(color);
    canvas.set_text_align(TextAlign::Left);
    canvas.set_text_baseline(TextBaseline::Middle);
    canvas.fill_text(text, x, y);
}

/// Draws text with its right edge at x and its middle at y.
///
/// @param canvas Where to draw.
/// @param text The text.
/// @param right Right edge.
/// @param y Vertical middle.
/// @param font The font.
/// @param color The colour.
fn text_right(canvas: &mut Canvas, text: &str, right: f32, y: f32, font: FontSpec, color: &str) {
    canvas.set_font(font);
    let width = canvas.measure_text(text);
    text_left(canvas, text, right - width, y, font, color);
}

/// Shortens text with "…" until it fits a width.
///
/// @param canvas Used to measure.
/// @param text The text.
/// @param font The font.
/// @param max_width The width available.
/// @return The text, shortened when needed.
fn fit_text(canvas: &mut Canvas, text: &str, font: FontSpec, max_width: f32) -> String {
    canvas.set_font(font);
    if canvas.measure_text(text) <= max_width {
        return text.to_string();
    }
    let mut characters: Vec<char> = text.chars().collect();
    while !characters.is_empty() {
        characters.pop();
        let candidate: String = characters.iter().collect::<String>() + "…";
        if canvas.measure_text(&candidate) <= max_width {
            return candidate;
        }
    }
    "…".to_string()
}

/// Draws a thin horizontal line.
///
/// @param canvas Where to draw.
/// @param left Start x.
/// @param right End x.
/// @param y The line's y.
fn row_line(canvas: &mut Canvas, left: f32, right: f32, y: f32) {
    canvas.set_fill_color(ROW_LINE);
    canvas.fill_rect(left, y, right - left, 1.0);
}

/// Draws everything: header, tabs and the three cards.
///
/// @param canvas Where to draw, already scaled to logical pixels.
/// @param period The selected tab.
/// @param summary The totals of the selected period.
/// @param range Text describing the period's days.
/// @return Where each tab was drawn, for clicks.
fn draw_content(canvas: &mut Canvas, period: Period, summary: &Summary, range: &str) -> Vec<TabArea> {
    canvas.set_fill_color(BACKGROUND);
    canvas.fill_rect(0.0, 0.0, CONTENT_WIDTH, CONTENT_HEIGHT);

    text_left(canvas, "Statistics", 24.0, 30.0, FontSpec::new(700, 22.0), TEXT);
    let mut subtitle = range.to_string();
    if summary.active_days > 1 {
        subtitle = format!("{} · {} active days", subtitle, summary.active_days);
    }
    text_right(canvas, &subtitle, CONTENT_WIDTH - 24.0, 31.0, FontSpec::new(400, 13.0), MUTED);

    let tabs = draw_tabs(canvas, period);
    draw_totals_card(canvas, summary, 20.0, 112.0, 350.0, 318.0);
    draw_apps_card(canvas, summary, 390.0, 112.0, 350.0, 318.0);
    draw_bottom_card(canvas, summary, 20.0, 444.0, 720.0, 150.0);
    tabs
}

/// Draws the period tabs.
///
/// @param canvas Where to draw.
/// @param selected The selected period.
/// @return Where each tab was drawn.
fn draw_tabs(canvas: &mut Canvas, selected: Period) -> Vec<TabArea> {
    let font = FontSpec::new(600, 13.5);
    let mut areas: Vec<TabArea> = Vec::new();
    let mut x = 20.0;
    let top = 62.0;
    let height = 34.0;
    fill_round_rect(canvas, 18.0, top - 2.0, 724.0, height + 4.0, 19.0, "#e9e9f1");
    let tab_width = 720.0 / Period::ALL.len() as f32;
    for period in Period::ALL {
        let is_selected = period == selected;
        if is_selected {
            fill_round_rect(canvas, x + 2.0, top + 2.0, tab_width - 4.0, height - 4.0, 15.0, ACCENT);
        }
        canvas.set_font(font);
        let label = period.title();
        let label_width = canvas.measure_text(label);
        let color = if is_selected { "#ffffff" } else { MUTED };
        text_left(canvas, label, x + (tab_width - label_width) / 2.0, top + height / 2.0, font, color);
        areas.push(TabArea { period, left: x, top, right: x + tab_width, bottom: top + height });
        x += tab_width;
    }
    areas
}

/// One row of the totals table: a label and the work and game values.
struct TotalsRow {
    label: &'static str,
    work: String,
    game: String,
}

/// Draws the totals table: time, keys, words, clicks, scrolls, APM and busiest hour, for work
/// and games.
///
/// @param canvas Where to draw.
/// @param summary The totals.
/// @param x Left.
/// @param y Top.
/// @param width Width.
/// @param height Height.
fn draw_totals_card(canvas: &mut Canvas, summary: &Summary, x: f32, y: f32, width: f32, height: f32) {
    draw_card(canvas, x, y, width, height);
    let work = &summary.work;
    let game = &summary.game;
    let game_hidden = input_looks_hidden(game.actions(), game.foreground_seconds);

    let label_font = FontSpec::new(400, 13.5);
    let value_font = FontSpec::new(600, 13.5);
    let head_font = FontSpec::new(700, 12.0);
    let work_right = x + width - 120.0;
    let game_right = x + width - 20.0;

    text_left(canvas, "Totals", x + 18.0, y + 24.0, FontSpec::new(700, 15.0), TEXT);
    fill_round_rect(canvas, work_right - 62.0, y + 13.0, 66.0, 22.0, 11.0, ACCENT_SOFT);
    text_right(canvas, "Work", work_right - 6.0, y + 24.0, head_font, ACCENT);
    fill_round_rect(canvas, game_right - 66.0, y + 13.0, 70.0, 22.0, 11.0, GAME_SOFT);
    text_right(canvas, "Games", game_right - 6.0, y + 24.0, head_font, GAME);

    let rows = vec![
        TotalsRow {
            label: "Time",
            work: format_seconds(work.foreground_seconds),
            game: format_seconds(game.foreground_seconds),
        },
        TotalsRow {
            label: "Keys",
            work: format_count(work.keys),
            game: if game_hidden { "hidden".to_string() } else { format_count(game.keys) },
        },
        TotalsRow { label: "Words", work: format_count(work.words), game: "–".to_string() },
        TotalsRow {
            label: "Clicks",
            work: format_count(work.clicks()),
            game: if game_hidden { "hidden".to_string() } else { format_count(game.clicks()) },
        },
        TotalsRow {
            label: "Left / right clicks",
            work: format!("{} / {}", format_count(work.left_clicks), format_count(work.right_clicks)),
            game: if game_hidden {
                "hidden".to_string()
            } else {
                format!("{} / {}", format_count(game.left_clicks), format_count(game.right_clicks))
            },
        },
        TotalsRow {
            label: "Scroll steps",
            work: format_count(work.scroll_steps),
            game: if game_hidden { "hidden".to_string() } else { format_count(game.scroll_steps) },
        },
        TotalsRow {
            label: "Actions per minute",
            work: format_count(work.average_apm()),
            game: if game_hidden { "hidden".to_string() } else { format_count(game.average_apm()) },
        },
        TotalsRow {
            label: "Peak per minute",
            work: format_count(work.peak_apm),
            game: if game_hidden { "hidden".to_string() } else { format_count(game.peak_apm) },
        },
    ];

    let mut row_y = y + 62.0;
    for row in &rows {
        row_line(canvas, x + 16.0, x + width - 16.0, row_y - 15.0);
        text_left(canvas, row.label, x + 18.0, row_y, label_font, MUTED);
        text_right(canvas, &row.work, work_right, row_y, value_font, TEXT);
        let game_color = if row.game == "hidden" || row.game == "–" { MUTED } else { TEXT };
        let game_font = if game_color == MUTED { label_font } else { value_font };
        text_right(canvas, &row.game, game_right, row_y, game_font, game_color);
        row_y += 30.0;
    }
    if game_hidden {
        text_left(
            canvas,
            "Game keys are hidden: the game runs as administrator.",
            x + 18.0,
            y + height - 18.0,
            FontSpec::new(400, 11.5),
            GAME,
        );
    }
}

/// Draws the most used apps with their time, keys and clicks. Games get a red mark.
///
/// @param canvas Where to draw.
/// @param summary The totals.
/// @param x Left.
/// @param y Top.
/// @param width Width.
/// @param height Height.
fn draw_apps_card(canvas: &mut Canvas, summary: &Summary, x: f32, y: f32, width: f32, height: f32) {
    draw_card(canvas, x, y, width, height);
    text_left(canvas, "Apps", x + 18.0, y + 24.0, FontSpec::new(700, 15.0), TEXT);

    let head_font = FontSpec::new(600, 11.5);
    let name_font = FontSpec::new(400, 13.0);
    let value_font = FontSpec::new(600, 13.0);
    let time_right = x + width - 150.0;
    let keys_right = x + width - 82.0;
    let clicks_right = x + width - 18.0;
    text_right(canvas, "Time", time_right, y + 25.0, head_font, MUTED);
    text_right(canvas, "Keys", keys_right, y + 25.0, head_font, MUTED);
    text_right(canvas, "Clicks", clicks_right, y + 25.0, head_font, MUTED);

    let apps = summary.top_apps(8);
    if apps.is_empty() {
        text_left(canvas, "No apps yet", x + 18.0, y + 62.0, name_font, MUTED);
        return;
    }
    let mut row_y = y + 62.0;
    for (exe, usage) in &apps {
        row_line(canvas, x + 16.0, x + width - 16.0, row_y - 15.0);
        draw_app_row(canvas, exe, usage, x, row_y, name_font, value_font, time_right, keys_right, clicks_right);
        row_y += 30.0;
    }
}

/// Draws one app row.
///
/// @param canvas Where to draw.
/// @param exe The exe name.
/// @param usage The app's use.
/// @param x Card left.
/// @param row_y Row middle.
/// @param name_font Font of the name.
/// @param value_font Font of the numbers.
/// @param time_right Right edge of the time column.
/// @param keys_right Right edge of the keys column.
/// @param clicks_right Right edge of the clicks column.
#[allow(clippy::too_many_arguments)]
fn draw_app_row(
    canvas: &mut Canvas,
    exe: &str,
    usage: &AppUsage,
    x: f32,
    row_y: f32,
    name_font: FontSpec,
    value_font: FontSpec,
    time_right: f32,
    keys_right: f32,
    clicks_right: f32,
) {
    let dot_color = if usage.game { GAME } else { WORK_BAR };
    canvas.set_fill_color(dot_color);
    canvas.begin_path();
    canvas.arc(x + 23.0, row_y, 4.0, 0.0, std::f32::consts::TAU, false);
    canvas.fill();

    let name_left = x + 34.0;
    let name = fit_text(canvas, &display_name(exe), name_font, time_right - 56.0 - name_left);
    text_left(canvas, &name, name_left, row_y, name_font, TEXT);
    text_right(canvas, &format_seconds(usage.seconds), time_right, row_y, value_font, TEXT);
    if usage.input_not_visible() {
        text_right(canvas, "hidden", clicks_right, row_y, FontSpec::new(400, 12.0), MUTED);
    } else {
        text_right(canvas, &format_count(usage.keys), keys_right, row_y, value_font, TEXT);
        text_right(canvas, &format_count(usage.clicks), clicks_right, row_y, value_font, TEXT);
    }
}

/// Draws activity per hour as bars, and the most pressed keys.
///
/// @param canvas Where to draw.
/// @param summary The totals.
/// @param x Left.
/// @param y Top.
/// @param width Width.
/// @param height Height.
fn draw_bottom_card(canvas: &mut Canvas, summary: &Summary, x: f32, y: f32, width: f32, height: f32) {
    draw_card(canvas, x, y, width, height);
    text_left(canvas, "Activity by hour", x + 18.0, y + 22.0, FontSpec::new(700, 15.0), TEXT);
    draw_hour_bars(canvas, &summary.work, &summary.game, x + 18.0, y + 44.0, 400.0, 74.0);

    let keys_left = x + 450.0;
    text_left(canvas, "Most pressed keys", keys_left, y + 22.0, FontSpec::new(700, 15.0), TEXT);
    draw_top_keys(canvas, "Work", &summary.work, keys_left, y + 52.0, ACCENT);
    draw_top_keys(canvas, "Games", &summary.game, keys_left, y + 82.0, GAME);
    text_left(
        canvas,
        "Password fields: presses are counted, keys are not.",
        keys_left,
        y + height - 20.0,
        FontSpec::new(400, 11.0),
        MUTED,
    );
}

/// Draws 24 stacked bars (work below, games on top), one per hour.
///
/// @param canvas Where to draw.
/// @param work Work counts.
/// @param game Game counts.
/// @param x Left.
/// @param y Top.
/// @param width Width.
/// @param height Height of the bars' area.
fn draw_hour_bars(canvas: &mut Canvas, work: &ActivityStats, game: &ActivityStats, x: f32, y: f32, width: f32, height: f32) {
    let mut largest: u64 = 0;
    for hour in 0..24 {
        let total = hour_value(work, hour) + hour_value(game, hour);
        largest = largest.max(total);
    }
    let slot = width / 24.0;
    let bar_width = slot - 4.0;
    for hour in 0..24 {
        let left = x + hour as f32 * slot + 2.0;
        fill_round_rect(canvas, left, y, bar_width, height, 3.0, "#f1f1f6");
        if largest > 0 {
            let work_height = height * hour_value(work, hour) as f32 / largest as f32;
            let game_height = height * hour_value(game, hour) as f32 / largest as f32;
            if work_height > 0.0 {
                fill_round_rect(canvas, left, y + height - work_height, bar_width, work_height, 2.0, WORK_BAR);
            }
            if game_height > 0.0 {
                let top = y + height - work_height - game_height;
                fill_round_rect(canvas, left, top, bar_width, game_height, 2.0, GAME_BAR);
            }
        }
        if hour % 3 == 0 {
            let label = format!("{}", hour);
            canvas.set_font(FontSpec::new(400, 10.5));
            let label_width = canvas.measure_text(&label);
            text_left(canvas, &label, left + (bar_width - label_width) / 2.0, y + height + 12.0, FontSpec::new(400, 10.5), MUTED);
        }
    }
}

/// Actions in one hour of the day.
///
/// @param stats The counts.
/// @param hour Hour, 0 to 23.
/// @return Key presses plus clicks in that hour.
fn hour_value(stats: &ActivityStats, hour: usize) -> u64 {
    match stats.per_hour.get(hour) {
        Some(value) => *value,
        None => 0,
    }
}

/// Draws one line of the most pressed keys.
///
/// @param canvas Where to draw.
/// @param title "Work" or "Games".
/// @param stats The counts.
/// @param x Left.
/// @param y Vertical middle.
/// @param color The title's colour.
fn draw_top_keys(canvas: &mut Canvas, title: &str, stats: &ActivityStats, x: f32, y: f32, color: &str) {
    text_left(canvas, title, x, y, FontSpec::new(700, 12.5), color);
    let keys = stats.top_keys(3);
    let text = if keys.is_empty() {
        "–".to_string()
    } else {
        let mut parts: Vec<String> = Vec::new();
        for (vk, count) in keys {
            parts.push(format!("{} {}", key_name(vk), format_count(count)));
        }
        parts.join(" · ")
    };
    let font = FontSpec::new(400, 12.5);
    let fitted = fit_text(canvas, &text, font, 196.0);
    text_left(canvas, &fitted, x + 52.0, y, font, TEXT);
}

/// The window procedure of the statistics window.
///
/// @param hwnd The window.
/// @param message The message id.
/// @param wparam First message parameter.
/// @param lparam Second message parameter.
/// @return The message result.
unsafe extern "system" fn window_procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_PAINT => {
            let painted = with_state(|state| state.paint());
            if painted.is_none() {
                return DefWindowProcW(hwnd, message, wparam, lparam);
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_TIMER => {
            if wparam == REFRESH_TIMER && IsIconic(hwnd) == 0 {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_position(lparam);
            let changed = with_state(|state| match state.tab_at(x, y) {
                Some(period) if period != state.period => {
                    state.period = period;
                    true
                }
                _ => false,
            });
            if changed == Some(true) {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_SETCURSOR => {
            if (lparam & 0xffff) as u32 == HTCLIENT {
                let mut cursor = POINT { x: 0, y: 0 };
                GetCursorPos(&mut cursor);
                ScreenToClient(hwnd, &mut cursor);
                let over_tab = with_state(|state| state.tab_at(cursor.x as f32, cursor.y as f32).is_some());
                let shape = if over_tab == Some(true) { IDC_HAND } else { IDC_ARROW };
                SetCursor(LoadCursorW(std::ptr::null_mut(), shape));
                return 1;
            }
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
        WM_KEYDOWN => {
            let key = wparam as u16;
            if key == VK_ESCAPE {
                DestroyWindow(hwnd);
                return 0;
            }
            let step = if key == VK_LEFT {
                -1
            } else if key == VK_RIGHT {
                1
            } else {
                0
            };
            if step != 0 {
                with_state(|state| state.move_tab(step));
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_DPICHANGED => {
            let suggested = &*(lparam as *const RECT);
            let scale = ((wparam & 0xffff) as f32).max(96.0) / 96.0;
            with_state(|state| state.scale = scale);
            let (width, height) = outer_size(scale);
            SetWindowPos(hwnd, std::ptr::null_mut(), suggested.left, suggested.top, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, REFRESH_TIMER);
            STATS_WINDOW.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    *guard = None;
                }
            });
            0
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sample totals: a working day plus Wuthering Waves with hidden keys.
    fn sample_summary() -> Summary {
        let mut summary = Summary::default();
        summary.work.keys = 12345;
        summary.work.words = 1520;
        summary.work.left_clicks = 600;
        summary.work.right_clicks = 40;
        summary.work.scroll_steps = 230;
        summary.work.active_minutes = 140;
        summary.work.foreground_seconds = 11100;
        summary.work.peak_apm = 155;
        summary.work.per_key.insert(0x20, 2100);
        summary.work.per_key.insert(0x45, 1200);
        summary.work.per_key.insert(0x57, 900);
        summary.work.per_key.insert(0x08, 450);
        summary.work.per_hour = vec![
            0, 0, 0, 0, 0, 0, 0, 0, 300, 900, 1200, 800, 400, 700, 1300, 1100, 900, 300, 100, 0, 0, 0, 0, 0,
        ];
        summary.game.foreground_seconds = 4500;
        summary.game.left_clicks = 1;
        summary.game.per_hour = vec![0; 24];
        summary.game.per_hour[21] = 1;
        summary.apps.insert("Code.exe".to_string(), AppUsage { keys: 8210, clicks: 120, seconds: 7800, game: false });
        summary.apps.insert("chrome.exe".to_string(), AppUsage { keys: 3100, clicks: 410, seconds: 3300, game: false });
        summary.apps.insert(
            "Client-Win64-Shipping.exe".to_string(),
            AppUsage { keys: 0, clicks: 1, seconds: 4500, game: true },
        );
        summary.apps.insert(
            "a-very-long-application-name-that-needs-cutting.exe".to_string(),
            AppUsage { keys: 50, clicks: 2, seconds: 120, game: false },
        );
        summary.active_days = 1;
        summary
    }

    #[test]
    fn content_draws_and_tabs_are_clickable() {
        let scale = 1.5;
        let mut canvas = Canvas::new((CONTENT_WIDTH * scale) as u32, (CONTENT_HEIGHT * scale) as u32);
        canvas.save();
        canvas.scale(scale, scale);
        let tabs = draw_content(&mut canvas, Period::Week, &sample_summary(), "7 Dec 2026 – 8 Dec 2026");
        canvas.restore();
        assert_eq!(tabs.len(), Period::ALL.len());
        assert!(tabs[1].contains(tabs[1].left + 5.0, tabs[1].top + 5.0));

        // Set KUROCAT_PREVIEW_PNG to a file path to look at the result.
        if let Ok(path) = std::env::var("KUROCAT_PREVIEW_PNG") {
            let size = tiny_skia::IntSize::from_wh(canvas.width(), canvas.height()).unwrap();
            let pixmap = tiny_skia::Pixmap::from_vec(canvas.pixels().to_vec(), size).unwrap();
            pixmap.save_png(path).unwrap();
        }
    }
}
