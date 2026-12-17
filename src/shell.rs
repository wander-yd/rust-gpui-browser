//! The browser window drawn with GPUI: tab strip, toolbar with address bar, and the area the
//! engine's page view is placed in. It drives the engine only through [`Engine`].

use crate::address::url_for_input;
use crate::engine::{Engine, EngineEvent, HostWindow, PixelRect, Shortcut, StrayKey, TabId};
use crate::options::Options;
use crate::tabs::{Tab, TabStrip};
use crate::text_input::{TextInput, TextInputEvent};
use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use futures::future::{Either, select};
use gpui::{
    Context, Entity, Focusable, KeyBinding, Keystroke, Modifiers, MouseButton, Rgba, SharedString,
    Subscription, Window, actions, canvas, div, prelude::*, px, rgb,
};
use std::collections::HashSet;
use std::time::{Duration, Instant};

actions!(
    shell,
    [
        NewTab,
        CloseTab,
        FocusAddressBar,
        Reload,
        DiscardBackgroundTabs
    ]
);

/// Shortcuts that work while the shell's own UI has the keyboard. While a page has it, the
/// engine reports the same shortcuts through [`EngineEvent::Shortcut`].
pub fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new(secondary!("t"), NewTab, None),
        KeyBinding::new(secondary!("w"), CloseTab, None),
        KeyBinding::new(secondary!("l"), FocusAddressBar, None),
        KeyBinding::new(secondary!("r"), Reload, None),
        KeyBinding::new("f5", Reload, None),
    ]
}

const NEW_TAB_URL: &str = "about:blank";

const TAB_BAR_HEIGHT: f32 = 36.;
const TOOLBAR_HEIGHT: f32 = 40.;

// A quiet warm-dark palette.
const WINDOW_BG: u32 = 0x1f1b18;
const TOOLBAR_BG: u32 = 0x2b2622;
const FIELD_BG: u32 = 0x1a1714;
const HOVER_BG: u32 = 0x3a332e;
const TEXT: u32 = 0xe8dfd3;
const TEXT_DIM: u32 = 0x9c8f80;
const TEXT_DISABLED: u32 = 0x5e554c;
const ACCENT: u32 = 0xe0a458;

pub struct BrowserShell {
    engine: Box<dyn Engine>,
    tabs: TabStrip,
    address: Entity<TextInput>,
    /// The native window the page views are embedded in. `None` if the platform window
    /// cannot host one (then pages cannot be shown at all).
    host: Option<HostWindow>,
    /// Where the page view goes, in physical pixels. Known after the first layout.
    web_bounds: Option<PixelRect>,
    options: Options,
    /// Tabs that have finished loading at least once since startup.
    loaded_once: HashSet<TabId>,
    startup_reported: bool,
    _subscriptions: Vec<Subscription>,
}

impl BrowserShell {
    pub fn new(
        engine: Box<dyn Engine>,
        pump_requests: UnboundedReceiver<i64>,
        options: Options,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let host = host_window(window);
        if host.is_none() {
            eprintln!(
                "shell: this window cannot host a native page view ({} engine)",
                engine.name()
            );
        }
        let address = cx.new(|cx| TextInput::new("Search or enter address", cx));
        let address_focus = address.focus_handle(cx);
        let subscriptions = vec![
            cx.subscribe_in(&address, window, Self::on_address_event),
            cx.on_focus(&address_focus, window, Self::on_address_focused),
        ];

        let mut tabs = TabStrip::default();
        let startup_urls: &[String] = &options.urls;
        if startup_urls.is_empty() {
            tabs.open(NEW_TAB_URL);
        }
        for url in startup_urls {
            tabs.open(url);
        }
        if let Some(first) = tabs.tabs().first().map(|tab| tab.id) {
            tabs.activate(first);
        }

        Self::spawn_pump_loop(pump_requests, window, cx);
        // Closing the window is the only way to quit, so shut the engine down there.
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            this.update(cx, |this, _| this.engine.shutdown()).ok();
            true
        });

        Self {
            engine,
            tabs,
            address,
            host,
            web_bounds: None,
            options,
            loaded_once: HashSet::new(),
            startup_reported: false,
            _subscriptions: subscriptions,
        }
    }

    /// Runs the engine's message loop from GPUI's: whenever the engine asks, and on a slow
    /// fallback tick.
    fn spawn_pump_loop(
        mut pump_requests: UnboundedReceiver<i64>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let mut next_pump = Instant::now();
            loop {
                let wait = next_pump.saturating_duration_since(Instant::now());
                let timer = cx.background_executor().timer(wait);
                match select(pump_requests.next(), timer).await {
                    // The engine wants to run after `delay_ms`.
                    Either::Left((Some(delay_ms), _)) => {
                        let requested =
                            Instant::now() + Duration::from_millis(delay_ms.max(0) as u64);
                        next_pump = next_pump.min(requested);
                    }
                    // The engine is gone.
                    Either::Left((None, _)) => break,
                    Either::Right(_) => {
                        let pumped = this.update_in(cx, |this, window, cx| {
                            this.pump_engine(window, cx);
                            this.engine.idle_pump_interval()
                        });
                        let Ok(idle_interval) = pumped else { break };
                        next_pump = Instant::now() + idle_interval;
                    }
                }
            }
        })
        .detach();
    }

    fn pump_engine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.engine.pump();
        let events = self.engine.take_events();
        if events.is_empty() {
            return;
        }
        for event in events {
            self.on_engine_event(event, window, cx);
        }
        self.report_startup_progress();
        cx.notify();
    }

    fn on_engine_event(&mut self, event: EngineEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            EngineEvent::TitleChanged { tab, title } => {
                if let Some(tab) = self.tabs.get_mut(tab) {
                    tab.title = title;
                }
                if self.tabs.active_id() == Some(tab) {
                    self.update_window_title(window);
                }
            }
            EngineEvent::UrlChanged { tab, url } => {
                if let Some(tab) = self.tabs.get_mut(tab) {
                    tab.url = url.clone();
                }
                // Do not overwrite what the user is typing.
                let typing = self.address.focus_handle(cx).is_focused(window);
                if self.tabs.active_id() == Some(tab) && !typing {
                    self.address
                        .update(cx, |address, cx| address.set_text(shown_url(&url), cx));
                }
            }
            EngineEvent::LoadState {
                tab,
                loading,
                can_go_back,
                can_go_forward,
            } => {
                if let Some(state) = self.tabs.get_mut(tab) {
                    state.loading = loading;
                    state.can_go_back = can_go_back;
                    state.can_go_forward = can_go_forward;
                    if !loading {
                        self.loaded_once.insert(tab);
                    }
                }
            }
            EngineEvent::OpenInNewTab { url } => self.open_tab(&url, window, cx),
            EngineEvent::PageFocused { tab } => {
                if self.tabs.active_id() == Some(tab) {
                    self.focus_page(tab, window, cx);
                }
            }
            EngineEvent::StrayKey(key) => {
                // Deferred: the key may trigger one of this view's own actions, which cannot
                // run while this view is being updated.
                window.defer(cx, move |window, cx| {
                    window.dispatch_keystroke(keystroke_for(key), cx);
                });
            }
            EngineEvent::Shortcut(shortcut) => match shortcut {
                Shortcut::NewTab => self.new_tab(&NewTab, window, cx),
                Shortcut::CloseTab => self.close_active_tab(&CloseTab, window, cx),
                Shortcut::FocusAddressBar => self.focus_address_bar(&FocusAddressBar, window, cx),
                Shortcut::Reload => self.reload(&Reload, window, cx),
            },
        }
    }

    /// For the memory benchmark: says on stdout when the startup tabs are loaded, and
    /// optionally discards the background ones.
    fn report_startup_progress(&mut self) {
        if self.startup_reported
            || !(self.options.report_ready || self.options.discard_background_when_loaded)
        {
            return;
        }
        let all_loaded = self
            .tabs
            .tabs()
            .iter()
            .all(|tab| tab.discarded || (!tab.loading && self.loaded_once.contains(&tab.id)));
        if !all_loaded {
            return;
        }
        self.startup_reported = true;
        println!("READY tabs={}", self.tabs.len());
        if self.options.discard_background_when_loaded {
            let discarded = self.discard_background();
            println!("DISCARDED tabs={discarded}");
        }
    }

    // ---- tabs ----

    /// Makes sure the engine has a page view for the active tab, placed and visible.
    fn show_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(host), Some(bounds)) = (self.host, self.web_bounds) else {
            return;
        };
        self.update_window_title(window);
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        if self.engine.is_live(tab.id) {
            self.engine.set_bounds(tab.id, bounds);
            self.engine.set_visible(tab.id, true);
        } else if !is_blank(&tab.url) {
            // First show, or coming back to a discarded tab: (re)create it from its URL.
            self.engine.create_tab(tab.id, host, bounds, &tab.url);
            if let Some(tab) = self.tabs.get_mut(tab.id) {
                tab.discarded = false;
            }
        }
        self.address
            .update(cx, |address, cx| address.set_text(shown_url(&tab.url), cx));
        cx.notify();
    }

    /// Puts the keyboard where a user expects it after switching to the active tab: in the
    /// page, or in the address bar if the tab is still blank.
    fn focus_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.tabs.active() {
            Some(tab) if self.engine.is_live(tab.id) => self.focus_page(tab.id, window, cx),
            _ => self.focus_address_bar(&FocusAddressBar, window, cx),
        }
    }

    fn update_window_title(&self, window: &mut Window) {
        match self.tabs.active() {
            Some(tab) if !shown_url(tab.label()).is_empty() => {
                window.set_window_title(&format!("{} - {}", tab.label(), crate::APP_NAME));
            }
            _ => window.set_window_title(crate::APP_NAME),
        }
    }

    fn activate(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(previous) = self.tabs.activate(id) {
            self.engine.set_visible(previous, false);
        }
        self.show_active_tab(window, cx);
        self.focus_active_tab(window, cx);
    }

    fn open_tab(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.tabs.open(url);
        self.activate(id, window, cx);
    }

    fn close_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.engine.discard_tab(id);
        self.loaded_once.remove(&id);
        match self.tabs.close(id) {
            Some(next) => self.activate(next, window, cx),
            None => self.show_active_tab(window, cx),
        }
        if self.tabs.len() == 0 {
            self.focus_address_bar(&FocusAddressBar, window, cx);
        }
        cx.notify();
    }

    /// Frees the page view of every background tab. Returns how many were discarded.
    fn discard_background(&mut self) -> usize {
        let background = self.tabs.background_live();
        for id in &background {
            self.engine.discard_tab(*id);
            if let Some(tab) = self.tabs.get_mut(*id) {
                tab.discarded = true;
                tab.loading = false;
            }
        }
        background.len()
    }

    /// Creates the page views of the startup tabs once the page area's size is known.
    /// Background tabs load too, hidden, as they do in other browsers.
    fn create_startup_tabs(&mut self) {
        let (Some(host), Some(bounds)) = (self.host, self.web_bounds) else {
            return;
        };
        let active = self.tabs.active_id();
        let pending: Vec<Tab> = self
            .tabs
            .tabs()
            .iter()
            .filter(|tab| !tab.discarded && !is_blank(&tab.url) && !self.engine.is_live(tab.id))
            .cloned()
            .collect();
        for tab in pending {
            self.engine.create_tab(tab.id, host, bounds, &tab.url);
            if Some(tab.id) != active {
                self.engine.set_visible(tab.id, false);
            }
        }
    }

    fn web_area_changed(&mut self, bounds: PixelRect, window: &mut Window, cx: &mut Context<Self>) {
        let first_layout = self.web_bounds.replace(bounds).is_none();
        if first_layout {
            self.create_startup_tabs();
        }
        self.show_active_tab(window, cx);
        if first_layout {
            self.focus_active_tab(window, cx);
        }
    }

    // ---- actions ----

    fn new_tab(&mut self, _: &NewTab, window: &mut Window, cx: &mut Context<Self>) {
        // A blank tab has no page view yet; `activate` puts the keyboard in the address bar.
        self.open_tab(NEW_TAB_URL, window, cx);
    }

    fn close_active_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.tabs.active_id() {
            self.close_tab(id, window, cx);
        }
    }

    fn focus_address_bar(
        &mut self,
        _: &FocusAddressBar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Must happen before GPUI's own focus change: while the page's native window holds
        // the keyboard, GPUI treats this window as inactive and reports no focus changes.
        self.take_keyboard_from_page();
        window.focus(&self.address.focus_handle(cx), cx);
    }

    /// The page view is a separate native window with its own keyboard focus; this takes the
    /// keyboard back to the shell's window, or typing would still go to the page.
    fn take_keyboard_from_page(&mut self) {
        self.engine.focus_shell();
    }

    /// Runs whenever the address bar gains focus, by click or by shortcut.
    fn on_address_focused(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.take_keyboard_from_page();
        self.address
            .update(cx, |address, cx| address.select_everything(cx));
    }

    fn reload(&mut self, _: &Reload, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.tabs.active_id() {
            self.engine.reload(id);
            // Clicking a toolbar button moved the keyboard to the shell's window.
            self.focus_active_tab(window, cx);
        }
    }

    fn discard_background_tabs(
        &mut self,
        _: &DiscardBackgroundTabs,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.discard_background();
        cx.notify();
    }

    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.tabs.active_id() {
            self.engine.go_back(id);
            self.focus_active_tab(window, cx);
        }
    }

    fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.tabs.active_id() {
            self.engine.go_forward(id);
            self.focus_active_tab(window, cx);
        }
    }

    fn on_address_event(
        &mut self,
        _: &Entity<TextInput>,
        event: &TextInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TextInputEvent::Submitted(text) => {
                let Some(url) = url_for_input(text) else {
                    return;
                };
                match self.tabs.active_id() {
                    Some(id) => {
                        if let Some(tab) = self.tabs.get_mut(id) {
                            tab.url = url.clone();
                        }
                        if self.engine.is_live(id) {
                            self.engine.load_url(id, &url);
                        } else {
                            // A blank tab gets its page view on its first navigation.
                            self.show_active_tab(window, cx);
                        }
                        self.focus_page(id, window, cx);
                    }
                    None => self.open_tab(&url, window, cx),
                }
            }
            TextInputEvent::Cancelled => {
                // Put the page's real address back and return to the page.
                if let Some(tab) = self.tabs.active().cloned() {
                    self.address
                        .update(cx, |address, cx| address.set_text(shown_url(&tab.url), cx));
                    self.focus_page(tab.id, window, cx);
                }
            }
        }
    }

    fn focus_page(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        window.blur(cx);
        self.engine.focus_page(id);
    }

    // ---- rendering ----

    fn render_tab(&self, tab: &Tab, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let id = tab.id;
        let active = self.tabs.active_id() == Some(id);
        let label: SharedString = if tab.label().is_empty() || tab.label() == NEW_TAB_URL {
            "New tab".into()
        } else {
            tab.label().to_string().into()
        };
        div()
            .id(("tab", id.0 as usize))
            .flex()
            .flex_1()
            .items_center()
            .gap_1()
            .min_w(px(48.))
            .max_w(px(220.))
            .h(px(TAB_BAR_HEIGHT - 6.))
            .pl_3()
            .pr_1()
            .rounded_t_md()
            .when(active, |tab| tab.bg(rgb(TOOLBAR_BG)))
            .when(!active, |tab| tab.hover(|style| style.bg(rgb(HOVER_BG))))
            .text_color(rgb(if active { TEXT } else { TEXT_DIM }))
            .on_click(cx.listener(move |this, _, window, cx| this.activate(id, window, cx)))
            // A small dot: accent while loading, hollow-looking grey when discarded.
            .when(tab.loading, |tab| {
                tab.child(div().size(px(6.)).rounded_full().bg(rgb(ACCENT)))
            })
            .when(tab.discarded, |tab| {
                tab.child(div().size(px(6.)).rounded_full().bg(rgb(TEXT_DISABLED)))
            })
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(
                div()
                    .id(("close-tab", id.0 as usize))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(20.))
                    .rounded_sm()
                    .text_color(rgb(TEXT_DIM))
                    .hover(|style| style.bg(rgb(HOVER_BG)).text_color(rgb(TEXT)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_tab(id, window, cx);
                    }))
                    .child("×"),
            )
    }

    fn render_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let background_live = self.tabs.background_live().len();
        div()
            .flex()
            .flex_none()
            .items_end()
            .gap_1()
            .h(px(TAB_BAR_HEIGHT))
            .px_2()
            .children(
                self.tabs
                    .tabs()
                    .iter()
                    .map(|tab| self.render_tab(tab, cx))
                    .collect::<Vec<_>>(),
            )
            .child(
                icon_button("new-tab", "+", true)
                    .mb(px(3.))
                    .on_click(cx.listener(|this, _, window, cx| this.new_tab(&NewTab, window, cx))),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("discard-background")
                    .flex()
                    .items_center()
                    .h(px(24.))
                    .mb(px(3.))
                    .px_2()
                    .rounded_md()
                    .text_size(px(12.))
                    .text_color(rgb(if background_live > 0 {
                        TEXT_DIM
                    } else {
                        TEXT_DISABLED
                    }))
                    .when(background_live > 0, |button| {
                        button.hover(|style| style.bg(rgb(HOVER_BG)).text_color(rgb(TEXT)))
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.discard_background_tabs(&DiscardBackgroundTabs, window, cx)
                    }))
                    .child(format!("Sleep background tabs ({background_live})")),
            )
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let active = self.tabs.active();
        let can_go_back = active.is_some_and(|tab| tab.can_go_back);
        let can_go_forward = active.is_some_and(|tab| tab.can_go_forward);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(px(TOOLBAR_HEIGHT))
            .px_2()
            .bg(rgb(TOOLBAR_BG))
            .child(
                icon_button("back", "←", can_go_back)
                    .on_click(cx.listener(|this, _, window, cx| this.go_back(window, cx))),
            )
            .child(
                icon_button("forward", "→", can_go_forward)
                    .on_click(cx.listener(|this, _, window, cx| this.go_forward(window, cx))),
            )
            .child(
                icon_button("reload", "↻", active.is_some())
                    .on_click(cx.listener(|this, _, window, cx| this.reload(&Reload, window, cx))),
            )
            .child(
                div()
                    .id("address-bar")
                    .flex()
                    .flex_1()
                    .items_center()
                    .h(px(28.))
                    .ml_1()
                    .px_3()
                    .rounded_md()
                    .bg(rgb(FIELD_BG))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.focus_address_bar(&FocusAddressBar, window, cx)
                        }),
                    )
                    .child(self.address.clone()),
            )
    }

    fn render_web_area(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity();
        // The page itself is drawn by the engine in a native child window placed exactly over
        // this element. GPUI only reports where the element ended up.
        canvas(
            move |bounds, window, cx| {
                let rect = PixelRect::from_logical(
                    bounds.origin.x.into(),
                    bounds.origin.y.into(),
                    bounds.size.width.into(),
                    bounds.size.height.into(),
                    window.scale_factor(),
                );
                if this.read(cx).web_bounds != Some(rect) {
                    // Layout is still running; apply the change right after it.
                    window.defer(cx, move |window, cx| {
                        this.update(cx, |this, cx| this.web_area_changed(rect, window, cx));
                    });
                }
            },
            |_, _, _, _| {},
        )
        .flex_1()
        .w_full()
    }
}

impl Render for BrowserShell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(WINDOW_BG))
            .text_color(rgb(TEXT))
            .text_size(px(13.))
            .on_action(cx.listener(Self::new_tab))
            .on_action(cx.listener(Self::close_active_tab))
            .on_action(cx.listener(Self::focus_address_bar))
            .on_action(cx.listener(Self::reload))
            .on_action(cx.listener(Self::discard_background_tabs))
            .child(self.render_tab_bar(cx))
            .child(self.render_toolbar(cx))
            .child(self.render_web_area(cx))
    }
}

fn icon_button(id: &'static str, glyph: &'static str, enabled: bool) -> gpui::Stateful<gpui::Div> {
    let color: Rgba = rgb(if enabled { TEXT } else { TEXT_DISABLED });
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.))
        .rounded_md()
        .text_size(px(16.))
        .text_color(color)
        .when(enabled, |button| {
            button.hover(|style| style.bg(rgb(HOVER_BG)))
        })
        .child(glyph)
}

fn keystroke_for(key: StrayKey) -> Keystroke {
    Keystroke {
        modifiers: Modifiers {
            control: key.control,
            alt: key.alt,
            shift: key.shift,
            platform: key.meta,
            function: false,
        },
        key: key.key,
        key_char: key.text,
    }
}

fn is_blank(url: &str) -> bool {
    url == NEW_TAB_URL
}

/// A blank new tab shows an empty address bar rather than `about:blank`.
fn shown_url(url: &str) -> &str {
    if is_blank(url) { "" } else { url }
}

/// The native handle of the GPUI window, in the form the engine embeds into.
fn host_window(window: &Window) -> Option<HostWindow> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xcb(handle) => Some(HostWindow::X11(handle.window.get())),
        RawWindowHandle::Xlib(handle) => Some(HostWindow::X11(handle.window as u32)),
        RawWindowHandle::Win32(handle) => Some(HostWindow::Win32(handle.hwnd.get())),
        _ => None,
    }
}
