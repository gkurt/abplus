//! Web pages with WebView2, which comes with Windows 11 and with Edge. Nobody has run this yet.
//!
//! What a page may do is the same as on macOS, by other means:
//!   - Every request comes to `serve`: the parts, or the files of the page's folder. There are no `file:` pages.
//!   - Requests to other sites are refused there, by the policy of the page, and by a proxy that nobody answers.
//!   - Scripts of a page are switched off. Ours run through `ExecuteScript`.
//!
//! A page that can't have one of these isn't shown.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::io::Read as _;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use std::{env, ptr, slice, thread};

use rune::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use rune::{El, Key, KeyEvent, Mods, NativeView, Pixels, Waker};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    AcceleratorKeyPressedEventHandler, CoreWebView2CustomSchemeRegistration, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler, DocumentTitleChangedEventHandler,
    DownloadStartingEventHandler, ExecuteScriptCompletedHandler, LaunchingExternalUriSchemeEventHandler, MoveFocusRequestedEventHandler,
    NavigationCompletedEventHandler, NavigationStartingEventHandler, NewWindowRequestedEventHandler, PermissionRequestedEventHandler,
    PrintToPdfCompletedHandler, ProcessFailedEventHandler, WebMessageReceivedEventHandler, WebResourceRequestedEventHandler, take_pwstr,
};
use windows::Win32::Foundation::{E_FAIL, HWND, RECT};
use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IPAPERSIZE};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
    GetDIBits, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, IStream};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetKeyState, SetFocus, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetClientRect, GetWindowRect, MSG, PM_REMOVE, PeekMessageW, TranslateMessage, WINDOW_EX_STYLE,
    WS_POPUP,
};
use windows::core::{BOOL, HSTRING, Interface, PWSTR, Result, w};

pub use super::still::beneath;
use super::{Now, RawPart, put, serve, still};
use crate::edit::picture::RawPart as EditorPart;
use crate::system::{given, open_address};

/// Whether these files show here. `viewer::missing` takes the viewer out of the list otherwise.
pub const WORKS: bool = true;

const SCHEME: &str = "abplus-part:";
const HOME: &str = "abplus-part://page/";
const EDITOR: &str = "abplus-edit:";
const EDITOR_HOME: &str = "abplus-edit://picture/";
/// The policy in `edit/picture.m`.
const EDITOR_POLICY: &str = "default-src 'none'; script-src abplus-edit: 'wasm-unsafe-eval'; style-src abplus-edit: 'unsafe-inline'; \
                             img-src abplus-edit: blob: data:; font-src abplus-edit:; connect-src abplus-edit: data:; form-action 'none'; base-uri 'none'";
const CLOSED: &str = "--proxy-server=socks5://127.0.0.1:1 --proxy-bypass-list=<-loopback> --host-resolver-rules=\"MAP * ~NOTFOUND\" \
                      --force-webrtc-ip-handling-policy=disable_non_proxied_udp --disable-quic";
const QUIET: &str = "--disable-background-networking --disable-component-update --disable-domain-reliability --no-pings \
                     --disable-features=msSmartScreenProtection,WebTransport,Prerender2,SpeculationRulesPrefetchProxy";
/// The helpers were written for WebKit.
const BRIDGE: &str = "window.webkit = { messageHandlers: { ab: { postMessage: (m) => chrome.webview.postMessage(m) } } };";
/// The most of one file that a page gets.
const MOST: u64 = 512 << 20;

type Wake = extern "C" fn(*mut c_void);
pub type Told = extern "C" fn(*mut c_void, *const c_char, *const u8, usize) -> bool;

struct Held {
    mime: String,
    bytes: Vec<u8>,
}

/// The web view, once Windows has made it.
struct Shown {
    environment: ICoreWebView2Environment,
    controller: ICoreWebView2Controller,
    view: ICoreWebView2,
}

/// A page. What other systems call `web` points to an `Rc` of it.
struct Web {
    parent: HWND,
    /// The page on disk. Without it, the page is made of `parts`.
    file: Option<PathBuf>,
    start: String,
    parts: HashMap<String, Held>,
    shown: RefCell<Option<Shown>>,
    helper: RefCell<Option<String>>,
    helper_zooms: Cell<bool>,
    /// What to run once the page is there.
    due: RefCell<Vec<String>>,
    scripts: Cell<bool>,
    remote: Cell<bool>,
    /// Counts the loads, so that a web view that was asked for before the last one is thrown away.
    turn: Cell<u32>,
    zoom: Cell<f64>,
    loading: Cell<bool>,
    found: Cell<i32>,
    title: RefCell<String>,
    error: RefCell<String>,
    told: Cell<[i32; 3]>,
    hidden: Cell<bool>,
    size: Cell<(i32, i32)>,
    tabbed: Cell<i32>,
    editor: Option<Told>,
    wake: Cell<Option<Wake>>,
    context: *mut c_void,
}

static WAKER: OnceLock<Waker> = OnceLock::new();

thread_local! {
    static KEYS: RefCell<Vec<KeyEvent>> = const { RefCell::new(Vec::new()) };
}

pub fn prepare() {}

/// The app's waker, which outlives every page.
pub fn wake_with(waker: Waker) {
    let _ = WAKER.set(waker);
}

/// The app's own loop runs what WebView2 has to do.
/// Says whether `keys` has any.
pub fn pump() -> bool {
    KEYS.with_borrow(|all| !all.is_empty())
}

/// WebView2 follows the scale of its screen.
pub fn scale(_: f32) {}

/// The keys that were pressed in a page and belong to the app.
pub fn keys() -> Vec<KeyEvent> {
    KEYS.take()
}

/// Takes the keyboard from the page.
pub fn release() {
    // SAFETY: the active window is this thread's own, or none.
    _ = unsafe { SetFocus(Some(GetActiveWindow())) };
}

/// A page is a window here, with nothing behind it that could show through.
pub unsafe fn see_through(_: *mut c_void) -> bool {
    false
}

/// The page behind a pointer that `keep` made.
unsafe fn web<'a>(raw: *mut c_void) -> &'a Rc<Web> {
    // SAFETY: the callers use it only until `web_close`.
    unsafe { &*raw.cast::<Rc<Web>>() }
}

fn keep(web: Rc<Web>) -> *mut c_void {
    Box::into_raw(Box::new(web)).cast()
}

unsafe fn text(from: *const c_char) -> String {
    // SAFETY: it ends with a zero.
    unsafe { CStr::from_ptr(from) }.to_string_lossy().into_owned()
}

/// A text that a function of WebView2 gives.
fn got(ask: impl FnOnce(*mut PWSTR) -> Result<()>) -> String {
    let mut out = PWSTR::null();
    match ask(&mut out) {
        Ok(()) => take_pwstr(out),
        Err(_) => String::new(),
    }
}

/// What a part is known by: an address can be written in more ways than one.
fn known(url: &str) -> String {
    crate::links::decoded(url.split('#').next().unwrap_or_default())
}

impl Web {
    unsafe fn new(parent: HWND, file: *const c_char, parts: *const RawPart, count: usize) -> Web {
        // SAFETY: the caller's.
        let (file, parts) = unsafe {
            let file = (!file.is_null()).then(|| PathBuf::from(text(file)));
            let parts = if count == 0 { &[] } else { slice::from_raw_parts(parts, count) };
            let held = |p: &RawPart| (text(p.url), Held { mime: text(p.mime), bytes: slice::from_raw_parts(p.bytes, p.length).to_vec() });
            (file, parts.iter().map(held).collect::<Vec<_>>())
        };
        let start = match &file {
            Some(f) => serve::address(HOME, &f.file_name().unwrap_or_default().to_string_lossy()),
            None => parts.first().map(|(url, _)| url.clone()).unwrap_or_default(),
        };
        Web::blank(parent, file, start, parts.into_iter().map(|(url, held)| (known(&url), held)).collect())
    }

    fn blank(parent: HWND, file: Option<PathBuf>, start: String, parts: HashMap<String, Held>) -> Web {
        Web {
            parent,
            file,
            start,
            parts,
            shown: RefCell::new(None),
            helper: RefCell::new(None),
            helper_zooms: Cell::new(false),
            due: RefCell::default(),
            scripts: Cell::new(false),
            remote: Cell::new(false),
            turn: Cell::new(0),
            zoom: Cell::new(1.0),
            loading: Cell::new(true),
            found: Cell::new(0),
            title: RefCell::default(),
            error: RefCell::default(),
            told: Cell::new([0; 3]),
            hidden: Cell::new(false),
            size: Cell::new((0, 0)),
            tabbed: Cell::new(0),
            editor: None,
            wake: Cell::new(None),
            context: ptr::null_mut(),
        }
    }

    fn changed(&self) {
        match (self.wake.get(), WAKER.get()) {
            (Some(wake), _) => wake(self.context),
            // The editor.
            (None, Some(waker)) => waker(),
            (None, None) => {}
        }
    }

    fn failed(&self, why: &str) {
        self.loading.set(false);
        why.clone_into(&mut self.error.borrow_mut());
        if let Some(told) = self.editor.filter(|_| !self.context.is_null()) {
            told(self.context, c"error".as_ptr(), why.as_ptr(), why.len());
        }
        self.changed();
    }

    fn is_ours(&self, url: &str) -> bool {
        url.starts_with("about:")
            || url.starts_with(if self.editor.is_some() {
                EDITOR_HOME
            } else if self.file.is_some() {
                HOME
            } else {
                SCHEME
            })
    }

    fn run(&self, script: &str) {
        match &*self.shown.borrow() {
            Some(s) if !self.loading.get() || self.editor.is_some() => _ = unsafe { s.view.ExecuteScript(&HSTRING::from(script), None) },
            // A page that isn't there yet hears of it when it is.
            _ => self.due.borrow_mut().push(script.to_owned()),
        }
    }

    fn zoomed(&self) {
        if self.helper_zooms.get() {
            self.run(&format!("ab.zoom({})", self.zoom.get()));
        } else if let Some(s) = &*self.shown.borrow() {
            _ = unsafe { s.controller.SetZoomFactor(self.zoom.get()) };
        }
    }

    /// Answers a request of the page.
    fn answer(&self, args: &ICoreWebView2WebResourceRequestedEventArgs, environment: &ICoreWebView2Environment) -> Result<()> {
        // SAFETY: the objects are alive, and the functions fill in what they are given.
        unsafe {
            let request = args.Request()?;
            let url = got(|out| request.Uri(out));
            let (status, mime, bytes, headers) = if self.editor.is_some() {
                self.for_editor(&url, &request)
            } else if url.starts_with(SCHEME) {
                self.for_page(&url)
            } else if self.remote.get() && ["http://", "https://"].iter().any(|s| url.starts_with(s)) {
                return Ok(());
            } else {
                (403, "text/plain".into(), Vec::new(), String::new())
            };
            let stream = SHCreateMemStream(Some(&bytes));
            let headers = HSTRING::from(format!("Content-Type: {mime}\r\nCache-Control: no-store\r\n{headers}"));
            let response = environment.CreateWebResourceResponse(stream.as_ref(), status, w!(""), &headers)?;
            args.SetResponse(&response)
        }
    }

    fn for_page(&self, url: &str) -> (i32, String, Vec<u8>, String) {
        let mut policy = String::new();
        if !self.scripts.get() {
            policy += "script-src 'none'; ";
        }
        if !self.remote.get() {
            policy += "default-src abplus-part: data: blob: 'unsafe-inline' 'unsafe-eval' 'wasm-unsafe-eval'; ";
        }
        let Some(file) = &self.file else {
            let headers = format!("Content-Security-Policy: {policy}\r\nAccess-Control-Allow-Origin: *");
            return match self.parts.get(&known(url)) {
                Some(p) => (200, p.mime.clone(), p.bytes.clone(), headers),
                None => (404, "text/plain".into(), Vec::new(), headers),
            };
        };
        // Each file is a site of its own. Otherwise a page with scripts could read the other files of its folder.
        policy += "sandbox allow-scripts allow-forms allow-popups allow-modals allow-top-navigation-by-user-activation";
        let found = serve::path_of(url, HOME).and_then(|path| {
            if file.file_name().is_some_and(|n| n.to_string_lossy() == path) {
                serve::open(file)
            } else {
                serve::beside(file.parent()?, path.as_ref())
            }
        });
        let mut bytes = Vec::new();
        match found {
            Some((file, mime)) if (&file).take(MOST).read_to_end(&mut bytes).is_ok() => {
                let fonts = if mime.starts_with("font/") { "\r\nAccess-Control-Allow-Origin: *" } else { "" };
                (200, mime.into(), bytes, format!("Content-Security-Policy: {policy}{fonts}"))
            }
            _ => (404, "text/plain".into(), Vec::new(), format!("Content-Security-Policy: {policy}")),
        }
    }

    fn for_editor(&self, url: &str, request: &ICoreWebView2WebResourceRequest) -> (i32, String, Vec<u8>, String) {
        let headers = format!("Content-Security-Policy: {EDITOR_POLICY}\r\nAccess-Control-Allow-Origin: *");
        let path = serve::path_of(url, EDITOR_HOME).unwrap_or_default();
        // SAFETY: the request is alive for as long as its event.
        let (method, body) = unsafe { (got(|out| request.Method(out)), request.Content()) };
        if let (Some(what), Some(told), "POST") = (path.strip_prefix("app/"), self.editor, &*method) {
            let body = body.map(|b| all_of(&b)).unwrap_or_default();
            let what = std::ffi::CString::new(what).unwrap_or_default();
            let good = !self.context.is_null() && told(self.context, what.as_ptr(), body.as_ptr(), body.len());
            return (if good { 200 } else { 400 }, "text/plain".into(), Vec::new(), headers);
        }
        match self.parts.get(&format!("/{path}")) {
            Some(p) => (200, p.mime.clone(), p.bytes.clone(), headers),
            None => (400, "text/plain".into(), Vec::new(), headers),
        }
    }

    /// Whether the page may go to `url`. A link to anywhere else goes to the browser, when the person has clicked it.
    fn goes(&self, url: &str, clicked: bool) -> bool {
        let saved = self.file.is_some() || self.editor.is_some() || url.starts_with("about:") || self.parts.contains_key(&known(url));
        if self.is_ours(url) && saved {
            return true;
        }
        let outside = url.strip_prefix(SCHEME).map_or_else(|| url.to_owned(), |rest| format!("https:{rest}"));
        if clicked && self.editor.is_none() && ["http://", "https://", "mailto:"].iter().any(|s| outside.starts_with(s)) {
            thread::spawn(move || open_address(outside));
        }
        false
    }

    /// Fits the web view into its slot.
    fn fit(&self) {
        let Some(s) = &*self.shown.borrow() else { return };
        let mut room = RECT::default();
        // SAFETY: the slot is there for as long as the page.
        unsafe {
            if GetClientRect(self.parent, &mut room).is_ok() && self.size.replace((room.right, room.bottom)) != (room.right, room.bottom) {
                _ = s.controller.SetBounds(room);
            }
        }
    }
}

/// What a request carries.
fn all_of(stream: &IStream) -> Vec<u8> {
    let mut all = Vec::new();
    let mut block = vec![0u8; 1 << 20];
    loop {
        let mut got = 0;
        // SAFETY: the block has the size that is passed.
        let done = unsafe { stream.Read(block.as_mut_ptr().cast(), block.len() as u32, Some(&mut got)) };
        if done.is_err() || got == 0 || all.len() as u64 > MOST {
            return all;
        }
        all.extend_from_slice(&block[..got as usize]);
    }
}

/// Makes a web view for the page and loads it. Everything that limits the page is set before, and any of it that fails ends in a message.
fn load(web: &Rc<Web>) {
    let turn = web.turn.get() + 1;
    web.turn.set(turn);
    web.loading.set(true);
    web.error.borrow_mut().clear();
    // The proxy belongs to the environment, so other permissions need another one.
    if let Some(old) = web.shown.take() {
        _ = unsafe { old.controller.Close() };
    }
    web.size.set((0, 0));
    let weak = Rc::downgrade(web);
    let failed = {
        let weak = weak.clone();
        move |e: windows::core::Error| {
            if let Some(web) = weak.upgrade().filter(|w| w.turn.get() == turn) {
                web.failed(&format!("The page isn't shown, because WebView2 can't be used as safely as it has to be: {}", e.message()));
            }
        }
    };
    let begin = || -> Result<()> {
        let options = CoreWebView2EnvironmentOptions::default();
        let schemes = [SCHEME, EDITOR].map(|name| {
            let scheme = CoreWebView2CustomSchemeRegistration::new(name.trim_end_matches(':').into());
            // SAFETY: nothing else has it yet.
            unsafe {
                scheme.set_has_authority_component(true);
                scheme.set_allowed_origins(vec!["*".into()]);
            }
            Some(ICoreWebView2CustomSchemeRegistration::from(scheme))
        });
        // SAFETY: as above.
        unsafe {
            options.set_scheme_registrations(schemes.into());
            options.set_additional_browser_arguments(if web.remote.get() { QUIET.into() } else { format!("{CLOSED} {QUIET}") });
        }
        let options = ICoreWebView2EnvironmentOptions::from(options);
        // A private page writes nothing there, but the browser wants a folder, and one for each set of arguments.
        let folder = env::var_os("LOCALAPPDATA").map_or_else(env::temp_dir, PathBuf::from).join("AB+").join(if web.remote.get() {
            "web"
        } else {
            "web-closed"
        });
        let made = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new({
            let (weak, failed) = (weak.clone(), failed.clone());
            move |done, environment| {
                let Some(web) = weak.upgrade().filter(|w| w.turn.get() == turn) else { return Ok(()) };
                if let Err(e) = done.and_then(|()| control(&web, turn, environment.ok_or(E_FAIL)?)) {
                    failed(e);
                }
                Ok(())
            }
        }));
        // SAFETY: the texts outlive the call.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            CreateCoreWebView2EnvironmentWithOptions(None, &HSTRING::from(folder.as_path()), &options, &made)
        }
    };
    if let Err(e) = begin() {
        const NOT_FOUND: i32 = 0x8007_0002_u32.cast_signed();
        if e.code().0 == NOT_FOUND {
            web.failed("Pages need Microsoft's WebView2 Runtime, which isn't installed. It comes with Edge, and from microsoft.com");
        } else {
            failed(e);
        }
    }
}

/// Asks for a private web view in the page's slot.
fn control(web: &Rc<Web>, turn: u32, environment: ICoreWebView2Environment) -> Result<()> {
    let weak = Rc::downgrade(web);
    // SAFETY: the environment is alive, and so is the slot.
    unsafe {
        let ten: ICoreWebView2Environment10 = environment.cast()?;
        let options = ten.CreateCoreWebView2ControllerOptions()?;
        options.SetIsInPrivateModeEnabled(true)?;
        let made = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |done, controller| {
            let Some(controller) = controller else {
                if let (Some(web), Err(e)) = (weak.upgrade(), done) {
                    web.failed(&format!("The page can't be shown: {}", e.message()));
                }
                return Ok(());
            };
            let Some(web) = weak.upgrade().filter(|w| w.turn.get() == turn) else { return controller.Close() };
            if let Err(e) = set_up(&web, &environment, &controller) {
                _ = controller.Close();
                web.failed(&format!("The page isn't shown, because its access to other files and sites can't be limited: {}", e.message()));
            }
            Ok(())
        }));
        ten.CreateCoreWebView2ControllerWithOptions(web.parent, &options, &made)
    }
}

/// Limits what the page may do, and loads it.
fn set_up(web: &Rc<Web>, environment: &ICoreWebView2Environment, controller: &ICoreWebView2Controller) -> Result<()> {
    let mut token = 0;
    let own = web.editor.is_some();
    // Runs `f` on the page while it is there.
    macro_rules! with {
        ($web:ident, $body:expr) => {{
            let weak = Rc::downgrade(web);
            Box::new(move |_, args| {
                let (Some($web), Some(args)) = (weak.upgrade(), args) else { return Ok(()) };
                #[allow(clippy::redundant_closure_call)]
                ($body)(args)
            })
        }};
    }
    // SAFETY: all objects are alive, and the handlers hold what they need.
    unsafe {
        let view = controller.CoreWebView2()?;
        let settings = view.Settings()?;
        settings.SetIsScriptEnabled(own || web.scripts.get())?;
        settings.SetIsWebMessageEnabled(web.helper.borrow().is_some())?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        settings.SetIsStatusBarEnabled(false)?;
        settings.SetIsZoomControlEnabled(false)?;
        settings.SetIsBuiltInErrorPageEnabled(false)?;
        settings.cast::<ICoreWebView2Settings3>()?.SetAreBrowserAcceleratorKeysEnabled(false)?;
        let forms: ICoreWebView2Settings4 = settings.cast()?;
        forms.SetIsPasswordAutosaveEnabled(false)?;
        forms.SetIsGeneralAutofillEnabled(false)?;

        let from = environment.clone();
        let answer = with!(web, |args: ICoreWebView2WebResourceRequestedEventArgs| web.answer(&args, &from));
        view.add_WebResourceRequested(&WebResourceRequestedEventHandler::create(answer), &mut token)?;
        view.cast::<ICoreWebView2_22>()?.AddWebResourceRequestedFilterWithRequestSourceKinds(
            w!("*"),
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
            COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
        )?;
        let start = with!(web, |args: ICoreWebView2NavigationStartingEventArgs| {
            let url = got(|out| args.Uri(out));
            let mut clicked = BOOL(0);
            args.IsUserInitiated(&mut clicked)?;
            if web.goes(&url, clicked.as_bool()) {
                web.loading.set(true);
                web.changed();
                return Ok(());
            }
            args.SetCancel(true)
        });
        view.add_NavigationStarting(&NavigationStartingEventHandler::create(start), &mut token)?;
        let frame = with!(web, |args: ICoreWebView2NavigationStartingEventArgs| {
            let url = got(|out| args.Uri(out));
            let others: &[&str] = if web.remote.get() { &["data:", "blob:", "http://", "https://"] } else { &["data:", "blob:"] };
            if web.is_ours(&url) || others.iter().any(|s| url.starts_with(s)) { Ok(()) } else { args.SetCancel(true) }
        });
        view.add_FrameNavigationStarting(&NavigationStartingEventHandler::create(frame), &mut token)?;
        let window = with!(web, |args: ICoreWebView2NewWindowRequestedEventArgs| {
            args.SetHandled(true)?;
            let url = got(|out| args.Uri(out));
            let mut clicked = BOOL(0);
            args.IsUserInitiated(&mut clicked)?;
            // A link that wants a new window gets this one.
            match &*web.shown.borrow() {
                Some(s) if web.goes(&url, clicked.as_bool()) && !own => s.view.Navigate(&HSTRING::from(url)),
                _ => Ok(()),
            }
        });
        view.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(window), &mut token)?;
        let refuse =
            |_, args: Option<ICoreWebView2PermissionRequestedEventArgs>| args.map_or(Ok(()), |a| a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY));
        view.add_PermissionRequested(&PermissionRequestedEventHandler::create(Box::new(refuse)), &mut token)?;
        let refuse = |_, args: Option<ICoreWebView2DownloadStartingEventArgs>| args.map_or(Ok(()), |a| a.SetCancel(true));
        view.cast::<ICoreWebView2_4>()?.add_DownloadStarting(&DownloadStartingEventHandler::create(Box::new(refuse)), &mut token)?;
        let refuse = |_, args: Option<ICoreWebView2LaunchingExternalUriSchemeEventArgs>| args.map_or(Ok(()), |a| a.SetCancel(true));
        view.cast::<ICoreWebView2_18>()?
            .add_LaunchingExternalUriScheme(&LaunchingExternalUriSchemeEventHandler::create(Box::new(refuse)), &mut token)?;

        let done = with!(web, |args: ICoreWebView2NavigationCompletedEventArgs| {
            let mut good = BOOL(0);
            args.IsSuccess(&mut good)?;
            let mut why = COREWEBVIEW2_WEB_ERROR_STATUS::default();
            args.WebErrorStatus(&mut why)?;
            if !good.as_bool() && why != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                web.failed("This page isn't there, or is outside the folder of the first one");
                return Ok(());
            }
            web.loading.set(false);
            if let Some(helper) = &*web.helper.borrow() {
                web.run(BRIDGE);
                web.run(helper);
            }
            for script in web.due.take() {
                web.run(&script);
            }
            web.changed();
            Ok(())
        });
        view.add_NavigationCompleted(&NavigationCompletedEventHandler::create(done), &mut token)?;
        let weak = Rc::downgrade(web);
        let title = move |view: Option<ICoreWebView2>, _| {
            if let (Some(web), Some(view)) = (weak.upgrade(), view) {
                *web.title.borrow_mut() = got(|out| view.DocumentTitle(out));
                web.changed();
            }
            Ok(())
        };
        view.add_DocumentTitleChanged(&DocumentTitleChangedEventHandler::create(Box::new(title)), &mut token)?;
        let message = with!(web, |args: ICoreWebView2WebMessageReceivedEventArgs| {
            let said = got(|out| args.WebMessageAsJson(out));
            let numbers: Vec<i32> = said.trim_matches(['[', ']']).split(',').filter_map(|n| n.trim().parse().ok()).collect();
            if let Ok(told) = <[i32; 3]>::try_from(numbers) {
                web.told.set(told);
                web.changed();
            }
            Ok(())
        });
        view.add_WebMessageReceived(&WebMessageReceivedEventHandler::create(message), &mut token)?;
        let dead = with!(web, |_: ICoreWebView2ProcessFailedEventArgs| {
            web.failed(if own {
                "The editor has stopped, and the edits that were not saved are lost. The picture may need more memory than there is"
            } else {
                "The page stopped working. Reload it."
            });
            Ok(())
        });
        view.add_ProcessFailed(&ProcessFailedEventHandler::create(dead), &mut token)?;
        let key = with!(web, |args: ICoreWebView2AcceleratorKeyPressedEventArgs| pressed(&web, &args));
        controller.add_AcceleratorKeyPressed(&AcceleratorKeyPressedEventHandler::create(key), &mut token)?;
        let tab = with!(web, |args: ICoreWebView2MoveFocusRequestedEventArgs| {
            let mut way = COREWEBVIEW2_MOVE_FOCUS_REASON::default();
            args.Reason(&mut way)?;
            web.tabbed.set(if way == COREWEBVIEW2_MOVE_FOCUS_REASON_PREVIOUS { -1 } else { 1 });
            web.changed();
            args.SetHandled(true)
        });
        controller.add_MoveFocusRequested(&MoveFocusRequestedEventHandler::create(tab), &mut token)?;

        controller.SetIsVisible(!web.hidden.get())?;
        *web.shown.borrow_mut() = Some(Shown { environment: environment.clone(), controller: controller.clone(), view: view.clone() });
        web.fit();
        if !web.helper_zooms.get() {
            web.zoomed();
        }
        view.Navigate(&HSTRING::from(&*web.start))
    }
}

/// Takes the keys that belong to the app, and leaves those for writing and moving to the page.
fn pressed(web: &Web, args: &ICoreWebView2AcceleratorKeyPressedEventArgs) -> Result<()> {
    let (mut kind, mut code) = (COREWEBVIEW2_KEY_EVENT_KIND::default(), 0);
    // SAFETY: the event is alive.
    let held = |key: u16| unsafe { GetKeyState(key.into()) } < 0;
    unsafe {
        args.KeyEventKind(&mut kind)?;
        args.VirtualKey(&mut code)?;
    }
    if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN {
        return Ok(());
    }
    let (shift, ctrl, alt) = (held(VK_SHIFT.0), held(VK_CONTROL.0), held(VK_MENU.0));
    let letter = |code: u32| match code {
        0x30..=0x39 | 0x41..=0x5a => char::from_u32(code).map(|c| c.to_ascii_lowercase()),
        0xbb | 0x6b => Some('='),
        0xbd | 0x6d => Some('-'),
        0xbc => Some(','),
        0xbe => Some('.'),
        0xdb => Some('['),
        0xdd => Some(']'),
        _ => None,
    };
    let key = match code {
        0x70..=0x87 => Key::Function((code - 0x6f) as u8),
        0x1b => Key::Escape,
        0x25 if alt => Key::Left,
        0x27 if alt => Key::Right,
        _ if ctrl => match letter(code) {
            // The clipboard, and undo in a field of the page. The editor has an undo of its own.
            Some('a' | 'c' | 'v' | 'x' | 'y') if !shift && !alt => return Ok(()),
            Some('z') if web.editor.is_none() && !alt => return Ok(()),
            // An editor lists the shortcuts that its page has.
            Some(c)
                if web.parts.get("/keys").is_some_and(|p| {
                    let name = format!("{}{}{c}", if shift { "shift+" } else { "" }, if alt { "alt+" } else { "" });
                    p.bytes.split(|b| *b == b' ').any(|k| k == name.as_bytes())
                }) =>
            {
                return Ok(());
            }
            Some(c) => Key::Command(c),
            None => return Ok(()),
        },
        _ => return Ok(()),
    };
    KEYS.with_borrow_mut(|all| all.push(KeyEvent { key, mods: Mods { shift, cmd: ctrl, alt, ctrl, logo: false } }));
    web.changed();
    // SAFETY: as above.
    unsafe { args.SetHandled(true) }
}

/// `None` without a window system, as in tests.
fn parent(slot: &NativeView) -> Option<HWND> {
    match slot.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut c_void)),
        _ => None,
    }
}

pub unsafe fn open(
    slot: &NativeView,
    file: *const c_char,
    parts: *const RawPart,
    count: usize,
    wake: Wake,
    context: *mut c_void,
) -> Option<*mut c_void> {
    // SAFETY: the caller's.
    let mut web = unsafe { Web::new(parent(slot)?, file, parts, count) };
    web.context = context;
    web.wake.set(Some(wake));
    Some(keep(Rc::new(web)))
}

pub unsafe fn open_editor(slot: &NativeView, parts: *const EditorPart, count: usize, told: Told, context: *mut c_void) -> Option<*mut c_void> {
    let parent = parent(slot)?;
    // SAFETY: the caller's.
    let parts = unsafe { slice::from_raw_parts(parts, count) };
    let held = parts.iter().map(|p| unsafe { (text(p.path), Held { mime: text(p.mime), bytes: slice::from_raw_parts(p.bytes, p.length).to_vec() }) });
    let mut web = Web::blank(parent, None, EDITOR_HOME.into(), held.collect());
    web.editor = Some(told);
    web.context = context;
    let web = Rc::new(web);
    load(&web);
    Some(keep(web))
}

/// Keeps the page as large as its slot, and tells Rune when Tab has left it. In every poll.
pub unsafe fn attach(raw: *mut c_void, slot: &NativeView) {
    // SAFETY: the page is alive, here and below.
    let web = unsafe { web(raw) };
    web.fit();
    match web.tabbed.take() {
        0 => {}
        way => slot.tabbed_out(way < 0),
    }
}

/// The element that a page goes into, with what stands in for the page.
pub unsafe fn behind(place: El, raw: *mut c_void) -> El {
    let web = unsafe { web(raw) };
    still::behind(place, raw, || shot(web.parent))
}

/// What is on the screen where the page is.
fn shot(window: HWND) -> Option<Pixels> {
    let mut at = RECT::default();
    // SAFETY: what is made here is given back, and the pixels have the size that the header says.
    unsafe {
        GetWindowRect(window, &mut at).ok()?;
        let (w, h) = (at.right - at.left, at.bottom - at.top);
        if w <= 0 || h <= 0 {
            return None;
        }
        let screen = GetDC(None);
        let (memory, bitmap) = (CreateCompatibleDC(Some(screen)), CreateCompatibleBitmap(screen, w, h));
        let old = SelectObject(memory, bitmap.into());
        let copied = BitBlt(memory, 0, 0, w, h, Some(screen), at.left, at.top, SRCCOPY).is_ok();
        SelectObject(memory, old);
        let header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            // From the top down.
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..BITMAPINFOHEADER::default()
        };
        let mut info = BITMAPINFO { bmiHeader: header, ..BITMAPINFO::default() };
        let mut pixels = vec![0u8; w as usize * h as usize * 4];
        let lines = GetDIBits(memory, bitmap, 0, h as u32, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        _ = DeleteObject(bitmap.into());
        _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        if !copied || lines != h {
            return None;
        }
        for p in pixels.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
            p[3] = 255;
        }
        Some(Pixels::from_rgba(w as u32, h as u32, pixels))
    }
}

pub unsafe fn web_help(raw: *mut c_void, script: *const c_char, zooms: bool) {
    let web = unsafe { web(raw) };
    *web.helper.borrow_mut() = Some(unsafe { text(script) });
    web.helper_zooms.set(zooms);
}

pub unsafe fn web_run(raw: *mut c_void, script: *const c_char) {
    unsafe { web(raw).run(&text(script)) }
}

pub unsafe fn web_load(raw: *mut c_void, scripts: bool, remote: bool) {
    let web = unsafe { web(raw) };
    web.scripts.set(scripts);
    web.remote.set(remote);
    load(web);
    web.changed();
}

pub unsafe fn web_command(raw: *mut c_void, key: c_char) {
    let web = unsafe { web(raw) };
    let to = match key.cast_unsigned() {
        b'r' => return load(web),
        b'0' => 1.0,
        b'-' => web.zoom.get() / 1.1,
        _ => web.zoom.get() * 1.1,
    };
    web.zoom.set(to.clamp(0.3, 5.0));
    web.zoomed();
    web.changed();
}

pub unsafe fn web_back(raw: *mut c_void) {
    if let Some(s) = &*unsafe { web(raw) }.shown.borrow() {
        _ = unsafe { s.view.GoBack() };
    }
}

pub unsafe fn web_find(raw: *mut c_void, what: *const c_char, backwards: bool) {
    let (web, what) = unsafe { (web(raw), text(what)) };
    web.found.set(0);
    let Some(view) = web.shown.borrow().as_ref().map(|s| s.view.clone()) else { return };
    // Rust's quotes and escapes are JavaScript's too.
    let script = if what.is_empty() { "getSelection().removeAllRanges()".into() } else { format!("find({what:?}, false, {backwards}, true)") };
    let weak = Rc::downgrade(web);
    let done = ExecuteScriptCompletedHandler::create(Box::new(move |_, said| {
        if let Some(web) = weak.upgrade().filter(|_| !what.is_empty()) {
            web.found.set(if said == "true" { 1 } else { 2 });
            web.changed();
        }
        Ok(())
    }));
    _ = unsafe { view.ExecuteScript(&HSTRING::from(script), &done) };
}

pub unsafe fn web_shown(raw: *mut c_void, on: bool) {
    let web = unsafe { web(raw) };
    web.hidden.set(!on);
    if let Some(s) = &*web.shown.borrow() {
        // SAFETY: the web view is alive.
        unsafe {
            _ = s.controller.SetIsVisible(on);
            _ = s.view.cast::<ICoreWebView2_8>().and_then(|v| v.SetIsMuted(!on));
        }
    }
}

pub unsafe fn web_state(raw: *mut c_void, out: *mut Now) {
    let (web, out) = unsafe { (web(raw), &mut *out) };
    let mut back = BOOL(0);
    if let Some(s) = &*web.shown.borrow() {
        _ = unsafe { s.view.CanGoBack(&mut back) };
    }
    out.zoom = web.zoom.get();
    out.loading = web.loading.get();
    out.can_go_back = back.as_bool();
    out.found = web.found.get();
    out.told = web.told.get();
    put(&mut out.title, &web.title.borrow());
    put(&mut out.error, &web.error.borrow());
}

/// Gives the page the keyboard.
pub unsafe fn draw_focus(raw: *mut c_void) {
    if let Some(s) = &*unsafe { web(raw) }.shown.borrow() {
        _ = unsafe { s.controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
    }
}

/// The context of the page is not used again after this.
pub unsafe fn web_close(raw: *mut c_void) {
    still::forget(raw);
    // SAFETY: `keep` made it, and nobody uses it after this.
    let web = unsafe { Box::from_raw(raw.cast::<Rc<Web>>()) };
    web.wake.set(None);
    web.turn.set(web.turn.get() + 1);
    if let Some(s) = web.shown.take() {
        _ = unsafe { s.controller.Close() };
    }
}

/// Runs what is due until `over` has an answer, or for too long.
fn until<T>(seconds: u64, mut over: impl FnMut() -> Option<T>) -> Option<T> {
    let end = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < end {
        let mut message = MSG::default();
        // SAFETY: the message lives through the calls.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        if let Some(out) = over() {
            return Some(out);
        }
        thread::sleep(Duration::from_millis(5));
    }
    None
}

/// What a script says, for a process that waits for it.
fn ask(view: &ICoreWebView2, script: &str) -> Option<String> {
    let said = Rc::new(RefCell::new(None));
    let to = said.clone();
    let done = ExecuteScriptCompletedHandler::create(Box::new(move |_, answer| {
        *to.borrow_mut() = Some(answer);
        Ok(())
    }));
    // SAFETY: the web view is alive.
    unsafe { view.ExecuteScript(&HSTRING::from(script), &done) }.ok()?;
    until(60, || said.take())
}

/// Whether people here use Letter rather than A4.
fn uses_letter() -> bool {
    let mut out = [0u16; 8];
    // SAFETY: the function gets the size of `out`.
    let length = unsafe { GetLocaleInfoEx(None, LOCALE_IPAPERSIZE, Some(&mut out)) };
    length > 0 && out[0] == u16::from(b'1') && out[1] == 0
}

/// Writes a page as a PDF. The same as in `web.m`, for a process of its own.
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
    // SAFETY: the caller's.
    let printed = unsafe {
        let edges = *edges.cast::<[f64; 4]>();
        print(|parent| Web::new(parent, file, parts, count), &text(css), [width, height], edges, slides, &text(out))
    };
    match printed {
        Ok(()) => ptr::null_mut(),
        Err(why) => given(&why),
    }
}

fn print(page: impl FnOnce(HWND) -> Web, css: &str, paper: [f64; 2], edges: [f64; 4], slides: bool, out: &str) -> std::result::Result<(), String> {
    const POINTS: f64 = 72.0;
    let said = |e: windows::core::Error| e.message();
    let [mut width, mut height] = paper;
    if width <= 0.0 {
        let own = if uses_letter() { [612.0, 792.0] } else { [595.0, 842.0] };
        [width, height] = if width < 0.0 { [own[1], own[0]] } else { own };
    }
    // SAFETY: the window has no size on the screen and goes with the process.
    let parent =
        unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_POPUP, 0, 0, width as i32, height as i32, None, None, None, None) }
            .map_err(said)?;
    let web = Rc::new(page(parent));
    load(&web);
    until(90, || (!web.loading.get()).then_some(())).ok_or("The page took too long to lay out")?;
    if !web.error.borrow().is_empty() {
        return Err(web.error.borrow().clone());
    }
    let shown = web.shown.borrow();
    let shown = shown.as_ref().ok_or("The page can't be laid out")?;
    let more = if slides { "main .slide{break-after:page;break-inside:avoid}main .slide:last-child{break-after:auto}" } else { "" };
    let about = ask(
        &shown.view,
        &format!(
            "(() => {{ const s = new CSSStyleSheet(); s.replaceSync({:?}); document.adoptedStyleSheets = [...document.adoptedStyleSheets, s];\
             for (const i of document.images) i.loading = 'eager';\
             const sheet = document.querySelector('.sheet'), root = getComputedStyle(document.documentElement), out = [document.querySelectorAll('main .slide').length];\
             if (sheet && !sheet.classList.contains('old')) {{ const c = getComputedStyle(sheet);\
             out.push(parseFloat(root.getPropertyValue('--w')), parseFloat(root.getPropertyValue('--h')),\
             ...[c.paddingTop, c.paddingRight, c.paddingBottom, c.paddingLeft].map((v) => parseFloat(v) * 0.75)); }}\
             for (const e of document.querySelectorAll('.sheet')) e.style.cssText += ';padding:0!important;margin:0!important;width:auto!important;max-width:none!important;min-height:0!important;box-shadow:none!important';\
             return out; }})()",
            format!("{css}{more}")
        ),
    )
    .unwrap_or_default();
    let numbers: Vec<f64> = about.trim_matches(['[', ']']).split(',').map(|n| n.trim().parse().unwrap_or(0.0)).collect();
    if slides && numbers.first().is_none_or(|n| *n < 1.0) {
        return Err("There are no slides to write".into());
    }
    let mut edges = if slides { [0.0; 4] } else { edges };
    if let [_, w, h, own @ ..] = &numbers[..]
        && let Ok(own) = <[f64; 4]>::try_from(own)
        && [w, h].iter().all(|v| (100.0..5000.0).contains(*v))
    {
        [width, height] = [*w, *h];
        edges = own.map(|v| v.clamp(0.0, width / 3.0));
    }
    until(60, || {
        let ready = ask(&shown.view, "[...document.images].every((i) => i.complete) && document.fonts.status === 'loaded'")?;
        (ready == "true").then_some(())
    });
    let over = Rc::new(Cell::new(None));
    let to = over.clone();
    let done = PrintToPdfCompletedHandler::create(Box::new(move |done, good| {
        to.set(Some(done.is_ok() && good));
        Ok(())
    }));
    // SAFETY: all objects are alive, and lengths are in inches.
    unsafe {
        let how = shown.environment.cast::<ICoreWebView2Environment6>().and_then(|e| e.CreatePrintSettings()).map_err(said)?;
        let set = || -> Result<()> {
            how.SetPageWidth(width / POINTS)?;
            how.SetPageHeight(height / POINTS)?;
            how.SetMarginTop(edges[0] / POINTS)?;
            how.SetMarginRight(edges[1] / POINTS)?;
            how.SetMarginBottom(edges[2] / POINTS)?;
            how.SetMarginLeft(edges[3] / POINTS)?;
            how.SetShouldPrintBackgrounds(true)?;
            how.SetShouldPrintHeaderAndFooter(false)?;
            shown.view.cast::<ICoreWebView2_7>()?.PrintToPdf(&HSTRING::from(out), &how, &done)
        };
        set().map_err(said)?;
    }
    let good = until(300, || over.take()).ok_or("Printing took too long")?;
    _ = unsafe { DestroyWindow(parent) };
    if good { Ok(()) } else { Err("WebView2 can't print this page".into()) }
}
