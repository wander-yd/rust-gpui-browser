//! The CEF (Chromium Embedded Framework) implementation of [`Engine`].
//!
//! Each tab is one CEF browser created as a *windowed child* of the shell's window: Chromium
//! draws the page straight into its own native child window, and the shell only moves, sizes,
//! shows and hides that window. Everything that touches native window APIs lives in the
//! `native_*` modules; this file only uses CEF's cross-platform API.

use crate::engine::{Engine, EngineEvent, HostWindow, PixelRect, TabId};
use cef::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod keys;

#[cfg(target_os = "linux")]
#[path = "native_x11.rs"]
mod native;
#[cfg(target_os = "windows")]
#[path = "native_win.rs"]
mod native;

/// Called by CEF, from any thread, when it wants [`Engine::pump`] to run after `delay_ms`.
pub type PumpScheduler = Arc<dyn Fn(i64) + Send + Sync>;

type Events = Arc<Mutex<Vec<EngineEvent>>>;

/// Windows of closing browsers that the engine must destroy itself; see `do_close`.
type ClosingWindows = Arc<Mutex<Vec<isize>>>;

/// Who has the keyboard: the shell's own UI, or a page. Shared with CEF's callbacks.
#[derive(Default)]
struct KeyboardOwner {
    /// When the shell last took the keyboard back; `None` while a page has it.
    shell_since: Mutex<Option<Instant>>,
}

impl KeyboardOwner {
    /// After the shell takes the keyboard, CEF can still report "the page got focus" for a
    /// moment without the user having chosen the page: a browser that was just created
    /// focuses itself, and X11 sends a focus-in to the child under the mouse pointer.
    const SETTLE: Duration = Duration::from_millis(500);

    fn set_shell(&self, shell: bool) {
        if let Ok(mut since) = self.shell_since.lock() {
            *since = shell.then(Instant::now);
        }
    }

    fn shell_has_it(&self) -> bool {
        self.shell_since.lock().is_ok_and(|since| since.is_some())
    }

    fn shell_just_took_it(&self) -> bool {
        self.shell_since
            .lock()
            .is_ok_and(|since| since.is_some_and(|at| at.elapsed() < Self::SETTLE))
    }
}

fn push(events: &Events, event: EngineEvent) {
    if let Ok(mut events) = events.lock() {
        events.push(event);
    }
}

wrap_browser_process_handler! {
    struct ProcessHandlerBuilder { schedule: PumpScheduler }
    impl BrowserProcessHandler {
        fn on_schedule_message_pump_work(&self, delay_ms: i64) {
            (self.schedule)(delay_ms);
        }
    }
}

wrap_app! {
    struct AppBuilder { schedule: Option<PumpScheduler>, proxy: Option<String> }
    impl App {
        fn on_before_command_line_processing(&self, process_type: Option<&CefString>, command_line: Option<&mut CommandLine>) {
            // Only the browser (main) process has an empty process type.
            if process_type.is_some_and(|process_type| !process_type.to_string().is_empty()) {
                return;
            }
            let Some(command_line) = command_line else { return };
            // The shell's window is an X11 window, so the page view must be one too.
            #[cfg(target_os = "linux")]
            command_line.append_switch_with_value(Some(&"ozone-platform".into()), Some(&"x11".into()));
            if let Some(proxy) = &self.proxy {
                command_line.append_switch_with_value(Some(&"proxy-server".into()), Some(&proxy.as_str().into()));
            }
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            self.schedule.clone().map(ProcessHandlerBuilder::new)
        }
    }
}

wrap_display_handler! {
    struct DisplayHandlerBuilder { tab: TabId, events: Events }
    impl DisplayHandler {
        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            let title = title.map(|title| title.to_string()).unwrap_or_default();
            push(&self.events, EngineEvent::TitleChanged { tab: self.tab, title });
        }

        fn on_address_change(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, url: Option<&CefString>) {
            if frame.is_some_and(|frame| frame.is_main() == 0) {
                return;
            }
            let url = url.map(|url| url.to_string()).unwrap_or_default();
            push(&self.events, EngineEvent::UrlChanged { tab: self.tab, url });
        }
    }
}

wrap_load_handler! {
    struct LoadHandlerBuilder { tab: TabId, events: Events }
    impl LoadHandler {
        fn on_loading_state_change(
            &self,
            _browser: Option<&mut Browser>,
            is_loading: ::std::os::raw::c_int,
            can_go_back: ::std::os::raw::c_int,
            can_go_forward: ::std::os::raw::c_int,
        ) {
            push(&self.events, EngineEvent::LoadState {
                tab: self.tab,
                loading: is_loading != 0,
                can_go_back: can_go_back != 0,
                can_go_forward: can_go_forward != 0,
            });
        }
    }
}

wrap_life_span_handler! {
    struct LifeSpanHandlerBuilder { events: Events, open_browsers: Arc<AtomicUsize>, closing: ClosingWindows }
    impl LifeSpanHandler {
        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: ::std::os::raw::c_int,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: ::std::os::raw::c_int,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            // Never let Chromium open its own top-level window; the shell opens a tab instead.
            if let Some(url) = target_url.map(|url| url.to_string()).filter(|url| !url.is_empty()) {
                push(&self.events, EngineEvent::OpenInNewTab { url });
            }
            1
        }

        fn on_after_created(&self, _browser: Option<&mut Browser>) {
            self.open_browsers.fetch_add(1, Ordering::SeqCst);
        }

        fn do_close(&self, browser: Option<&mut Browser>) -> ::std::os::raw::c_int {
            if !native::Native::DESTROYS_BROWSER_WINDOWS {
                return 0;
            }
            // Returning 1 tells CEF that the engine closes the browser's window. Left to
            // itself, CEF on Windows asks the top-level window to close instead, and
            // closing one tab would close the whole shell. Destroyed from `pump`, after
            // this callback has returned.
            let window = browser
                .and_then(|browser| browser.host())
                .map(|host| native::Native::window_id(host.window_handle()));
            if let (Some(window), Ok(mut closing)) = (window, self.closing.lock()) {
                closing.push(window);
            }
            1
        }

        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            self.open_browsers.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

wrap_focus_handler! {
    struct FocusHandlerBuilder { tab: TabId, events: Events, keyboard: Arc<KeyboardOwner> }
    impl FocusHandler {
        fn on_set_focus(&self, _browser: Option<&mut Browser>, _source: FocusSource) -> ::std::os::raw::c_int {
            // Returning 1 refuses the focus request. While the shell holds the keyboard, a
            // page that navigates must not pull it away from the address bar, and "system"
            // requests are side effects of the shell's own focus changes (X11 reports a
            // focus-in to the child under the mouse pointer). A real click on the page does
            // not ask here; it arrives as `on_got_focus`.
            self.keyboard.shell_has_it() as ::std::os::raw::c_int
        }

        fn on_got_focus(&self, _browser: Option<&mut Browser>) {
            if !self.keyboard.shell_just_took_it() {
                push(&self.events, EngineEvent::PageFocused { tab: self.tab });
            }
        }
    }
}

wrap_keyboard_handler! {
    struct KeyboardHandlerBuilder { events: Events, keyboard: Arc<KeyboardOwner> }
    impl KeyboardHandler {
        fn on_pre_key_event(
            &self,
            _browser: Option<&mut Browser>,
            event: Option<&KeyEvent>,
            _os_event: Option<&mut native::OsKeyEvent>,
            _is_keyboard_shortcut: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            let Some(event) = event else { return 0 };
            let key_down = event.type_ == KeyEventType::RAWKEYDOWN;
            if self.keyboard.shell_has_it() {
                // The key was meant for the shell's UI (e.g. the address bar): hand it back
                // and keep it, and its key-up and character events, away from the page.
                if key_down && let Some(key) = keys::stray_key(event.modifiers, event.windows_key_code, event.character) {
                    push(&self.events, EngineEvent::StrayKey(key));
                }
                return 1;
            }
            // While the page has the keyboard, the shell's own key bindings never see the key,
            // so browser-level shortcuts are picked out here and handed back.
            match key_down.then(|| keys::shortcut_for(event.modifiers, event.windows_key_code)).flatten() {
                Some(shortcut) => {
                    push(&self.events, EngineEvent::Shortcut(shortcut));
                    1
                }
                None => 0,
            }
        }
    }
}

wrap_client! {
    struct ClientBuilder { tab: TabId, events: Events, open_browsers: Arc<AtomicUsize>, closing: ClosingWindows, keyboard: Arc<KeyboardOwner> }
    impl Client {
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(DisplayHandlerBuilder::new(self.tab, self.events.clone()))
        }
        fn load_handler(&self) -> Option<LoadHandler> {
            Some(LoadHandlerBuilder::new(self.tab, self.events.clone()))
        }
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(LifeSpanHandlerBuilder::new(
                self.events.clone(),
                self.open_browsers.clone(),
                self.closing.clone(),
            ))
        }
        fn focus_handler(&self) -> Option<FocusHandler> {
            Some(FocusHandlerBuilder::new(self.tab, self.events.clone(), self.keyboard.clone()))
        }
        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            Some(KeyboardHandlerBuilder::new(self.events.clone(), self.keyboard.clone()))
        }
    }
}

fn https_proxy() -> Option<String> {
    std::env::var("HTTPS_PROXY")
        .or_else(|_| std::env::var("https_proxy"))
        .ok()
        .filter(|proxy| !proxy.is_empty())
}

/// Chromium starts its helper processes (renderer, GPU, network…) by running this same
/// executable again with a `--type=` argument. Returns that helper's exit code, or `None` if
/// this is the main process.
pub fn run_subprocess_if_needed() -> Option<i32> {
    if !std::env::args().any(|arg| arg.starts_with("--type=")) {
        return None;
    }
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let args = args::Args::new();
    let mut app = AppBuilder::new(None, None);
    Some(execute_process(
        Some(args.as_main_args()),
        Some(&mut app),
        std::ptr::null_mut(),
    ))
}

struct LiveTab {
    browser: Browser,
    host: HostWindow,
    bounds: PixelRect,
    visible: bool,
    /// True once the first page has started to arrive.
    committed: bool,
    /// True once the first page finished loading. Chromium ignores being hidden until it
    /// has shown a new browser once, so a hide before this is repeated then; see
    /// `take_events`.
    settled: bool,
}

impl LiveTab {
    fn child_window(&self) -> Option<sys::cef_window_handle_t> {
        self.browser.host().map(|host| host.window_handle())
    }
}

pub struct CefEngine {
    events: Events,
    tabs: HashMap<TabId, LiveTab>,
    open_browsers: Arc<AtomicUsize>,
    closing: ClosingWindows,
    /// True after the shell took the keyboard back with `set_focused(tab, false)`.
    keyboard: Arc<KeyboardOwner>,
    /// The tab whose page was last given the keyboard, to avoid telling CEF twice.
    focused_tab: Option<TabId>,
    /// The window page views were last embedded in; it gets the keyboard back.
    host: Option<HostWindow>,
    native: native::Native,
    shut_down: bool,
}

impl CefEngine {
    /// Starts Chromium in this process. `profile_dir` holds cookies, cache and settings.
    /// `schedule` is how CEF asks to be pumped; see [`PumpScheduler`].
    pub fn new(profile_dir: &std::path::Path, schedule: PumpScheduler) -> Result<Self, String> {
        let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
        let args = args::Args::new();
        let mut app = AppBuilder::new(Some(schedule), https_proxy());
        let settings = Settings {
            // The sandbox needs extra packaging on each OS; left off for the prototype.
            no_sandbox: 1,
            // The shell owns the main loop and calls `pump` when CEF asks for it.
            external_message_pump: 1,
            root_cache_path: profile_dir.to_string_lossy().as_ref().into(),
            log_severity: LogSeverity::ERROR,
            ..Default::default()
        };
        let initialized = initialize(
            Some(args.as_main_args()),
            Some(&settings),
            Some(&mut app),
            std::ptr::null_mut(),
        );
        if initialized != 1 {
            return Err("CEF failed to initialize".into());
        }
        Ok(Self {
            events: Events::default(),
            tabs: HashMap::new(),
            open_browsers: Arc::new(AtomicUsize::new(0)),
            closing: ClosingWindows::default(),
            keyboard: Arc::default(),
            focused_tab: None,
            host: None,
            native: native::Native::new(),
            shut_down: false,
        })
    }
}

impl CefEngine {
    /// Destroys the windows of browsers that agreed to close; see `do_close`.
    fn destroy_closing_windows(&self) {
        let windows = self
            .closing
            .lock()
            .map(|mut closing| std::mem::take(&mut *closing))
            .unwrap_or_default();
        for window in windows {
            self.native.destroy_window(window);
        }
    }
}

impl Engine for CefEngine {
    fn name(&self) -> &'static str {
        "cef"
    }

    fn create_tab(&mut self, tab: TabId, host: HostWindow, bounds: PixelRect, url: &str) {
        if self.tabs.contains_key(&tab) {
            return;
        }
        let mut client = ClientBuilder::new(
            tab,
            self.events.clone(),
            self.open_browsers.clone(),
            self.closing.clone(),
            self.keyboard.clone(),
        );
        self.host = Some(host);
        let parent = self.native.parent_for(host, bounds);
        let child = native::Native::child_rect(bounds);
        let rect = Rect {
            x: child.x,
            y: child.y,
            width: child.width,
            height: child.height,
        };
        let window_info = WindowInfo {
            // Alloy style is CEF's bare page view: no Chrome toolbar or tab strip of its own.
            runtime_style: RuntimeStyle::ALLOY,
            ..WindowInfo::default().set_as_child(parent, &rect)
        };
        let browser = browser_host_create_browser_sync(
            Some(&window_info),
            Some(&mut client),
            Some(&url.into()),
            Some(&BrowserSettings::default()),
            None,
            None,
        );
        match browser {
            Some(browser) => {
                self.tabs.insert(
                    tab,
                    LiveTab {
                        browser,
                        host,
                        bounds,
                        visible: true,
                        committed: false,
                        settled: false,
                    },
                );
            }
            None => eprintln!("cef: could not create a browser for {url}"),
        }
    }

    fn load_url(&mut self, tab: TabId, url: &str) {
        if let Some(frame) = self
            .tabs
            .get(&tab)
            .and_then(|live| live.browser.main_frame())
        {
            frame.load_url(Some(&url.into()));
        }
    }

    fn go_back(&mut self, tab: TabId) {
        if let Some(live) = self.tabs.get(&tab) {
            live.browser.go_back();
        }
    }

    fn go_forward(&mut self, tab: TabId) {
        if let Some(live) = self.tabs.get(&tab) {
            live.browser.go_forward();
        }
    }

    fn reload(&mut self, tab: TabId) {
        if let Some(live) = self.tabs.get(&tab) {
            live.browser.reload();
        }
    }

    fn set_bounds(&mut self, tab: TabId, bounds: PixelRect) {
        let Some(live) = self.tabs.get_mut(&tab) else {
            return;
        };
        if live.bounds == bounds {
            return;
        }
        live.bounds = bounds;
        if !live.visible {
            // Applied when the tab is shown.
            return;
        }
        if let Some(child) = live.child_window() {
            self.native.set_bounds(live.host, child, bounds);
        }
        if let Some(host) = live.browser.host() {
            host.notify_move_or_resize_started();
        }
    }

    fn set_visible(&mut self, tab: TabId, visible: bool) {
        let Some(live) = self.tabs.get_mut(&tab) else {
            return;
        };
        live.visible = visible;
        if let Some(child) = live.child_window() {
            self.native
                .set_visible(live.host, child, live.bounds, visible);
        }
    }

    fn focus_page(&mut self, tab: TabId) {
        let Some(live) = self.tabs.get(&tab) else {
            return;
        };
        self.keyboard.set_shell(false);
        // Always, because the native focus can have moved without the engine being told
        // (e.g. the window manager focusing the shell's window on a click).
        if let Some(child) = live.child_window() {
            self.native.focus_child(child);
        }
        // Only once: telling CEF again makes it report focus again, which would loop.
        if self.focused_tab != Some(tab) {
            self.focused_tab = Some(tab);
            if let Some(host) = live.browser.host() {
                host.set_focus(1);
            }
        }
    }

    fn focus_shell(&mut self) {
        self.keyboard.set_shell(true);
        if let Some(live) = self.focused_tab.take().and_then(|tab| self.tabs.get(&tab))
            && let Some(host) = live.browser.host()
        {
            host.set_focus(0);
        }
        if let Some(host) = self.host {
            self.native.focus_host(host);
        }
    }

    fn discard_tab(&mut self, tab: TabId) {
        let Some(live) = self.tabs.remove(&tab) else {
            return;
        };
        if self.focused_tab == Some(tab) {
            self.focused_tab = None;
        }
        if let Some(child) = live.child_window() {
            self.native
                .set_visible(live.host, child, live.bounds, false);
        }
        if let Some(host) = live.browser.host() {
            // Force close: skip `beforeunload` prompts. Chromium then ends the renderer
            // process if no other tab shares it.
            host.close_browser(1);
        }
    }

    fn is_live(&self, tab: TabId) -> bool {
        self.tabs.contains_key(&tab)
    }

    fn pump(&mut self) {
        if !self.shut_down {
            self.native.dispatch_native_events();
            do_message_loop_work();
            self.destroy_closing_windows();
        }
    }

    fn idle_pump_interval(&self) -> Duration {
        native::Native::IDLE_PUMP_INTERVAL
    }

    fn take_events(&mut self) -> Vec<EngineEvent> {
        let events = self
            .events
            .lock()
            .map(|mut events| std::mem::take(&mut *events))
            .unwrap_or_default();
        for event in &events {
            let (tab, loaded) = match event {
                EngineEvent::UrlChanged { tab, .. } => (tab, false),
                EngineEvent::LoadState { tab, loading, .. } => (tab, !loading),
                _ => continue,
            };
            let Some(live) = self.tabs.get_mut(tab) else {
                continue;
            };
            if !loaded {
                live.committed |= matches!(event, EngineEvent::UrlChanged { .. });
                continue;
            }
            // A new browser reports "not loading" once before its first page is even
            // requested; that one does not count.
            if live.settled || !live.committed {
                continue;
            }
            live.settled = true;
            if !live.visible {
                // A tab opened in the background was hidden before Chromium showed it.
                // Not repeated earlier than this: hidden for real before its first page
                // has loaded, a browser on Windows does not load the page until it is
                // shown (smoke test).
                if let Some(child) = live.child_window() {
                    self.native.hide_again(child, live.bounds);
                }
            }
        }
        events
    }

    fn shutdown(&mut self) {
        if self.shut_down {
            return;
        }
        let tabs: Vec<TabId> = self.tabs.keys().copied().collect();
        for tab in tabs {
            self.discard_tab(tab);
        }
        // CEF must see every browser close before it can shut down cleanly.
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.open_browsers.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
            // Closing a browser's window is itself a native event on X11.
            self.native.dispatch_native_events();
            do_message_loop_work();
            self.destroy_closing_windows();
            std::thread::sleep(Duration::from_millis(5));
        }
        self.shut_down = true;
        cef::shutdown();
    }
}
