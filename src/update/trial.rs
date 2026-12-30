//! Tries updating with a server and a key of one's own: `release/try.sh`. Never a part of the app that people install.
//! `ABP_UPDATE_TEST` has the address, the public key, and `go` to install what is found without a click.

use std::env;

use rune_update::feed::GitHubReleasesFeed;

use super::{OWNER, REPO, Stage, Updater, key, mac};
use crate::State;
use crate::settings::side_file;

fn words() -> Option<(String, [u8; 32], bool)> {
    let text = env::var("ABP_UPDATE_TEST").ok()?;
    let mut words = text.split(' ');
    Some((words.next()?.to_owned(), key(words.next()?)?, words.next() == Some("go")))
}

pub fn updater() -> Option<Updater> {
    let (address, key, _) = words()?;
    mac::updater(Box::new(GitHubReleasesFeed::latest_download(OWNER, REPO).with_web_base(address)), key).map_err(|e| eprintln!("{e}")).ok()
}

/// A new version that is broken.
pub fn crash_if_asked() {
    let info = crate::settings::bundle().map(|b| b.join("Contents/Info.plist"));
    if info.and_then(|f| std::fs::read(f).ok()).is_some_and(|t| t.windows(8).any(|w| w == b"ABPCrash")) {
        std::process::exit(1);
    }
}

impl State {
    pub fn note_trial(&mut self) {
        if let Some(f) = side_file("trial.txt") {
            let _ = std::fs::write(f, format!("{:?}\n", self.updates.stage));
        }
        if matches!(self.updates.stage, Stage::Found(_)) && words().is_some_and(|w| w.2) {
            self.install_update();
        }
    }
}
