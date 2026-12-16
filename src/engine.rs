//! The engine-neutral interface. The GPUI shell only talks to this.
//!
//! Nothing in this file names CEF, X11 or Win32 types, so a second engine (Servo, a system
//! WebView) can be added by implementing [`Engine`] without touching the shell.

/// Identifies one tab. The shell hands these out; the engine only stores them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TabId(pub u64);

/// A rectangle in physical pixels, relative to the top-left of the host window's client area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl PixelRect {
    /// Converts a layout rectangle in logical pixels to physical pixels.
    pub fn from_logical(x: f32, y: f32, width: f32, height: f32, scale: f32) -> Self {
        let left = (x * scale).round() as i32;
        let top = (y * scale).round() as i32;
        let right = ((x + width) * scale).round() as i32;
        let bottom = ((y + height) * scale).round() as i32;
        Self {
            x: left,
            y: top,
            width: (right - left).max(1),
            height: (bottom - top).max(1),
        }
    }
}

/// The native top-level window the engine embeds its page view into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostWindow {
    /// An X11 window id (Linux).
    X11(u32),
    /// A Win32 `HWND`, stored as an integer (Windows).
    Win32(isize),
}

/// Keyboard shortcuts the page view saw first and hands back to the shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    NewTab,
    CloseTab,
    FocusAddressBar,
    Reload,
}

/// A key press the page view received while the shell had the keyboard; see
/// [`EngineEvent::StrayKey`]. Key names follow GPUI's (`"a"`, `"enter"`, `"backspace"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StrayKey {
    pub key: String,
    /// The text the key types, if it types any.
    pub text: Option<String>,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

/// What an engine reports back to the shell. Drained with [`Engine::take_events`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineEvent {
    TitleChanged {
        tab: TabId,
        title: String,
    },
    UrlChanged {
        tab: TabId,
        url: String,
    },
    LoadState {
        tab: TabId,
        loading: bool,
        can_go_back: bool,
        can_go_forward: bool,
    },
    /// A page asked for a new window (`target=_blank`, `window.open`).
    OpenInNewTab {
        url: String,
    },
    /// The page view took keyboard focus, e.g. because the user clicked in it.
    PageFocused {
        tab: TabId,
    },
    Shortcut(Shortcut),
    /// The page view received a key although the shell has the keyboard (after
    /// [`Engine::focus_shell`]). The shell should treat it as typed into its own UI.
    /// Happens on X11, where keys follow the mouse pointer into child windows.
    StrayKey(StrayKey),
}

/// A web engine that shows each tab's page inside the host window.
///
/// All methods are called on the UI thread.
pub trait Engine {
    fn name(&self) -> &'static str;

    /// Creates the page view for `tab` and starts loading `url`.
    fn create_tab(&mut self, tab: TabId, host: HostWindow, bounds: PixelRect, url: &str);
    fn load_url(&mut self, tab: TabId, url: &str);
    fn go_back(&mut self, tab: TabId);
    fn go_forward(&mut self, tab: TabId);
    fn reload(&mut self, tab: TabId);

    /// Moves and resizes the page view inside the host window.
    fn set_bounds(&mut self, tab: TabId, bounds: PixelRect);
    /// Shows or hides the page view. Background tabs are hidden.
    fn set_visible(&mut self, tab: TabId, visible: bool);
    /// Gives the keyboard to `tab`'s page.
    fn focus_page(&mut self, tab: TabId);
    /// Takes the keyboard back for the shell's own UI (address bar). Until the next
    /// [`Engine::focus_page`], pages must not grab it, and a key a page view still receives
    /// comes back as [`EngineEvent::StrayKey`].
    fn focus_shell(&mut self);

    /// Frees everything the engine holds for `tab` (page view, renderer process).
    /// The shell keeps the tab's URL and title and calls [`Engine::create_tab`] again to
    /// restore it. Also used to close a tab for good.
    fn discard_tab(&mut self, tab: TabId);
    /// Whether the engine currently holds a page view for `tab`.
    fn is_live(&self, tab: TabId) -> bool;

    /// Runs pending engine work. The shell calls this when the engine asks for it, and at
    /// least every [`Engine::idle_pump_interval`].
    fn pump(&mut self);
    /// The longest the shell may wait between two [`Engine::pump`] calls.
    fn idle_pump_interval(&self) -> std::time::Duration;
    fn take_events(&mut self) -> Vec<EngineEvent>;

    /// Closes every page view and shuts the engine down. Called once, before the app exits.
    fn shutdown(&mut self);
}
