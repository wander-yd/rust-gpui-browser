//! Windows half of the windowed-child embedding: move, size, show, hide and focus the child
//! `HWND` Chromium created (via `SetAsChild`) inside the shell's window.
//!
//! Only run by the automated smoke test (`bench/windows-smoke.ps1`) on a Windows build
//! machine, never by a person. See `docs/windows-verification.md`.

use crate::engine::{HostWindow, PixelRect};
use cef::sys::cef_window_handle_t;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, GW_CHILD, GetWindow, SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOZORDER,
    SetWindowPos, ShowWindow,
};

/// The native event type CEF passes to keyboard handlers on this platform.
pub type OsKeyEvent = cef::sys::MSG;

pub struct Native;

/// CEF's bindings and `windows-sys` each declare their own `HWND` type for the same handle.
fn win32_handle(window: cef_window_handle_t) -> HWND {
    window.0 as HWND
}

impl Native {
    pub fn new() -> Self {
        Self
    }

    /// How often the engine is pumped when nothing asks for it. Only a safety net here.
    pub const IDLE_PUMP_INTERVAL: std::time::Duration = std::time::Duration::from_millis(33);

    /// Nothing to do: the browser's `HWND`s live on the UI thread, so the shell's own Win32
    /// message loop already dispatches their mouse and keyboard messages.
    pub fn dispatch_native_events(&self) {}

    /// The window CEF should create its browser inside. On Windows that is the shell's own
    /// window: `SetAsChild` makes the browser a `WS_CHILD` of it.
    pub fn parent_for(&self, host: HostWindow, _bounds: PixelRect) -> cef_window_handle_t {
        match host {
            HostWindow::Win32(hwnd) => cef::sys::HWND(hwnd as *mut _),
            HostWindow::X11(_) => cef::sys::HWND(std::ptr::null_mut()),
        }
    }

    /// Where CEF should put its browser inside the window from [`Native::parent_for`].
    pub fn child_rect(bounds: PixelRect) -> PixelRect {
        bounds
    }

    pub fn set_bounds(&self, _host: HostWindow, child: cef_window_handle_t, bounds: PixelRect) {
        // SAFETY: `child` is the live HWND CEF returned for this browser; a stale handle
        // makes these calls fail harmlessly.
        unsafe {
            SetWindowPos(
                win32_handle(child),
                std::ptr::null_mut(),
                bounds.x,
                bounds.y,
                bounds.width,
                bounds.height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    /// Shows a browser at `bounds`, or hides it.
    ///
    /// Hiding CEF's window takes the page off the screen, but the page keeps running as if
    /// it were shown: `visibilityState` stays "visible" and it paints 60 frames a second
    /// (found by `bench/windows-smoke.ps1`). Chromium only treats a page as hidden when its
    /// own window, a child of CEF's, is hidden or shown, so both are.
    pub fn set_visible(
        &self,
        host: HostWindow,
        child: cef_window_handle_t,
        bounds: PixelRect,
        visible: bool,
    ) {
        if visible {
            self.set_bounds(host, child, bounds);
        }
        let show = if visible { SW_SHOWNA } else { SW_HIDE };
        let page = Self::page_window(child);
        // SAFETY: `child` is the live HWND CEF returned for this browser, and `page` is
        // checked; stale handles make these calls fail harmlessly.
        unsafe {
            if !page.is_null() {
                ShowWindow(page, show);
            }
            ShowWindow(win32_handle(child), show);
        }
    }

    /// Hides an already hidden browser's page once more, for a hide that came too early:
    /// Chromium ignores it until it has shown a new browser's page once. Its window is
    /// shown and hidden again while CEF's window around it stays hidden.
    pub fn hide_again(&self, child: cef_window_handle_t, _bounds: PixelRect) {
        let page = Self::page_window(child);
        if page.is_null() {
            return;
        }
        // SAFETY: as above.
        unsafe {
            ShowWindow(page, SW_SHOWNA);
            ShowWindow(page, SW_HIDE);
        }
    }

    /// Chromium's own window for the page: the only child of the window CEF returns.
    fn page_window(child: cef_window_handle_t) -> HWND {
        // SAFETY: as above.
        unsafe { GetWindow(win32_handle(child), GW_CHILD) }
    }

    /// On Windows CEF does not close a browser's own window. Unless the application says it
    /// will, CEF posts `WM_CLOSE` to the top-level window, which here is the whole shell.
    pub const DESTROYS_BROWSER_WINDOWS: bool = true;

    pub fn window_id(window: cef_window_handle_t) -> isize {
        window.0 as isize
    }

    /// Destroys a browser's window after the browser agreed to close. CEF then finishes
    /// closing the browser.
    pub fn destroy_window(&self, window: isize) {
        // SAFETY: the handle came from a browser that is closing; if its window is already
        // gone the call fails harmlessly.
        unsafe {
            DestroyWindow(window as HWND);
        }
    }

    /// Hides an already hidden browser's page once more, for a hide that came too early:
    /// Chromium ignores it until it has shown a new browser's page once. Giving the page
    /// its size back while its window stays hidden counts as showing it.
    pub fn hide_again(&self, child: cef_window_handle_t, bounds: PixelRect) {
        // SAFETY: as above.
        unsafe {
            SetWindowPos(
                win32_handle(child),
                std::ptr::null_mut(),
                0,
                0,
                bounds.width,
                bounds.height,
                SWP_NOZORDER | SWP_NOMOVE | SWP_NOACTIVATE,
            );
        }
        Self::size_to_nothing(child);
    }

    fn size_to_nothing(child: cef_window_handle_t) {
        // SAFETY: as above.
        unsafe {
            SetWindowPos(
                win32_handle(child),
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOZORDER | SWP_NOMOVE | SWP_NOACTIVATE,
            );
        }
    }

    /// Gives keyboard focus to the browser's window.
    pub fn focus_child(&self, child: cef_window_handle_t) {
        // SAFETY: `child` is the live HWND CEF returned for this browser, created on this thread.
        unsafe {
            SetFocus(win32_handle(child));
        }
    }

    /// Gives keyboard focus back to the shell's own window.
    pub fn focus_host(&self, host: HostWindow) {
        if let HostWindow::Win32(hwnd) = host {
            // SAFETY: `hwnd` is the shell's own top-level window, on this thread.
            unsafe {
                SetFocus(hwnd as HWND);
            }
        }
    }
}
