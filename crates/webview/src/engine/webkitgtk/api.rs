//! The libraries of `WebKitGTK` and what is used of them, opened when the first web view is made.
//!
//! Nothing here is linked: the program starts on a system that has none of these libraries, and
//! the first page asks for them. Each function is looked up by name and kept as a function
//! pointer with the signature its header gives.

use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};

use libloading::Library;

/// A pointer to an object of the libraries, which this file does not look into.
pub(super) type Ptr = *mut c_void;
/// A function that a signal calls; its real signature is the signal's, and it is cast to this to
/// be handed over.
pub(super) type Callback = unsafe extern "C" fn();
/// A function that frees what it is given.
pub(super) type Destroy = unsafe extern "C" fn(Ptr);
/// A function that runs when the main loop is idle, and again if it answers 1.
pub(super) type Source = unsafe extern "C" fn(Ptr) -> c_int;

/// A rectangle as cairo has it.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct CairoRect {
    pub x: c_int,
    pub y: c_int,
    pub width: c_int,
    pub height: c_int,
}

/// A color as GDK has it: each part from 0 to 1.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Rgba {
    pub red: f64,
    pub green: f64,
    pub blue: f64,
    pub alpha: f64,
}

/// The start of the event of a key press, as `gdk/gdkevents.h` lays it out.
#[repr(C)]
pub(super) struct KeyEvent {
    pub kind: c_int,
    pub window: Ptr,
    pub send_event: i8,
    pub time: u32,
    pub state: c_uint,
    pub keyval: c_uint,
}

/// Declares the table of functions: each field is looked up in the library it names when the
/// table is made.
macro_rules! table {
    ($($field:ident: $library:ident = $symbol:literal, $signature:ty;)*) => {
        /// The functions used, by the name of the library's own.
        pub(super) struct Api {
            $(pub $field: $signature,)*
            /// Runs a script without waiting for its result (`WebKitGTK` 2.40 and later).
            pub evaluate_javascript: Option<EvaluateJavascript>,
            /// Runs a script without waiting for its result (before 2.40).
            pub run_javascript: Option<RunJavascript>,
        }

        impl Api {
            fn from(libraries: &Libraries) -> Result<Self, String> {
                Ok(Self {
                    $($field: look_up(&libraries.$library, concat!($symbol, "\0"))?,)*
                    evaluate_javascript: look_up(&libraries.webkit, "webkit_web_view_evaluate_javascript\0").ok(),
                    run_javascript: look_up(&libraries.webkit, "webkit_web_view_run_javascript\0").ok(),
                })
            }
        }
    };
}

type EvaluateJavascript =
    unsafe extern "C" fn(Ptr, *const c_char, isize, *const c_char, *const c_char, Ptr, Ptr, Ptr);
type RunJavascript = unsafe extern "C" fn(Ptr, *const c_char, Ptr, Ptr, Ptr);

table! {
    // GLib.
    idle_add: glib = "g_idle_add_full", unsafe extern "C" fn(c_int, Source, Ptr, Option<Destroy>) -> c_uint;
    malloc: glib = "g_malloc", unsafe extern "C" fn(usize) -> Ptr;
    free: glib = "g_free", unsafe extern "C" fn(Ptr);
    // GObject.
    signal_connect: gobject = "g_signal_connect_data", unsafe extern "C" fn(Ptr, *const c_char, Callback, Ptr, Option<Destroy>, c_int) -> c_ulong;
    object_new: gobject = "g_object_new", unsafe extern "C" fn(c_ulong, *const c_char, ...) -> Ptr;
    object_set: gobject = "g_object_set", unsafe extern "C" fn(Ptr, *const c_char, ...);
    object_unref: gobject = "g_object_unref", unsafe extern "C" fn(Ptr);
    // GIO.
    memory_stream: gio = "g_memory_input_stream_new_from_data", unsafe extern "C" fn(Ptr, isize, Option<Destroy>) -> Ptr;
    // GTK and GDK.
    allow_backends: gdk = "gdk_set_allowed_backends", unsafe extern "C" fn(*const c_char);
    gtk_init: gtk = "gtk_init_check", unsafe extern "C" fn(*mut c_int, *mut Ptr) -> c_int;
    gtk_main: gtk = "gtk_main", unsafe extern "C" fn();
    gtk_settings: gtk = "gtk_settings_get_default", unsafe extern "C" fn() -> Ptr;
    plug_new: gtk = "gtk_plug_new", unsafe extern "C" fn(c_ulong) -> Ptr;
    container_add: gtk = "gtk_container_add", unsafe extern "C" fn(Ptr, Ptr);
    widget_show_all: gtk = "gtk_widget_show_all", unsafe extern "C" fn(Ptr);
    widget_hide: gtk = "gtk_widget_hide", unsafe extern "C" fn(Ptr);
    widget_destroy: gtk = "gtk_widget_destroy", unsafe extern "C" fn(Ptr);
    widget_realize: gtk = "gtk_widget_realize", unsafe extern "C" fn(Ptr);
    widget_window: gtk = "gtk_widget_get_window", unsafe extern "C" fn(Ptr) -> Ptr;
    widget_grab_focus: gtk = "gtk_widget_grab_focus", unsafe extern "C" fn(Ptr);
    window_move_resize: gdk = "gdk_window_move_resize", unsafe extern "C" fn(Ptr, c_int, c_int, c_int, c_int);
    window_shape: gdk = "gdk_window_shape_combine_region", unsafe extern "C" fn(Ptr, Ptr, c_int, c_int);
    window_xid: gdk = "gdk_x11_window_get_xid", unsafe extern "C" fn(Ptr) -> c_ulong;
    x_display: gdk = "gdk_x11_get_default_xdisplay", unsafe extern "C" fn() -> Ptr;
    // Cairo, whose regions GDK cuts windows with.
    region_new: cairo = "cairo_region_create_rectangle", unsafe extern "C" fn(*const CairoRect) -> Ptr;
    region_subtract: cairo = "cairo_region_subtract_rectangle", unsafe extern "C" fn(Ptr, *const CairoRect) -> c_int;
    region_destroy: cairo = "cairo_region_destroy", unsafe extern "C" fn(Ptr);
    // Xlib, which gives the keyboard to a window that is not the toplevel.
    set_input_focus: x11 = "XSetInputFocus", unsafe extern "C" fn(Ptr, c_ulong, c_int, c_ulong) -> c_int;
    x_flush: x11 = "XFlush", unsafe extern "C" fn(Ptr) -> c_int;
    // The web view.
    data_manager_new: webkit = "webkit_website_data_manager_new", unsafe extern "C" fn(*const c_char, ...) -> Ptr;
    context_new: webkit = "webkit_web_context_new_with_website_data_manager", unsafe extern "C" fn(Ptr) -> Ptr;
    register_scheme: webkit = "webkit_web_context_register_uri_scheme", unsafe extern "C" fn(Ptr, *const c_char, Callback, Ptr, Option<Destroy>);
    security_manager: webkit = "webkit_web_context_get_security_manager", unsafe extern "C" fn(Ptr) -> Ptr;
    scheme_secure: webkit = "webkit_security_manager_register_uri_scheme_as_secure", unsafe extern "C" fn(Ptr, *const c_char);
    scheme_cors: webkit = "webkit_security_manager_register_uri_scheme_as_cors_enabled", unsafe extern "C" fn(Ptr, *const c_char);
    content_manager_new: webkit = "webkit_user_content_manager_new", unsafe extern "C" fn() -> Ptr;
    register_handler: webkit = "webkit_user_content_manager_register_script_message_handler", unsafe extern "C" fn(Ptr, *const c_char) -> c_int;
    script_unref: webkit = "webkit_user_script_unref", unsafe extern "C" fn(Ptr);
    add_script: webkit = "webkit_user_content_manager_add_script", unsafe extern "C" fn(Ptr, Ptr);
    user_script_new: webkit = "webkit_user_script_new", unsafe extern "C" fn(*const c_char, c_int, c_int, Ptr, Ptr) -> Ptr;
    view_type: webkit = "webkit_web_view_get_type", unsafe extern "C" fn() -> c_ulong;
    load_uri: webkit = "webkit_web_view_load_uri", unsafe extern "C" fn(Ptr, *const c_char);
    reload: webkit = "webkit_web_view_reload", unsafe extern "C" fn(Ptr);
    stop_loading: webkit = "webkit_web_view_stop_loading", unsafe extern "C" fn(Ptr);
    go_back: webkit = "webkit_web_view_go_back", unsafe extern "C" fn(Ptr);
    go_forward: webkit = "webkit_web_view_go_forward", unsafe extern "C" fn(Ptr);
    can_go_back: webkit = "webkit_web_view_can_go_back", unsafe extern "C" fn(Ptr) -> c_int;
    can_go_forward: webkit = "webkit_web_view_can_go_forward", unsafe extern "C" fn(Ptr) -> c_int;
    view_uri: webkit = "webkit_web_view_get_uri", unsafe extern "C" fn(Ptr) -> *const c_char;
    view_title: webkit = "webkit_web_view_get_title", unsafe extern "C" fn(Ptr) -> *const c_char;
    set_zoom: webkit = "webkit_web_view_set_zoom_level", unsafe extern "C" fn(Ptr, f64);
    set_background: webkit = "webkit_web_view_set_background_color", unsafe extern "C" fn(Ptr, *const Rgba);
    view_settings: webkit = "webkit_web_view_get_settings", unsafe extern "C" fn(Ptr) -> Ptr;
    get_user_agent: webkit = "webkit_settings_get_user_agent", unsafe extern "C" fn(Ptr) -> *const c_char;
    set_user_agent: webkit = "webkit_settings_set_user_agent", unsafe extern "C" fn(Ptr, *const c_char);
    set_developer_extras: webkit = "webkit_settings_set_enable_developer_extras", unsafe extern "C" fn(Ptr, c_int);
    inspector: webkit = "webkit_web_view_get_inspector", unsafe extern "C" fn(Ptr) -> Ptr;
    inspector_show: webkit = "webkit_web_inspector_show", unsafe extern "C" fn(Ptr);
    request_view: webkit = "webkit_uri_scheme_request_get_web_view", unsafe extern "C" fn(Ptr) -> Ptr;
    request_uri: webkit = "webkit_uri_scheme_request_get_uri", unsafe extern "C" fn(Ptr) -> *const c_char;
    request_finish: webkit = "webkit_uri_scheme_request_finish_with_response", unsafe extern "C" fn(Ptr, Ptr);
    response_new: webkit = "webkit_uri_scheme_response_new", unsafe extern "C" fn(Ptr, i64) -> Ptr;
    response_status: webkit = "webkit_uri_scheme_response_set_status", unsafe extern "C" fn(Ptr, c_uint, *const c_char);
    response_headers: webkit = "webkit_uri_scheme_response_set_http_headers", unsafe extern "C" fn(Ptr, Ptr);
    permission_deny: webkit = "webkit_permission_request_deny", unsafe extern "C" fn(Ptr);
    decision_ignore: webkit = "webkit_policy_decision_ignore", unsafe extern "C" fn(Ptr);
    decision_action: webkit = "webkit_navigation_policy_decision_get_navigation_action", unsafe extern "C" fn(Ptr) -> Ptr;
    action_request: webkit = "webkit_navigation_action_get_request", unsafe extern "C" fn(Ptr) -> Ptr;
    request_address: webkit = "webkit_uri_request_get_uri", unsafe extern "C" fn(Ptr) -> *const c_char;
    result_value: webkit = "webkit_javascript_result_get_js_value", unsafe extern "C" fn(Ptr) -> Ptr;
    value_string: jsc = "jsc_value_to_string", unsafe extern "C" fn(Ptr) -> *mut c_char;
    // The headers of an answer to the page, which are libsoup's.
    headers_new: soup = "soup_message_headers_new", unsafe extern "C" fn(c_int) -> Ptr;
    headers_append: soup = "soup_message_headers_append", unsafe extern "C" fn(Ptr, *const c_char, *const c_char);
}

/// The libraries, kept open for as long as the program runs: a function pointer taken from one
/// would dangle if it were closed.
struct Libraries {
    glib: Library,
    gobject: Library,
    gio: Library,
    gtk: Library,
    gdk: Library,
    cairo: Library,
    x11: Library,
    webkit: Library,
    jsc: Library,
    soup: Library,
}

impl Libraries {
    fn open() -> Result<Self, String> {
        Ok(Self {
            glib: open("libglib-2.0.so.0")?,
            gobject: open("libgobject-2.0.so.0")?,
            gio: open("libgio-2.0.so.0")?,
            gtk: open("libgtk-3.so.0")?,
            gdk: open("libgdk-3.so.0")?,
            cairo: open("libcairo.so.2")?,
            x11: open("libX11.so.6")?,
            webkit: open("libwebkit2gtk-4.1.so.0")?,
            jsc: open("libjavascriptcoregtk-4.1.so.0")?,
            soup: open("libsoup-3.0.so.0")?,
        })
    }
}

fn open(name: &str) -> Result<Library, String> {
    // SAFETY: opening a library runs its initializers, which those of GTK and WebKit may do
    // freely: they are the system's own libraries, and nothing else is going on in them yet.
    unsafe { Library::new(name) }.map_err(|err| format!("{name}: {err}"))
}

/// The function `name` (ending in a NUL) of `library`, as the type it is asked for.
fn look_up<T: Copy>(library: &Library, name: &str) -> Result<T, String> {
    // SAFETY: each use of this gives the signature the function has in its header; the library
    // stays open for the program's life (see `Libraries`).
    unsafe { library.get::<T>(name.as_bytes()) }
        .map(|symbol| *symbol)
        .map_err(|err| format!("{}: {err}", name.trim_end_matches('\0')))
}

/// Opens the libraries and finds every function, or says what is missing.
pub(super) fn load() -> Result<&'static Api, String> {
    // The libraries and the table live as long as the program does.
    let libraries = Box::leak(Box::new(Libraries::open()?));
    Ok(Box::leak(Box::new(Api::from(libraries)?)))
}
