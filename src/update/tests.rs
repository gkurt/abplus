use std::io::Cursor;

use rune_update::engine::UpdateEngine;
use rune_update::feed::GitHubReleasesFeed;
use rune_update::model::{InstallKind, TargetArch, TargetOs, TargetPlatform};
use rune_update::packaging::manifest::{
    Ed25519Keypair, ManifestBuildInput, TargetArtifactInput, build_and_sign_manifest, generate_keypair, sha256_checksum,
};
use rune_update::store::MemoryUpdateStore;
use rune_update::transport::{HttpRequest, HttpResponse, Transport, TransportError};

use super::*;

const NOTES: &str = "- A new viewer for maps\n- Ünïcode in the notes\n";

/// Answers each address with the same manifest.
struct Server(String);

impl Transport for Server {
    fn get(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        assert_eq!(request.url, "https://github.com/gkurt/abplus/releases/latest/download/latest.json");
        let said = [("Accept", "application/json"), ("User-Agent", "abplus")].map(|(k, v)| (k.to_owned(), v.to_owned()));
        assert_eq!(request.headers, said, "the request says nothing else");
        Ok(HttpResponse { status: 200, headers: Vec::new(), body: Box::new(Cursor::new(self.0.clone().into_bytes())) })
    }
}

fn manifest(version: &str, target: &str, notes: &str, key: &Ed25519Keypair) -> String {
    let input = ManifestBuildInput {
        app: REPO.into(),
        artifact: artifact(notes).unwrap(),
        channel: CHANNEL.into(),
        sequence: 2000,
        version: version.into(),
        rollout_percent: 100,
        required: false,
        notes: Some(notes.into()),
        targets: vec![TargetArtifactInput {
            target_key: target.into(),
            url: "https://github.com/gkurt/abplus/releases/download/v0/a.zip".into(),
            size: 3,
            checksum: sha256_checksum(b"app"),
            patches: Vec::new(),
        }],
    };
    build_and_sign_manifest(&input, Some(key.secret_key())).unwrap()
}

/// What AB+ 0.2.0 on Apple silicon makes of a manifest, with the notes.
fn found(manifest: String, key: &Ed25519Keypair) -> Result<Option<(String, String)>, String> {
    let notes = Arc::<Mutex<String>>::default();
    let feed = Releases { feed: Box::new(GitHubReleasesFeed::latest_download(OWNER, REPO)), notes: notes.clone() };
    let config = mac::config("local.lab.abplus".into(), "0.2.0".into(), mac::trust(key.public_key, "TEAM".into()));
    let engine = UpdateEngine::new(config, Arc::new(feed), Arc::new(Server(manifest)), Arc::new(MemoryUpdateStore::default()));
    let here = TargetPlatform { os: TargetOs::Macos, arch: TargetArch::Aarch64, install: InstallKind::MacosApp };
    match engine.check_feed_required(here, &[]).map_err(|e| check_error(&e.to_string()))? {
        FeedOutcome::Available(c) => Ok(Some((c.offer.version, notes.lock().unwrap().clone()))),
        _ => Ok(None),
    }
}

#[test]
fn only_a_newer_release_with_the_right_signature_is_taken() {
    let (ours, other) = (generate_keypair().unwrap(), generate_keypair().unwrap());
    let good = manifest("0.3.0", "darwin-aarch64", NOTES, &ours);
    assert_eq!(found(good.clone(), &ours), Ok(Some(("0.3.0".into(), NOTES.into()))));
    // The same version and older ones.
    assert_eq!(found(manifest("0.2.0", "darwin-aarch64", NOTES, &ours), &ours), Ok(None));
    assert_eq!(found(manifest("0.1.9", "darwin-aarch64", NOTES, &ours), &ours), Ok(None));
    // Another key, and anything that was changed after signing.
    assert!(found(manifest("0.3.0", "darwin-aarch64", NOTES, &other), &ours).unwrap_err().contains("refused"));
    for (from, to) in [("0.3.0", "0.4.0"), ("maps", "taps"), ("\"size\": 3", "\"size\": 4"), ("\"sequence\": 2000", "\"sequence\": 3000")] {
        assert!(good.contains(from), "{from} in {good}");
        assert!(found(good.replace(from, to), &ours).unwrap_err().contains("refused"), "{from}");
    }
    let unsigned = good.replace("\"signature\"", "\"ignored\"");
    assert!(found(unsigned, &ours).unwrap_err().contains("refused"));
    // Other systems and processors.
    for target in ["darwin-x86_64", "linux-aarch64", "windows-x86_64"] {
        assert!(found(manifest("0.3.0", target, NOTES, &ours), &ours).unwrap_err().contains("this kind of computer"));
    }
    for damaged in ["", "{}", "[1]", "<html>", &good[..good.len() / 2]] {
        assert!(found(damaged.into(), &ours).is_err());
    }
}

#[test]
fn a_copy_says_why_it_does_not_update() {
    let origin = |bundle: Option<&str>| Origin { test: false, release: true, bundle: bundle.map(PathBuf::from), home: "/Users/a".into() };
    assert_eq!(why_not(&origin(Some("/Applications/AB+.app"))), None);
    assert_eq!(why_not(&origin(Some("/Users/a/Applications/Tools/AB+.app"))), None);
    for away in
        [None, Some("/Users/a/Downloads/AB+.app"), Some("/private/var/folders/x/AppTranslocation/y/d/AB+.app"), Some("/Applications2/AB+.app")]
    {
        assert!(why_not(&origin(away)).unwrap().contains("Applications folder"), "{away:?}");
    }
    assert!(why_not(&Origin { release: false, ..origin(Some("/Applications/AB+.app")) }).unwrap().contains("source code"));
    assert!(why_not(&Origin { test: true, ..origin(Some("/Applications/AB+.app")) }).unwrap().contains("test"));
    assert_eq!(set_up().err(), Some("Updates are off in test runs."));
}

#[test]
fn the_key_is_whole() {
    assert_eq!(key(KEY).unwrap()[..3], [0x80, 0xc3, 0x08]);
    let made = generate_keypair().unwrap();
    assert_eq!(key(&made.public_key_base64()), Some(made.public_key));
    assert!(key("AAAA").is_none() && key("?").is_none());
}

fn release(version: &str) -> Release {
    Release { version: version.into(), notes: NOTES.into() }
}

#[test]
fn a_skipped_version_shows_only_when_asked_for() {
    let mut s = State::new();
    let w = s.windows[0].id;
    s.update_checked(false, Ok(Stage::Found(release("9.0.0"))));
    assert_eq!((s.updates.stage.clone(), s.updates.win), (Stage::Found(release("9.0.0")), Some(w)));
    s.skip_update();
    assert_eq!((s.updates.stage.clone(), s.updates.win), (Stage::Quiet, None));
    s.update_checked(false, Ok(Stage::Found(release("9.0.0"))));
    assert_eq!(s.updates.stage, Stage::Quiet);
    s.update_checked(true, Ok(Stage::Found(release("9.0.0"))));
    assert_eq!(s.updates.stage, Stage::Found(release("9.0.0")));
    s.updates.stage = Stage::Quiet;
    s.update_checked(false, Ok(Stage::Found(release("9.1.0"))));
    assert_eq!(s.updates.stage, Stage::Found(release("9.1.0")));
    // Nobody asked, so nobody hears that there is no network or nothing new.
    s.updates.stage = Stage::Quiet;
    for found in [Err("Can't check for updates".into()), Ok(Stage::Newest)] {
        s.update_checked(false, found);
        assert_eq!(s.updates.stage, Stage::Quiet);
    }
}

#[test]
fn a_cancelled_download_is_not_installed() {
    let mut s = State::new();
    s.updates.stage = Stage::Getting(release("9.0.0"));
    let ticket = s.updates.ticket;
    s.stop_update();
    s.update_step(Step::Got { ticket, result: Ok(()) });
    assert_eq!(s.updates.stage, Stage::Found(release("9.0.0")));
    assert!(s.next.is_none());
}

#[test]
fn a_restart_waits_for_edits_and_other_questions() {
    let mut s = State::new();
    s.updates.stage = Stage::Getting(release("9.0.0"));
    s.update_arrived(Ok(()));
    assert_eq!((s.next.take(), s.updates.stage.clone()), (Some(Then::Update), Stage::Ready(release("9.0.0"))));
    s.next = Some(Then::Quit);
    s.updates.stage = Stage::Getting(release("9.0.0"));
    s.update_arrived(Ok(()));
    assert_eq!((s.next.take(), s.updates.stage.clone()), (Some(Then::Quit), Stage::Ready(release("9.0.0"))));
    s.updates.stage = Stage::Getting(release("9.0.0"));
    s.update_arrived(Err("No space left on device (os error 28)".into()));
    assert!(matches!(&s.updates.stage, Stage::Failed(why) if why.contains("the disk is full")));
    assert!(s.next.is_none() && !s.takes_restart());
}
