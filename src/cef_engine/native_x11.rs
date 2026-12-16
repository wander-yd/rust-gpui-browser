//! Linux (X11) half of the windowed-child embedding: place, show, hide and focus the native
//! child window Chromium created inside the shell's window.
//!
//! Chromium is not parented to the shell's window directly. GPUI's X11 window uses a 32-bit
//! (ARGB) visual, while CEF creates its child with the screen's default 24-bit visual and
//! "copy the colormap from the parent", which the X server rejects (`BadMatch`) under a
//! parent with a different visual. So this module puts one plain container window with the
//! default visual over the page area and gives CEF that as its parent.

use crate::engine::{HostWindow, PixelRect};
use cef::sys::cef_window_handle_t;
use std::cell::RefCell;
use std::collections::HashMap;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    ConfigureWindowAux, ConnectionExt, CreateWindowAux, InputFocus, StackMode, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT};

/// The native event type CEF passes to keyboard handlers on this platform.
pub type OsKeyEvent = cef::sys::XEvent;

/// Shown for an instant before a page paints; matches the shell's window background.
const CONTAINER_BACKGROUND: u32 = 0x1f1b18;

/// `g_main_context_iteration` from the GLib that libcef already loaded.
type GlibIteration = unsafe extern "C" fn(context: *mut std::ffi::c_void, may_block: i32) -> i32;

pub struct Native {
    /// See [`Native::dispatch_native_events`].
    glib_iteration: Option<GlibIteration>,
    /// A second, private connection to the X server. X11 lets any client configure any
    /// window, so this does not need to share GPUI's or Chromium's connection.
    connection: Option<(RustConnection, usize)>,
    /// The container created inside each host window.
    containers: RefCell<HashMap<u32, Container>>,
}

/// The windows that hold the pages of one host window, bottom to top: the browsers of the
/// tabs that are not shown, the cover, then the browser of the tab that is shown.
#[derive(Clone, Copy)]
struct Container {
    /// CEF's parent window. See [`Native::parent_for`].
    window: u32,
    /// An empty window that hides every browser stacked below it.
    ///
    /// Chromium treats a page as hidden (no painting, throttled timers, `visibilityState`
    /// "hidden") only when the X server reports its window as fully obscured. It does not
    /// notice when an ancestor window is unmapped, so hidden tabs stay mapped under this.
    cover: u32,
}

impl Native {
    pub fn new() -> Self {
        let connection = x11rb::connect(None);
        if let Err(error) = &connection {
            eprintln!("x11: cannot connect to the display: {error}");
        }
        // Looked up at run time so that building does not need GLib's development files.
        // SAFETY: the symbol name is a valid C string, and if present it is GLib's function
        // with exactly this signature.
        let glib_iteration = unsafe {
            let symbol = libc::dlsym(libc::RTLD_DEFAULT, c"g_main_context_iteration".as_ptr());
            (!symbol.is_null())
                .then(|| std::mem::transmute::<*mut libc::c_void, GlibIteration>(symbol))
        };
        if glib_iteration.is_none() {
            eprintln!("x11: GLib not found; pages will not receive mouse or keyboard input");
        }
        Self {
            glib_iteration,
            connection: connection.ok(),
            containers: RefCell::default(),
        }
    }

    /// How often to call [`Native::dispatch_native_events`] when nothing else asks for it.
    /// Nothing wakes the shell when Chromium's X11 connection has input waiting, so this is
    /// the worst-case delay before a click or key reaches the page.
    pub const IDLE_PUMP_INTERVAL: std::time::Duration = std::time::Duration::from_millis(8);

    /// Delivers Chromium's pending X11 events (mouse, keyboard, resize).
    ///
    /// Chromium reads its X11 connection from a GLib event source. With CEF's external
    /// message pump, `do_message_loop_work` does not run GLib's main loop, and GPUI's main
    /// loop is not GLib either, so it is run here by hand.
    pub fn dispatch_native_events(&self) {
        let Some(iteration) = self.glib_iteration else {
            return;
        };
        // Bounded so that a flood of events cannot starve the shell's own UI.
        for _ in 0..256 {
            // SAFETY: a null context means GLib's default main context, which Chromium's UI
            // thread (this thread) owns; `0` makes the call return instead of waiting.
            if unsafe { iteration(std::ptr::null_mut(), 0) } == 0 {
                break;
            }
        }
    }

    /// The window CEF should create its browser inside, covering `bounds` of `host`.
    pub fn parent_for(&self, host: HostWindow, bounds: PixelRect) -> cef_window_handle_t {
        let (Some((connection, screen)), HostWindow::X11(host)) = (&self.connection, host) else {
            return 0;
        };
        if let Some(container) = self.containers.borrow().get(&host) {
            return container.window as cef_window_handle_t;
        }
        let screen = &connection.setup().roots[*screen];
        let (Ok(container), Ok(cover)) = (connection.generate_id(), connection.generate_id())
        else {
            return 0;
        };
        // A different depth than the parent is only accepted with an explicit visual,
        // colormap and border pixel.
        let aux = CreateWindowAux::new()
            .background_pixel(CONTAINER_BACKGROUND)
            .border_pixel(0)
            .colormap(screen.default_colormap);
        let created = connection.create_window(
            screen.root_depth,
            container,
            host,
            bounds.x as i16,
            bounds.y as i16,
            bounds.width.max(1) as u16,
            bounds.height.max(1) as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            screen.root_visual,
            &aux,
        );
        let cover_created = connection.create_window(
            COPY_DEPTH_FROM_PARENT,
            cover,
            container,
            0,
            0,
            bounds.width.max(1) as u16,
            bounds.height.max(1) as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            COPY_FROM_PARENT,
            &CreateWindowAux::new().background_pixel(CONTAINER_BACKGROUND),
        );
        let mapped = connection
            .map_window(cover)
            .and_then(|_| connection.map_window(container));
        // Wait for the server so that CEF, on its own connection, finds the window.
        if created.is_err()
            || cover_created.is_err()
            || mapped.is_err()
            || connection.sync().is_err()
        {
            eprintln!("x11: could not create the page container window");
            return 0;
        }
        self.containers.borrow_mut().insert(
            host,
            Container {
                window: container,
                cover,
            },
        );
        container as cef_window_handle_t
    }

    /// Where CEF should put its browser inside the window from [`Native::parent_for`].
    pub fn child_rect(bounds: PixelRect) -> PixelRect {
        PixelRect {
            x: 0,
            y: 0,
            ..bounds
        }
    }

    pub fn set_bounds(&self, host: HostWindow, child: cef_window_handle_t, bounds: PixelRect) {
        let (Some((connection, _)), HostWindow::X11(host)) = (&self.connection, host) else {
            return;
        };
        let width = bounds.width.max(1) as u32;
        let height = bounds.height.max(1) as u32;
        let aux = ConfigureWindowAux::new()
            .x(0)
            .y(0)
            .width(width)
            .height(height);
        if let Some(container) = self.containers.borrow().get(&host) {
            let _ = connection.configure_window(container.window, &aux.x(bounds.x).y(bounds.y));
            let _ = connection.configure_window(container.cover, &aux);
        }
        let _ = connection.configure_window(child as u32, &aux);
        let _ = connection.flush();
    }

    /// Shows a browser by raising it above the cover, or hides it by lowering it below.
    /// See [`Container::cover`] for why a hidden browser is not unmapped.
    pub fn set_visible(
        &self,
        host: HostWindow,
        child: cef_window_handle_t,
        bounds: PixelRect,
        visible: bool,
    ) {
        if visible {
            // A hidden browser is not resized with the window.
            self.set_bounds(host, child, bounds);
        }
        let Some((connection, _)) = &self.connection else {
            return;
        };
        let stack_mode = if visible {
            StackMode::ABOVE
        } else {
            StackMode::BELOW
        };
        let aux = ConfigureWindowAux::new().stack_mode(stack_mode);
        let _ = connection.configure_window(child as u32, &aux);
        let _ = connection.flush();
    }

    /// CEF closes a browser's own X11 window when the browser closes.
    pub const DESTROYS_BROWSER_WINDOWS: bool = false;

    pub fn window_id(window: cef_window_handle_t) -> isize {
        window as isize
    }

    pub fn destroy_window(&self, _window: isize) {}

    /// Nothing to do: the X server tells Chromium whenever a browser becomes covered.
    pub fn hide_again(&self, _child: cef_window_handle_t, _bounds: PixelRect) {}

    /// Gives keyboard focus to the browser's window. Chromium does not take X11 input focus
    /// for an embedded child by itself; without this, keys only reach the page while the
    /// mouse pointer is over it.
    pub fn focus_child(&self, child: cef_window_handle_t) {
        let Some((connection, _)) = &self.connection else {
            return;
        };
        let child = child as u32;
        // Chromium answers a focus-in by moving the focus on to its own inner window. Taking
        // it back from there would make the two chase each other forever.
        if self.focus_is_inside(connection, child) {
            return;
        }
        let _ = connection.set_input_focus(InputFocus::PARENT, child, x11rb::CURRENT_TIME);
        let _ = connection.flush();
    }

    /// Whether the X11 input focus is on `window` or one of its descendants.
    fn focus_is_inside(&self, connection: &RustConnection, window: u32) -> bool {
        let Some(mut current) = connection
            .get_input_focus()
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| reply.focus)
        else {
            return false;
        };
        // Chromium nests only a couple of windows; the bound guards against a stale tree.
        for _ in 0..16 {
            if current == window {
                return true;
            }
            let Some(tree) = connection
                .query_tree(current)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
            else {
                return false;
            };
            if tree.parent == x11rb::NONE || tree.parent == tree.root {
                return false;
            }
            current = tree.parent;
        }
        false
    }

    /// Gives keyboard focus back to the shell's own window.
    pub fn focus_host(&self, host: HostWindow) {
        let (Some((connection, _)), HostWindow::X11(window)) = (&self.connection, host) else {
            return;
        };
        let _ = connection.set_input_focus(InputFocus::PARENT, window, x11rb::CURRENT_TIME);
        let _ = connection.flush();
    }
}
