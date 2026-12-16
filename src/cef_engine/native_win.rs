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
    SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos, ShowWindow,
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
    /// Hiding the window is not enough: the page would keep running as if it were shown
    /// (found by `bench/windows-smoke.ps1`). CEF hides the page itself only when its window
    /// is sized to nothing, which is also what CEF's sample application does.
    pub fn set_visible(
        &self,
        host: HostWindow,
        child: cef_window_handle_t,
        bounds: PixelRect,
        visible: bool,
    ) {
        if visible {
            self.set_bounds(host, child, bounds);
        } else {
            Self::size_to_nothing(child);
        }
        let show = if visible { SW_SHOWNA } else { SW_HIDE };
        // SAFETY: `child` is the live HWND CEF returned for this browser.
        unsafe {
            ShowWindow(win32_handle(child), show);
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
