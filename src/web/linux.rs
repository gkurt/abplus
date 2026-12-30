//! Web pages with WebKitGTK, which `linux.c` talks to. That is a library inside the program, loaded with the first page, so that AB+ starts
//! where WebKitGTK is missing.
//!
//! The page is a window of X11, which is XWayland's under Wayland, in the window of a `NativeView`. Nothing of Rune's shows over it, so a
//! picture of the page takes its place while a menu or a dialog is open. Its keys come through `keys`.

use std::cell::Cell;
use std::env;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::fs::File;
use std::io::Write as _;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
use std::path::Path;
use std::ptr;
use std::sync::OnceLock;
#[cfg(not(test))]
use std::thread;

use rune::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use rune::{El, Key, KeyEvent, Mods, NativeView, Pixels, Waker};

pub use super::still::beneath;
use super::{Now, RawPart, serve, still};
#[cfg(not(test))]
use crate::system::open_address;
use crate::system::{given, os_text};

/// Whether these files show here. `viewer::missing` takes the viewer out of the list otherwise.
pub const WORKS: bool = true;

const LIBRARY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/web.so"));
const MISSING: &str = "Pages need WebKitGTK, which isn't installed. The package is libwebkit2gtk-4.1-0 on Debian and Ubuntu, webkit2gtk4.1 on Fedora \
                       and webkit2gtk-4.1 on Arch";
const NO_X11: &str = "Pages need X11, or XWayland where the desktop runs on Wayland, and neither was found";

type Wake = extern "C" fn(*mut c_void);
pub type Told = extern "C" fn(*mut c_void, *const c_char, *const u8, usize) -> bool;

#[repr(C)]
struct App {
    browse: extern "C" fn(*const c_char),
    file: extern "C" fn(*const c_char, *const c_char, *mut c_char, usize) -> c_int,
}

#[repr(C)]
#[derive(Default)]
struct WebKey {
    keyval: u32,
    mods: u32,
}

unsafe extern "C" {
    fn memfd_create(name: *const c_char, flags: u32) -> c_int;
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn free(what: *mut c_void);
}

/// The functions of `linux.c`, looked up once.
macro_rules! library {
    ($($name:ident($($arg:ident: $of:ty),*) $(-> $gives:ty)?;)*) => {
        struct Library { $($name: unsafe extern "C" fn($($of),*) $(-> $gives)?),* }

        impl Library {
            /// `None` when a function is missing.
            unsafe fn of(library: *mut c_void) -> Option<Library> {
                // SAFETY: the types are those in `linux.c`, which was built together with this.
                unsafe { Some(Library { $($name: {
                    let found = dlsym(library, concat!(stringify!($name), "\0").as_ptr().cast());
                    if found.is_null() { return None }
                    std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($of),*) $(-> $gives)?>(found)
                }),* }) }
            }
        }
    };
}

library! {
    web_app(app: *const App);
    web_start(wake: Wake, context: *mut c_void) -> bool;
    web_pump() -> bool;
    web_new(file: *const c_char, parts: *const RawPart, count: usize, wake: Wake, context: *mut c_void) -> *mut c_void;
    web_attach(web: *mut c_void, holder: usize);
    web_help(web: *mut c_void, script: *const c_char, zooms: bool);
    web_run(web: *mut c_void, script: *const c_char);
    web_load(web: *mut c_void, scripts: bool, remote: bool);
    web_command(web: *mut c_void, key: c_char);
    web_back(web: *mut c_void);
    web_find(web: *mut c_void, text: *const c_char, backwards: bool);
    web_scale(scale: f64);
    web_shown(web: *mut c_void, on: bool);
    web_state(web: *mut c_void, out: *mut Now);
    web_key(out: *mut WebKey) -> bool;
    web_release();
    web_shot(web: *mut c_void, width: *mut c_int, height: *mut c_int) -> *mut u8;
    web_tabbed(web: *mut c_void) -> c_int;
    web_close(web: *mut c_void);
    web_print(
        file: *const c_char, parts: *const RawPart, count: usize, css: *const c_char, width: f64, height: f64, edges: *const f64, slides: bool,
        out: *const c_char
    ) -> *mut c_char;
    draw_new(parts: *const c_void, count: usize, told: Told, context: *mut c_void) -> *mut c_void;
    draw_focus(web: *mut c_void);
}

fn library() -> Result<&'static Library, &'static str> {
    static LOADED: OnceLock<Result<Library, String>> = OnceLock::new();
    LOADED.get_or_init(load).as_ref().map_err(|why| &**why)
}

/// Loads the library from memory, where it has no name that another program could take.
fn load() -> Result<Library, String> {
    const CLOSE_ON_EXEC: u32 = 1;
    const NOW: c_int = 2;
    let other = |why: &str| format!("Pages can't be shown: {why}");
    // SAFETY: the names end with a zero, and the file is ours. Its functions stay for as long as the program runs.
    unsafe {
        let file = memfd_create(c"abplus-web".as_ptr(), CLOSE_ON_EXEC);
        if file < 0 {
            return Err(other(&std::io::Error::last_os_error().to_string()));
        }
        let mut file = File::from_raw_fd(file);
        file.write_all(LIBRARY).map_err(|e| other(&e.to_string()))?;
        let name = format!("/proc/self/fd/{}\0", file.as_raw_fd());
        let library = dlopen(name.as_ptr().cast(), NOW);
        if library.is_null() {
            let why = CStr::from_ptr(dlerror()).to_string_lossy();
            return Err(if why.contains("No such file") { MISSING.into() } else { other(&why) });
        }
        let library = Library::of(library).ok_or_else(|| other("its library is damaged"))?;
        (library.web_app)(&App { browse, file: beside });
        Ok(library)
    }
}

/// Opens a link of a page. The program that does it may stay for as long as the browser.
extern "C" fn browse(address: *const c_char) {
    // SAFETY: it ends with a zero.
    let address = unsafe { os_text(CStr::from_ptr(address)) }.to_owned();
    #[cfg(test)]
    panic!("a page opened {} by itself", address.display());
    #[cfg(not(test))]
    thread::spawn(move || open_address(address));
}

extern "C" fn beside(folder: *const c_char, asked: *const c_char, mime: *mut c_char, room: usize) -> c_int {
    // SAFETY: the names end with a zero, and `mime` has `room` for its type.
    unsafe {
        let folder = Path::new(os_text(CStr::from_ptr(folder)));
        let found = if asked.is_null() { serve::open(folder) } else { serve::beside(folder, Path::new(os_text(CStr::from_ptr(asked)))) };
        let Some((file, kind)) = found.filter(|(_, kind)| kind.len() < room) else { return -1 };
        ptr::copy_nonoverlapping(kind.as_ptr(), mime.cast(), kind.len());
        *mime.add(kind.len()) = 0;
        file.into_raw_fd()
    }
}

/// What makes GTK's events run in the app's loop.
static WAKER: OnceLock<Waker> = OnceLock::new();

thread_local! {
    /// GTK runs, on this thread.
    static STARTED: Cell<Option<Result<&'static Library, &'static str>>> = const { Cell::new(None) };
    static SCALE: Cell<f32> = const { Cell::new(1.0) };
}

/// A waker that runs `pump` and draws nothing unless something has changed.
pub fn wake_with(waker: Waker) {
    let _ = WAKER.set(waker);
}

fn start() -> Result<&'static Library, &'static str> {
    extern "C" fn wake(_: *mut c_void) {
        if let Some(waker) = WAKER.get() {
            waker();
        }
    }
    if let Some(done) = STARTED.get() {
        return done;
    }
    // SAFETY: GTK starts once, on the window's thread.
    let done = if env::var_os("DISPLAY").is_none() {
        Err(NO_X11)
    } else {
        library().and_then(|l| if unsafe { (l.web_start)(wake, ptr::null_mut()) } { Ok(l) } else { Err(NO_X11) })
    };
    STARTED.set(Some(done));
    if let Ok(l) = done {
        // SAFETY: GTK has started.
        unsafe { (l.web_scale)(f64::from(SCALE.get())) };
    }
    done
}

fn started() -> Option<&'static Library> {
    STARTED.get()?.ok()
}

/// Before anything else in `main`, while there is one thread.
pub fn prepare() {
    // SAFETY: no other thread runs yet.
    unsafe {
        // The page's window can only go into one of X11.
        if env::var_os("DISPLAY").is_some_and(|d| !d.is_empty()) {
            env::set_var("RUNE_UNIX_BACKEND", "x11");
        }
        // WebKit would run without its sandbox.
        env::remove_var("WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS");
        env::remove_var("WEBKIT_FORCE_SANDBOX");
    }
}

/// Lets GTK and WebKit do what is due. Before the pages are asked for their state.
/// Says whether `keys` has new ones.
pub fn pump() -> bool {
    // SAFETY: this is the thread that GTK started on.
    started().is_some_and(|l| unsafe { (l.web_pump)() })
}

/// The window's scale. GTK has one for the whole app.
pub fn scale(scale: f32) {
    if SCALE.replace(scale) == scale {
        return;
    }
    if let Some(l) = started() {
        // SAFETY: as in `pump`.
        unsafe { (l.web_scale)(f64::from(scale)) };
    }
}

/// `None` where there is no window system at all, as in tests. A page that can't be shown is null, and `web_state` says why.
fn opened<T>(open: impl FnOnce(&Library) -> *mut T) -> Option<*mut T> {
    if cfg!(test) || (env::var_os("DISPLAY").is_none() && env::var_os("WAYLAND_DISPLAY").is_none()) {
        return None;
    }
    Some(start().map_or(ptr::null_mut(), open))
}

/// The slot has no window before its first frame, so `attach` puts the page there.
pub unsafe fn open(
    _: &NativeView,
    file: *const c_char,
    parts: *const RawPart,
    count: usize,
    wake: Wake,
    context: *mut c_void,
) -> Option<*mut c_void> {
    // SAFETY: the caller's.
    opened(|l| unsafe { (l.web_new)(file, parts, count, wake, context) })
}

pub unsafe fn open_editor(parts: *const c_void, count: usize, told: Told, context: *mut c_void) -> Option<*mut c_void> {
    // SAFETY: the caller's.
    opened(|l| unsafe { (l.draw_new)(parts, count, told, context) })
}

/// Why there is no page behind a null.
pub fn trouble() -> &'static str {
    start().err().unwrap_or("The page can't be shown")
}

/// Puts the page into its slot, and tells Rune when Tab has left it. In every poll.
pub unsafe fn attach(web: *mut c_void, slot: &NativeView) {
    let Some(l) = started().filter(|_| !web.is_null()) else { return };
    let holder = match slot.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Xlib(h)) => h.window as usize,
        Ok(RawWindowHandle::Xcb(h)) => h.window.get() as usize,
        _ => 0,
    };
    // SAFETY: the page is alive.
    match unsafe {
        (l.web_attach)(web, holder);
        (l.web_tabbed)(web)
    } {
        0 => {}
        way => slot.tabbed_out(way < 0),
    }
}

/// The keys that were pressed in a page and that it had no use for.
pub fn keys() -> Vec<KeyEvent> {
    let Some(l) = started() else { return Vec::new() };
    let mut out = Vec::new();
    let mut key = WebKey::default();
    // SAFETY: as in `pump`.
    while unsafe { (l.web_key)(&mut key) } {
        out.extend(event(key.keyval, key.mods));
    }
    out
}

/// Takes the keyboard from the page that the last of `keys` came from.
pub fn release() {
    if let Some(l) = started() {
        // SAFETY: as in `pump`.
        unsafe { (l.web_release)() };
    }
}

/// A key of GTK's as Rune has it.
fn event(keyval: u32, mods: u32) -> Option<KeyEvent> {
    let (shift, ctrl, alt) = (mods & 1 != 0, mods & 4 != 0, mods & 8 != 0);
    let key = match keyval {
        0xff0d | 0xff8d => Key::Enter,
        0xff08 => Key::Backspace,
        0xffff | 0xff9f => Key::Delete,
        0xff51 | 0xff96 => Key::Left,
        0xff52 | 0xff97 => Key::Up,
        0xff53 | 0xff98 => Key::Right,
        0xff54 | 0xff99 => Key::Down,
        0xff50 | 0xff95 => Key::Home,
        0xff57 | 0xff9c => Key::End,
        0xff55 | 0xff9a => Key::PageUp,
        0xff56 | 0xff9b => Key::PageDown,
        0xff1b => Key::Escape,
        0xff09 | 0xfe20 => Key::Tab,
        0xffbe..=0xffd5 => Key::Function((keyval - 0xffbd) as u8),
        // Those of the block with the numbers.
        0xffaa..=0xffb9 => return event(keyval - 0xff80, mods),
        _ => {
            let c = char::from_u32(match keyval {
                0x0100_0000.. => keyval - 0x0100_0000,
                0x20..=0xff => keyval,
                _ => return None,
            })?;
            if ctrl && c != ' ' { Key::Command(c.to_ascii_lowercase()) } else { Key::Text(c.into()) }
        }
    };
    Some(KeyEvent { key, mods: Mods { shift, cmd: ctrl, alt, ctrl, logo: false } })
}

/// The element that a page goes into, with what stands in for the page.
pub unsafe fn behind(place: El, web: *mut c_void) -> El {
    // SAFETY: the page is alive.
    still::behind(place, web, || unsafe { shot(web) })
}

/// The page as it looks now.
unsafe fn shot(web: *mut c_void) -> Option<Pixels> {
    let (mut w, mut h) = (0, 0);
    // SAFETY: the page is alive, and the picture is ours to free.
    unsafe {
        let raw = (started()?.web_shot)(web, &mut w, &mut h);
        if raw.is_null() {
            return None;
        }
        let rgba = std::slice::from_raw_parts(raw, w as usize * h as usize * 4).to_vec();
        free(raw.cast());
        Some(Pixels::from_rgba(w as u32, h as u32, rgba))
    }
}

/// A window of X11 has nothing behind it that could show through.
pub unsafe fn see_through(_: *mut c_void) -> bool {
    false
}

/// Functions of `linux.c` that take a page, which can be null.
macro_rules! forward {
    ($($name:ident($($arg:ident: $of:ty),*);)*) => { $(
        pub unsafe fn $name(web: *mut c_void $(, $arg: $of)*) {
            if let Some(l) = started().filter(|_| !web.is_null()) {
                // SAFETY: the caller's.
                unsafe { (l.$name)(web $(, $arg)*) }
            }
        }
    )* };
}

forward! {
    web_help(script: *const c_char, zooms: bool);
    web_run(script: *const c_char);
    web_load(scripts: bool, remote: bool);
    web_command(key: c_char);
    web_back();
    web_find(text: *const c_char, backwards: bool);
    web_shown(on: bool);
    draw_focus();
}

pub unsafe fn web_state(web: *mut c_void, out: *mut Now) {
    // SAFETY: the caller's.
    unsafe {
        match started() {
            Some(l) if !web.is_null() => (l.web_state)(web, out),
            _ => {
                (*out).loading = false;
                super::put(&mut (*out).error, trouble());
            }
        }
    }
}

pub unsafe fn web_close(web: *mut c_void) {
    still::forget(web);
    if let Some(l) = started().filter(|_| !web.is_null()) {
        // SAFETY: the caller's.
        unsafe { (l.web_close)(web) }
    }
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn web_print(
    file: *const c_char,
    parts: *const RawPart,
    count: usize,
    css: *const c_char,
    width: f64,
    height: f64,
    edges: *const f64,
    slides: bool,
    out: *const c_char,
) -> *mut c_char {
    match library() {
        // SAFETY: the caller's.
        Ok(l) => unsafe { (l.web_print)(file, parts, count, css, width, height, edges, slides, out) },
        Err(why) => given(why),
    }
}

#[cfg(test)]
#[path = "linux_tests.rs"]
mod tests;
