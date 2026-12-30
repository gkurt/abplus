//! What updating needs on macOS: the app bundle that runs, and the team that signed it.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use rune_update::config::UpdaterConfig;
use rune_update::feed::Feed;
use rune_update::hooks::UpdateHooks;
use rune_update::macos::{SupervisorOptions, bundle_info, run_if_asked_with, updates_disabled_by_policy};
use rune_update::platform::PlatformBuilder;
use rune_update::trust::{MacCertificate, MacTeamPolicy, SignatureMode, TrustPolicy};

use super::{CHANNEL, REPO, Releases, Updater};
use crate::settings::bundle;

/// A Mac that is busy, or sees the app for the first time, takes a while to start it.
const PATIENCE: Duration = Duration::from_secs(20);

pub fn updater(feed: Box<dyn Feed>, key: [u8; 32]) -> Result<Updater, &'static str> {
    const NO_APP: &str = "AB+ can't read its own app bundle, so it can't update itself.";
    let exe = std::env::current_exe().map_err(|_| NO_APP)?;
    let app = bundle().and_then(|a| bundle_info(&a).ok()).ok_or(NO_APP)?;
    let team = app.team.ok_or("This copy is not signed with a certificate, so a new version can't be compared with it.")?;
    if updates_disabled_by_policy(&app.id) {
        return Err("The administrator of this Mac has turned updates off.");
    }
    let notes = Arc::<Mutex<String>>::default();
    let platform = PlatformBuilder::new(exe, config(app.id, app.version, trust(key, team)))
        .feed(Arc::new(Releases { feed, notes: notes.clone() }))
        .hooks(Arc::new(Plain))
        .build()
        .ok_or(NO_APP)?;
    Ok(Updater { platform, notes })
}

struct Plain;

impl UpdateHooks for Plain {
    fn format_error(&self, e: &str) -> String {
        e.into()
    }
}

/// Any certificate of the same team will do, so that releases can move from a development certificate to a Developer ID.
pub fn trust(key: [u8; 32], team: String) -> TrustPolicy {
    TrustPolicy {
        ed25519_public_keys: vec![key],
        signature_mode: SignatureMode::Required,
        enforce_monotonic_sequence: true,
        mac_team: MacTeamPolicy::with_certificate([team], MacCertificate::AnyApple),
        ..TrustPolicy::default()
    }
}

pub fn config(id: String, version: String, trust: TrustPolicy) -> UpdaterConfig {
    UpdaterConfig {
        app_slug: REPO.into(),
        bundle_id: id,
        feed_channel: CHANNEL.into(),
        // Without the version, which nobody needs to know.
        user_agent: Some(REPO.into()),
        download_idle_timeout: Some(Duration::from_secs(30)),
        trust,
        ..UpdaterConfig::new("AB+", version)
    }
}

pub fn help_if_asked() {
    let options = SupervisorOptions {
        // A conversion in a terminal is the same program, and goes on.
        excluded_sibling_binaries: vec!["abp".into()],
        main_timeout: PATIENCE,
        first_frame_timeout: PATIENCE,
        ..SupervisorOptions::default()
    };
    run_if_asked_with(|| None, options);
}
