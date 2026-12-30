//! Updates from the releases on GitHub, with Rune's updater: it checks signatures, unpacks a new version beside the old one, and swaps
//! the two after AB+ has quit. If the new one doesn't start, the old one comes back.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))] // Only the app on macOS updates itself so far.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{fs, thread};

use rune::Tx;
use rune_update::crypto::default_digest_provider;
use rune_update::feed::{CheckCtx, Feed, FeedOutcome};
use rune_update::machine::Target;
use rune_update::model::UpdateError;
use rune_update::platform::{Platform, StageStep};
use rune_update::store::ApplyFailureKind;

use crate::edit::Then;
use crate::settings::side_file;
use crate::window::WinId;
use crate::{Done, State};

#[cfg(target_os = "macos")]
mod mac;
#[cfg(all(test, target_os = "macos"))]
mod tests;
#[cfg(all(feature = "update-test", target_os = "macos"))]
mod trial;
pub mod view;

const OWNER: &str = "gkurt";
const REPO: &str = "abplus";
const CHANNEL: &str = "stable";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The public half of the key that signs releases. `release.yml` compares the secret half with it.
const KEY: &str = "gMMIpTYgl8UUiQXxFQPN3OT+42EfPthQzJDkI7Xb+rQ=";
/// Only the builds that `release.yml` publishes update themselves.
const RELEASE: bool = match option_env!("ABP_RELEASE") {
    Some(v) => !v.is_empty(),
    None => false,
};
const DAY: u64 = 24 * 60 * 60;
/// Tells the next start to bring the tabs back, whatever the settings say.
const MARK: &str = "restarting.txt";

#[derive(Clone, PartialEq, Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub enum Stage {
    #[default]
    Quiet,
    Checking,
    Newest,
    Found(Release),
    Getting(Release),
    /// Downloaded and checked. It takes the old one's place once AB+ quits for it.
    Ready(Release),
    /// AB+ can't write where it is installed.
    ByHand(Release),
    /// Another copy of AB+ has updated the app already.
    Placed(String),
    Failed(String),
}

#[derive(Default)]
struct Progress {
    done: AtomicU64,
    total: AtomicU64,
}

#[derive(Default)]
pub struct Updates {
    /// What updates this copy, or why nothing does. `None` until a worker has looked.
    updater: Option<Result<Updater, &'static str>>,
    started: bool,
    pub stage: Stage,
    /// The window that shows it.
    win: Option<WinId>,
    /// The notes of the release show.
    notes: bool,
    progress: Arc<Progress>,
    ticket: u64,
    /// AB+ is quitting to be replaced.
    restart: bool,
}

pub enum Step {
    SetUp(Result<Updater, &'static str>),
    Tick,
    Checked { ticket: u64, asked: bool, found: Result<Stage, String> },
    Got { ticket: u64, result: Result<(), String> },
}

/// What updates the copy that runs.
#[derive(Clone)]
pub struct Updater {
    platform: Arc<dyn Platform>,
    /// The notes of the release that was found last.
    notes: Arc<Mutex<String>>,
}

impl Updater {
    fn check(&self) -> Result<Stage, String> {
        let found = self.platform.check().map_err(|e| check_error(&e))?;
        let release = |version| Release { version, notes: self.notes.lock().unwrap().clone() };
        Ok(match found {
            None => Stage::Newest,
            Some(Target::Restart(v)) => Stage::Found(release(v)),
            Some(Target::External { version, .. }) => Stage::ByHand(release(version)),
            Some(Target::Installed(v)) => Stage::Placed(v),
        })
    }
}

fn check_error(e: &str) -> String {
    if e.contains("HTTP status 404") {
        return "There are no releases yet.".into();
    }
    if e.contains("has no target for") {
        return "The newest release has no version for this kind of computer.".into();
    }
    if ["signature", "rollback", "equivocation"].iter().any(|w| e.contains(w)) {
        return format!("The newest release was refused, because its signature is not right: {e}.");
    }
    format!("Can't check for updates: {}.", e.trim_end_matches('.'))
}

fn install_error(version: &str, e: &str) -> String {
    let has = |words: &[&str]| words.iter().any(|w| e.contains(w));
    let why = if has(&["checksum mismatch", "unexpected EOF", "size mismatch"]) {
        "the download was damaged or cut off"
    } else if has(&["code signature", "bundle ID", "signing team"]) {
        "the app in it is not signed by the maker of this one"
    } else if has(&["os error 28"]) {
        "the disk is full"
    } else {
        e.trim_end_matches('.')
    };
    format!("AB+ {version} was not installed: {why}.")
}

/// Where the copy that runs comes from.
struct Origin {
    test: bool,
    release: bool,
    bundle: Option<PathBuf>,
    home: PathBuf,
}

/// Why this copy doesn't update itself.
fn why_not(o: &Origin) -> Option<&'static str> {
    if o.test {
        return Some("Updates are off in test runs.");
    }
    if !cfg!(target_os = "macos") {
        return Some("Updates come with the package that AB+ was installed from.");
    }
    if !o.release {
        return Some("This copy was built from the source code. Only the releases on GitHub update themselves.");
    }
    let installed = |b: &PathBuf| b.starts_with("/Applications") || b.starts_with(o.home.join("Applications"));
    (!o.bundle.as_ref().is_some_and(installed)).then_some("Move AB+ to the Applications folder to get updates.")
}

/// The releases on GitHub. The signature of a release covers the name of its artifact, so that name has the checksum of the notes.
struct Releases {
    feed: Box<dyn Feed>,
    notes: Arc<Mutex<String>>,
}

fn artifact(notes: &str) -> Result<String, UpdateError> {
    let mut hash = default_digest_provider().sha256()?;
    hash.update(notes.as_bytes());
    Ok(format!("notes-{}", hash.finalize()?.to_hex()))
}

impl Feed for Releases {
    fn id(&self) -> &str {
        self.feed.id()
    }

    fn check(&self, ctx: &CheckCtx<'_>) -> Result<FeedOutcome, UpdateError> {
        let found = self.feed.check(ctx)?;
        if let FeedOutcome::Available(c) = &found {
            let notes = c.offer.notes.clone().unwrap_or_default();
            if c.app != REPO || c.channel != CHANNEL || c.artifact != artifact(&notes)? {
                return Err(UpdateError::verification("the signature is not for this app and these notes"));
            }
            *self.notes.lock().unwrap() = notes;
        }
        Ok(found)
    }
}

fn key(text: &str) -> Option<[u8; 32]> {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let (mut out, mut bits, mut held) = (Vec::new(), 0, 0u32);
    for c in text.trim_end_matches('=').bytes() {
        held = held << 6 | DIGITS.iter().position(|d| *d == c)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
        }
    }
    out.try_into().ok()
}

fn set_up() -> Result<Updater, &'static str> {
    #[cfg(all(feature = "update-test", target_os = "macos"))]
    if let Some(updater) = trial::updater() {
        return Ok(updater);
    }
    let origin = Origin {
        test: cfg!(any(test, feature = "tooling")) || std::env::var_os("ABP_SETTINGS").is_some(),
        release: RELEASE,
        bundle: crate::settings::bundle(),
        home: crate::system::home(),
    };
    if let Some(why) = why_not(&origin) {
        return Err(why);
    }
    #[cfg(target_os = "macos")]
    return mac::updater(Box::new(rune_update::feed::GitHubReleasesFeed::latest_download(OWNER, REPO)), key(KEY).ok_or("The key is damaged.")?);
    #[cfg(not(target_os = "macos"))]
    Err("Updates come with the package that AB+ was installed from.")
}

/// Runs first in `main`. The new version starts once before it is installed, to warm it up, and once more to take the old one's place.
pub fn help_if_asked() {
    #[cfg(target_os = "macos")]
    mac::help_if_asked();
    // SAFETY: nothing has started a thread yet.
    unsafe { rune::handoff::Handoff::new().init_scrubbing() }
    #[cfg(all(feature = "update-test", target_os = "macos"))]
    trial::crash_if_asked();
}

/// Whether AB+ has restarted for an update. Answers only once.
pub fn has_restarted() -> bool {
    side_file(MARK).is_some_and(|f| fs::remove_file(f).is_ok())
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Updates {
    /// Something runs that headless frames have to wait for.
    pub fn busy(&self) -> bool {
        self.started && self.updater.is_none() || self.is_working()
    }

    fn is_working(&self) -> bool {
        matches!(self.stage, Stage::Checking | Stage::Getting(_))
    }

    fn updater(&self) -> Option<&Updater> {
        self.updater.as_ref()?.as_ref().ok()
    }

    fn off(&self) -> Option<&'static str> {
        self.updater.as_ref()?.as_ref().err().copied()
    }
}

impl State {
    pub fn start_updates(&mut self) {
        self.updates.started = true;
        self.work(|| Done::Update(Step::SetUp(set_up())));
    }

    /// "Check for Updates…". `quiet` is for the settings, which say what comes of it themselves.
    pub fn ask_for_update(&mut self, w: WinId, quiet: bool) {
        self.updates.win = (!quiet).then_some(w);
        if let Some(why) = self.updates.off() {
            self.updates.stage = Stage::Failed(why.into());
            return;
        }
        if !matches!(self.updates.stage, Stage::Getting(_) | Stage::Ready(_)) {
            self.check_for_update(true);
        }
    }

    fn check_for_update(&mut self, asked: bool) {
        if asked {
            self.updates.stage = Stage::Checking;
        }
        // Otherwise it goes on when `SetUp` arrives.
        let Some(updater) = self.updates.updater().cloned() else { return };
        self.updates.ticket += 1;
        let ticket = self.updates.ticket;
        self.work(move || Done::Update(Step::Checked { ticket, asked, found: updater.check() }));
    }

    pub fn update_step(&mut self, step: Step) {
        match step {
            Step::SetUp(Ok(updater)) => self.set_up_updates(updater),
            Step::SetUp(Err(why)) => {
                self.updates.updater = Some(Err(why));
                if self.updates.stage == Stage::Checking {
                    self.updates.stage = Stage::Failed(why.into());
                }
            }
            Step::Tick => {
                let due = now().abs_diff(self.settings.update_checked) >= DAY;
                if self.settings.updates && due && !self.updates.is_working() && !matches!(self.updates.stage, Stage::Ready(_)) {
                    self.check_for_update(cfg!(feature = "update-test") && self.settings.skipped.is_none());
                }
            }
            Step::Checked { ticket, .. } | Step::Got { ticket, .. } if ticket != self.updates.ticket => {}
            Step::Checked { asked, found, .. } => self.update_checked(asked, found),
            Step::Got { result, .. } => self.update_arrived(result),
        }
        #[cfg(all(feature = "update-test", target_os = "macos"))]
        self.note_trial();
    }

    fn set_up_updates(&mut self, updater: Updater) {
        // Of an update that was undone, or never started.
        if let Some(failure) = updater.platform.take_last_apply_failure() {
            let now = updater.platform.version();
            let why = match failure.kind {
                ApplyFailureKind::ReplacementCrashed => format!("AB+ {} did not start, so AB+ {now} is still in use.", failure.version),
                _ => format!("{}. AB+ {now} is still in use.", failure.message.trim_end_matches('.')),
            };
            self.settings.skipped = Some(failure.version);
            self.save_settings();
            self.updates.stage = Stage::Failed(why);
            self.updates.win = Some(self.front);
        }
        self.updates.updater = Some(Ok(updater));
        if self.updates.stage == Stage::Checking {
            self.check_for_update(true);
        }
        let (send, waker) = (self.send.clone(), self.waker.clone());
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(if cfg!(feature = "update-test") { 1 } else { 10 }));
            while send.send(Done::Update(Step::Tick)).is_ok() {
                waker();
                thread::sleep(Duration::from_secs(60 * 60));
            }
        });
    }

    fn update_checked(&mut self, asked: bool, found: Result<Stage, String>) {
        if found.is_ok() {
            self.settings.update_checked = now();
            self.save_settings();
        }
        let news = |s: &Stage| matches!(s, Stage::Found(r) | Stage::ByHand(r) if self.settings.skipped.as_ref() != Some(&r.version));
        match found {
            Ok(stage) if asked || news(&stage) => {
                if matches!(stage, Stage::Found(_) | Stage::ByHand(_)) {
                    self.updates.win = self.updates.win.or(Some(self.front));
                }
                self.updates.stage = stage;
            }
            Err(why) if asked => self.updates.stage = Stage::Failed(why),
            _ => {}
        }
    }

    pub fn skip_update(&mut self) {
        if let Stage::Found(r) | Stage::ByHand(r) = std::mem::take(&mut self.updates.stage) {
            self.settings.skipped = Some(r.version);
            self.save_settings();
        }
        self.updates.win = None;
    }

    pub fn hide_update(&mut self) {
        self.updates.win = None;
        if matches!(self.updates.stage, Stage::Newest | Stage::Placed(_) | Stage::Failed(_)) {
            self.updates.stage = Stage::Quiet;
        }
    }

    /// Downloads the release that was found, checks it, and restarts AB+.
    pub fn install_update(&mut self) {
        let Stage::Found(release) = &self.updates.stage else { return };
        let Some(updater) = self.updates.updater().cloned() else { return };
        self.updates.stage = Stage::Getting(release.clone());
        self.updates.progress = Arc::default();
        self.updates.ticket += 1;
        let (ticket, progress, waker) = (self.updates.ticket, self.updates.progress.clone(), self.waker.clone());
        self.work(move || {
            let shown = AtomicU64::new(0);
            let report = |step: StageStep, done: u64, total: u64| {
                let done = if step.downloads() { done } else { total };
                progress.done.store(done, Ordering::Relaxed);
                progress.total.store(total, Ordering::Relaxed);
                // A picture for each percent is enough.
                let percent = done * 100 / total.max(1);
                if shown.swap(percent, Ordering::Relaxed) != percent {
                    waker();
                }
            };
            Done::Update(Step::Got { ticket, result: updater.platform.stage(&report) })
        });
    }

    pub fn stop_update(&mut self) {
        let Stage::Getting(release) = &self.updates.stage else { return };
        self.updates.stage = Stage::Found(release.clone());
        self.updates.ticket += 1;
        if let Some(updater) = self.updates.updater() {
            updater.platform.cancel_in_flight();
        }
    }

    fn update_arrived(&mut self, result: Result<(), String>) {
        let Stage::Getting(release) = std::mem::take(&mut self.updates.stage) else { return };
        if let Err(why) = result {
            self.updates.stage = Stage::Failed(install_error(&release.version, &why));
            self.updates.win = self.updates.win.or(Some(self.front));
            return;
        }
        self.updates.stage = Stage::Ready(release);
        // Another question comes first, and then the person starts it.
        if self.asking.is_none() && self.waiting.is_none() && self.next.is_none() {
            self.next = Some(Then::Update);
        }
    }

    /// Quits as the person would, so edits that are not saved are asked about.
    pub fn restart_for_update(&mut self, tx: &mut Tx) {
        self.updates.restart = true;
        tx.request_quit();
    }

    /// Whether the quit that is asked for is for an update. Answers only once.
    pub fn takes_restart(&mut self) -> bool {
        std::mem::take(&mut self.updates.restart)
    }

    /// Starts the helper that waits for AB+ to quit. Returns whether AB+ may do so now.
    pub fn start_replacing(&mut self) -> bool {
        let Some(updater) = self.updates.updater() else { return true };
        if let Some(f) = side_file(MARK) {
            let _ = fs::write(f, VERSION);
        }
        let Err(why) = updater.platform.install() else { return true };
        has_restarted();
        self.updates.stage = Stage::Failed(format!("AB+ was not updated: {}.", why.trim_end_matches('.')));
        self.updates.win = Some(self.front);
        false
    }
}
