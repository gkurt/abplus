use std::fs;
use std::io::Read as _;
use std::net::{TcpListener, UdpSocket};
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::super::{NOTHING, string};
use super::*;
use crate::convert::Folder;
use crate::system::c_path;

#[test]
fn keys_of_a_page_are_those_of_the_app() {
    let has = |keyval, mods, key| event(keyval, mods).is_some_and(|e| e.key == key);
    assert!(has(0x66, 4, Key::Command('f')));
    assert!(has(0x5d, 5, Key::Command(']')));
    assert!(has(0xffbe, 0, Key::Function(1)));
    assert!(has(0xffb5, 0, Key::Text("5".into())));
    assert!(has(0x0100_011f, 0, Key::Text("ğ".into())));
    assert!(has(0xff51, 8, Key::Left));
    assert_eq!(event(0xffe1, 1), None);
    assert!(event(0x66, 4).unwrap().mods.cmd);
}

/// Notes which frames send something to the page, which those that run scripts do.
const HELPER: &CStr = c"globalThis.heard = new Set(); addEventListener('message', (e) => heard.add(e.data));";

struct Page(*mut c_void);

impl Page {
    fn open(file: Option<&Path>, parts: &[RawPart], scripts: bool, remote: bool) -> Page {
        extern "C" fn nothing(_: *mut c_void) {}
        let file = file.map(|f| c_path(f).unwrap());
        let l = start().unwrap();
        // SAFETY: as in the app.
        unsafe {
            let web = (l.web_new)(file.as_ref().map_or(ptr::null(), |f| f.as_ptr()), parts.as_ptr(), parts.len(), nothing, ptr::null_mut());
            web_help(web, HELPER.as_ptr(), false);
            web_load(web, scripts, remote);
            Page(web)
        }
    }

    fn now(&self) -> Now {
        let mut now = NOTHING;
        // SAFETY: the page is alive, here and below.
        unsafe { web_state(self.0, &mut now) };
        now
    }

    fn wait(&self, seconds: f64, over: impl Fn(&Now) -> bool) -> Now {
        let end = Instant::now() + Duration::from_secs_f64(seconds);
        loop {
            pump();
            let now = self.now();
            if over(&now) || Instant::now() > end {
                return now;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Three numbers from the page, asked in our own world.
    fn ask(&self, what: &str) -> [i32; 3] {
        let before = self.now().told;
        assert_ne!(before[0], 77);
        let script = format!("webkit.messageHandlers.ab.postMessage([77, ...{what}])\0");
        unsafe { web_run(self.0, script.as_ptr().cast()) };
        let told = self.wait(5.0, |n| n.told[0] == 77).told;
        assert_eq!(told[0], 77, "the page doesn't answer");
        unsafe { web_run(self.0, c"webkit.messageHandlers.ab.postMessage([0, 0, 0])".as_ptr()) };
        self.wait(5.0, |n| n.told[0] == 0);
        [told[1], told[2], 0]
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        unsafe { web_close(self.0) };
        for _ in 0..20 {
            pump();
            thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Listens on ports of its own and notes whatever comes, also a connection that says nothing.
struct Site {
    http: u16,
    stun: u16,
    heard: Arc<Mutex<Vec<String>>>,
}

impl Site {
    fn new() -> Site {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let (http, stun) = (TcpListener::bind("0.0.0.0:0").unwrap(), UdpSocket::bind("0.0.0.0:0").unwrap());
        let site = Site { http: http.local_addr().unwrap().port(), stun: stun.local_addr().unwrap().port(), heard: heard.clone() };
        let udp = heard.clone();
        thread::spawn(move || {
            while stun.recv(&mut [0; 999]).is_ok() {
                udp.lock().unwrap().push("UDP".into());
            }
        });
        thread::spawn(move || {
            for mut c in http.incoming().flatten() {
                let heard = heard.clone();
                thread::spawn(move || {
                    let _ = c.set_read_timeout(Some(Duration::from_secs(1)));
                    let mut said = [0; 400];
                    let n = c.read(&mut said).unwrap_or(0);
                    heard.lock().unwrap().push(String::from_utf8_lossy(&said[..n]).lines().next().unwrap_or("nothing").to_owned());
                    let _ = c.write_all(b"HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
                });
            }
        });
        site
    }

    fn heard(&self) -> Vec<String> {
        std::mem::take(&mut self.heard.lock().unwrap())
    }
}

fn put(folder: &Path, name: &str, text: &[u8]) -> PathBuf {
    let path = folder.join(name);
    fs::write(&path, text).unwrap();
    path
}

/// `linux/web-check.sh` runs this. One test, as GTK stays on the thread where it started.
#[test]
#[ignore = "needs a display"]
fn pages_are_shut_in() {
    // Whoever compiles this may have no other thread by now that reads it.
    let site = Site::new();
    let f = Folder::new(&env::temp_dir()).unwrap();
    let home = f.path().join("a b'(ü)[x]+");
    fs::create_dir_all(home.join("sub")).unwrap();

    // Scripts of the page, in every place where one can be.
    put(&home, "jobs.html", include_bytes!("check/jobs.html"));
    put(&home, "inner.html", include_bytes!("check/inner.html"));
    put(&home, "inner.svg", include_bytes!("check/inner.svg"));
    put(&home, "inner.xhtml", include_bytes!("check/inner.xhtml"));
    put(&home, "ext.js", include_bytes!("check/ext.js"));
    for scripts in [false, true] {
        let page = Page::open(Some(&home.join("jobs.html")), &[], scripts, false);
        let now = page.wait(20.0, |n| !n.loading);
        assert!(!now.loading && now.error().is_empty(), "{}", now.error());
        page.wait(2.5, |_| false);
        unsafe { web_run(page.0, c"document.getElementById('js').click()".as_ptr()) };
        page.wait(0.5, |_| false);
        let [ran, heard, _] = page.ask("[document.documentElement.dataset.ran ? 1 : 0, heard.size]");
        assert_eq!((ran == 1, heard > 0), (scripts, scripts), "scripts of the page ran: {ran}, those of {heard} frames");
        println!("scripts {scripts}: {heard} of 5 kinds of frames ran theirs");
    }

    // The network.
    let net =
        String::from_utf8_lossy(include_bytes!("check/net.html")).replace("HTTP", &site.http.to_string()).replace("STUN", &site.stun.to_string());
    let net = put(&home, "net.html", net.as_bytes());
    for (scripts, remote) in [(false, false), (true, false), (true, true)] {
        let page = Page::open(Some(&net), &[], scripts, remote);
        page.wait(6.0, |_| false);
        let now = page.now();
        let heard = site.heard();
        println!("scripts {scripts}, other sites {remote}: {} requests. The page says: {}", heard.len(), string(&now.title));
        if remote {
            assert!(heard.len() > 20, "the test itself doesn't work: {heard:?}");
        } else {
            assert!(heard.is_empty(), "{heard:?}");
            assert_eq!(string(&now.title).contains("fetch "), scripts);
        }
    }

    // Files. A link that leads out of the folder counts as one outside.
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
    let picture = fs::read(samples.join("dot.png")).unwrap();
    for (folder, name) in [(&*home, "in.png"), (&home.join("sub"), "a b.png"), (f.path(), "out.png")] {
        put(folder, name, &picture);
    }
    put(f.path(), "out.css", b"body { background: rgb(255, 0, 0) }");
    put(f.path(), "out.html", b"<script>parent.postMessage('far', '*')</script>");
    put(&home, "near.css", b"html { color: rgb(1, 2, 3); font-family: near } @font-face { font-family: near; src: url(near.ttf) }");
    put(&home, "near.ttf", &fs::read(samples.join("shapes.ttf")).unwrap());
    put(&home, "near.html", b"near");
    for (to, from) in [("in.png", "near.png"), ("../out.png", "far.png"), ("../out.css", "far.css"), ("../out.html", "far.html"), ("..", "up")] {
        symlink(to, home.join(from)).unwrap();
    }
    let files = include_str!("check/files.html").replace("OUT", &f.path().to_string_lossy());
    let files = put(&home, "files 50%?#.html", files.as_bytes());
    for scripts in [false, true] {
        let page = Page::open(Some(&files), &[], scripts, false);
        let now = page.wait(20.0, |n| !n.loading);
        assert!(now.error().is_empty(), "{}", now.error());
        page.wait(1.5, |_| false);
        let seen = "[[...document.images].reduce((n, i, k) => n + (i.naturalWidth ? 1 << k : 0), 0), \
                    (getComputedStyle(document.documentElement).color === 'rgb(1, 2, 3)' ? 1 : 0) + (getComputedStyle(document.body).backgroundColor === 'rgb(255, 0, 0)' ? 2 : 0) + ([...document.fonts].some((f) => f.status === 'loaded') ? 4 : 0) + heard.size * 8]";
        assert_eq!(page.ask(seen), [0b1111, 1 + 4, 0], "the first four pictures, one style and its font are inside");
        // With scripts, the page can read none of the other files.
        assert_eq!(string(&page.now().title), if scripts { "- - - -" } else { "files" });
    }

    // Parts of a mail or an archive.
    let page = b"<title>parts</title><img src='a%20b.png'><img src='gone.png'><img src='file:///usr/share/pixmaps/debian-logo.png'><iframe src='file:///etc/passwd'></iframe>";
    let parts = [
        RawPart { url: c"abplus-part://mail/x/".as_ptr(), mime: c"text/html; charset=utf-8".as_ptr(), bytes: page.as_ptr(), length: page.len() },
        RawPart { url: c"abplus-part://mail/x/a%20b.png".as_ptr(), mime: c"image/png".as_ptr(), bytes: picture.as_ptr(), length: picture.len() },
    ];
    let page = Page::open(None, &parts, false, false);
    page.wait(20.0, |n| !n.loading);
    page.wait(1.0, |_| false);
    assert_eq!(page.ask("[[...document.images].reduce((n, i, k) => n + (i.naturalWidth ? 1 << k : 0), 0), 0]"), [1, 0, 0]);

    // A page that isn't there ends in a message.
    let page = Page::open(Some(&home.join("gone.html")), &[], false, false);
    assert!(!page.wait(10.0, |n| !n.loading).error().is_empty());
    assert!(site.heard().is_empty());
}
