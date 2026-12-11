//! The update steps against a web server inside the test: no network.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use vireo_update::signature::Subject;
use vireo_update::testing::{Served, Server};
use vireo_update::{
    Asset, AssetKind, Channel, Config, Downloaded, Error, Feed, Flavor, Install, KeyPair, Release,
    Updater, Version, platform, sha256_file,
};

const FILE_NAME: &str = "Vireo-Setup-0.29.0-x64.exe";

/// A release served from a test server, signed by `keys`.
struct Fixture {
    server: Server,
    keys: KeyPair,
    body: Vec<u8>,
    dir: tempfile::TempDir,
}

fn body() -> Vec<u8> {
    (0..200_000_u32)
        .map(|n| u8::try_from(n % 251).expect("a byte"))
        .collect()
}

impl Fixture {
    fn new() -> Self {
        let server = Server::start();
        let keys = KeyPair::generate().expect("a key");
        let fixture = Self {
            server,
            keys,
            body: body(),
            dir: tempfile::tempdir().expect("a folder"),
        };
        fixture.publish(&fixture.body, Served::new(fixture.body.clone()));
        fixture
    }

    /// Lists the release in the feed, describing `described`, and serves `served`.
    fn publish(&self, described: &[u8], served: Served) {
        self.publish_as(AssetKind::Installer, described, served);
    }

    /// [`Self::publish`] for a file of `kind`.
    fn publish_as(&self, kind: AssetKind, described: &[u8], served: Served) {
        self.publish_signed(kind, kind, described, served);
    }

    /// [`Self::publish`] for a file that is signed as one kind and listed as another.
    fn publish_signed(&self, signed: AssetKind, kind: AssetKind, described: &[u8], served: Served) {
        self.publish_sized(signed, kind, described, described.len() as u64, served);
    }

    /// [`Self::publish_signed`] for a file that the feed says has `size` bytes.
    fn publish_sized(
        &self,
        signed: AssetKind,
        kind: AssetKind,
        described: &[u8],
        size: u64,
        served: Served,
    ) {
        let dir = self.dir.path().join("digest-source");
        fs::write(&dir, described).expect("a file");
        let sha256 = sha256_file(&dir).expect("a digest");
        let version: Version = "0.29.0".parse().expect("a version");
        let signature = self.keys.sign(&Subject {
            version: &version,
            platform: &platform(),
            kind: signed,
            sha256: &sha256,
        });
        let feed = Feed {
            schema: 1,
            releases: vec![
                Release {
                    version,
                    date: Some("2026-11-24".into()),
                    notes: "## New\n- Updates".into(),
                    notes_url: None,
                    assets: vec![Asset {
                        platform: platform(),
                        kind,
                        url: format!("files/{FILE_NAME}"),
                        size,
                        sha256,
                        signature,
                    }],
                },
                Release {
                    version: "0.28.0".parse().expect("a version"),
                    date: None,
                    notes: String::new(),
                    notes_url: None,
                    assets: vec![],
                },
            ],
        };
        self.server.serve(
            "feed.json",
            Served::new(serde_json::to_vec(&feed).expect("a feed")),
        );
        self.server.serve(&format!("files/{FILE_NAME}"), served);
    }

    fn updater(&self, current: &str, key: bool) -> Updater {
        self.updater_of(Flavor::Installed, current, key)
    }

    fn updater_of(&self, flavor: Flavor, current: &str, key: bool) -> Updater {
        Updater::new(Config {
            feed_url: self.server.url("feed.json"),
            channel: Channel::Stable,
            current: current.parse().expect("a version"),
            flavor,
            key: key.then(|| self.keys.public()),
        })
    }

    fn downloads(&self) -> &Path {
        self.dir.path()
    }
}

fn never() -> AtomicBool {
    AtomicBool::new(false)
}

fn fetch(fixture: &Fixture, updater: &Updater) -> Result<Downloaded, Error> {
    let update = updater.check().expect("a feed").expect("a newer release");
    updater.download(&update, fixture.downloads(), &never(), |_| {})
}

#[test]
fn an_older_copy_is_offered_the_newer_release_with_its_notes() {
    let fixture = Fixture::new();
    let update = fixture
        .updater("0.28.0", true)
        .check()
        .expect("a feed")
        .expect("an update");
    assert_eq!(update.release.version.to_string(), "0.29.0");
    assert!(update.release.notes.contains("Updates"));
    let asset = update.asset.expect("a file");
    assert_eq!(asset.url, fixture.server.url(&format!("files/{FILE_NAME}")));
}

#[test]
fn an_up_to_date_copy_is_offered_nothing() {
    let fixture = Fixture::new();
    assert_eq!(
        fixture.updater("0.29.0", true).check().expect("a feed"),
        None
    );
    assert_eq!(
        fixture.updater("1.0.0", true).check().expect("a feed"),
        None
    );
}

#[test]
fn a_feed_that_is_missing_or_wrong_is_an_error() {
    let fixture = Fixture::new();
    fixture
        .server
        .serve("feed.json", Served::new(b"not json".to_vec()));
    assert!(matches!(
        fixture.updater("0.1.0", true).check(),
        Err(Error::Feed(_))
    ));
    let updater = Updater::new(Config {
        feed_url: fixture.server.url("missing.json"),
        channel: Channel::Stable,
        current: Version::new(0, 1, 0),
        flavor: Flavor::Installed,
        key: None,
    });
    assert!(matches!(updater.check(), Err(Error::Network(_))));
}

#[test]
fn a_feed_over_plain_http_to_another_machine_is_refused() {
    let updater = Updater::new(Config {
        feed_url: "http://updates.example.org/feed.json".into(),
        channel: Channel::Stable,
        current: Version::new(0, 1, 0),
        flavor: Flavor::Installed,
        key: None,
    });
    assert!(matches!(updater.check(), Err(Error::Url(_))));
}

#[test]
fn a_download_is_checked_and_kept() {
    let fixture = Fixture::new();
    let downloaded = fetch(&fixture, &fixture.updater("0.28.0", true)).expect("a download");
    assert_eq!(downloaded.kind, AssetKind::Installer);
    assert_eq!(downloaded.version.to_string(), "0.29.0");
    assert_eq!(fs::read(&downloaded.path).expect("the file"), fixture.body);
    assert!(downloaded.path.ends_with(format!("0.29.0/{FILE_NAME}")));
    assert!(
        !downloaded
            .path
            .with_file_name(format!("{FILE_NAME}.part"))
            .exists()
    );
}

/// A copy of each flavor is offered the kind of file that suits it, and only that.
#[test]
fn a_copy_is_offered_the_kind_of_file_that_suits_how_it_was_installed() {
    let fixture = Fixture::new();
    let cases: [(AssetKind, &[Flavor]); 3] = [
        (
            AssetKind::Archive,
            &[Flavor::Archive, Flavor::Manual(AssetKind::Archive)],
        ),
        (AssetKind::Package, &[Flavor::Manual(AssetKind::Package)]),
        (
            AssetKind::Bundle,
            &[Flavor::Bundle, Flavor::Manual(AssetKind::Bundle)],
        ),
    ];
    for (kind, flavors) in cases {
        fixture.publish_as(kind, &fixture.body, Served::new(fixture.body.clone()));
        for flavor in flavors {
            let update = fixture
                .updater_of(*flavor, "0.28.0", true)
                .check()
                .expect("a feed")
                .expect("an update");
            assert_eq!(update.asset.map(|asset| asset.kind), Some(kind));
        }
        // A copy that is installed another way has no file in this release.
        let other = fixture
            .updater_of(Flavor::Portable, "0.28.0", true)
            .check()
            .expect("a feed")
            .expect("an update");
        assert_eq!(other.asset, None, "{kind}");
    }
}

/// What a copy that is handed its update downloads is checked like any other, and comes
/// with the command that installs it.
#[test]
fn a_package_is_downloaded_checked_and_comes_with_its_command() {
    let fixture = Fixture::new();
    fixture.publish_as(
        AssetKind::Package,
        &fixture.body,
        Served::new(fixture.body.clone()),
    );
    let updater = fixture.updater_of(Flavor::Manual(AssetKind::Package), "0.28.0", true);
    let downloaded = fetch(&fixture, &updater).expect("a download");
    assert_eq!(downloaded.kind, AssetKind::Package);
    assert_eq!(fs::read(&downloaded.path).expect("the file"), fixture.body);
    let command = downloaded.install_command().expect("a command");
    assert!(command.starts_with("sudo apt install "), "{command}");
    assert!(command.contains(FILE_NAME), "{command}");
}

/// The signature covers the kind: a file listed as another kind than it was signed as is
/// refused, so a package cannot be passed off as an archive.
#[test]
fn a_file_cannot_be_passed_off_as_another_kind() {
    let fixture = Fixture::new();
    fixture.publish_signed(
        AssetKind::Installer,
        AssetKind::Package,
        &fixture.body,
        Served::new(fixture.body.clone()),
    );
    let updater = fixture.updater_of(Flavor::Manual(AssetKind::Package), "0.28.0", true);
    assert!(matches!(fetch(&fixture, &updater), Err(Error::Signature)));
}

#[test]
fn progress_is_reported_up_to_the_whole_file() {
    let fixture = Fixture::new();
    let updater = fixture.updater("0.28.0", true);
    let update = updater.check().expect("a feed").expect("an update");
    let mut last = None;
    updater
        .download(&update, fixture.downloads(), &never(), |progress| {
            last = Some(progress);
        })
        .expect("a download");
    let last = last.expect("progress");
    assert_eq!(last.received, last.total);
    assert_eq!(last.total, fixture.body.len() as u64);
}

#[test]
fn a_download_that_stops_goes_on_where_it_stopped() {
    let fixture = Fixture::new();
    fixture.server.serve(
        &format!("files/{FILE_NAME}"),
        Served::new(fixture.body.clone()).cut_after(70_000),
    );
    let updater = fixture.updater("0.28.0", true);
    let update = updater.check().expect("a feed").expect("an update");
    let stopped = updater.download(&update, fixture.downloads(), &never(), |_| {});
    let Err(Error::Incomplete { received, expected }) = stopped else {
        panic!("the download should stop: {stopped:?}");
    };
    assert_eq!((received, expected), (70_000, fixture.body.len() as u64));

    // The connection is cut once; the next try asks for the rest.
    let downloaded = updater
        .download(&update, fixture.downloads(), &never(), |_| {})
        .expect("a resumed download");
    assert_eq!(fs::read(&downloaded.path).expect("the file"), fixture.body);
    let ranges: Vec<_> = fixture
        .server
        .requests()
        .into_iter()
        .filter(|request| request.path.ends_with(FILE_NAME))
        .map(|request| request.range)
        .collect();
    assert_eq!(ranges, [None, Some("bytes=70000-".to_owned())]);
}

#[test]
fn a_server_without_ranges_has_the_file_sent_again_whole() {
    let fixture = Fixture::new();
    fixture.server.serve(
        &format!("files/{FILE_NAME}"),
        Served::new(fixture.body.clone())
            .without_ranges()
            .cut_after(1000),
    );
    let updater = fixture.updater("0.28.0", true);
    let update = updater.check().expect("a feed").expect("an update");
    assert!(
        updater
            .download(&update, fixture.downloads(), &never(), |_| {})
            .is_err()
    );
    let downloaded = updater
        .download(&update, fixture.downloads(), &never(), |_| {})
        .expect("a download from the start");
    assert_eq!(fs::read(&downloaded.path).expect("the file"), fixture.body);
}

#[test]
fn a_partial_file_longer_than_the_release_starts_over() {
    let fixture = Fixture::new();
    let updater = fixture.updater("0.28.0", true);
    let update = updater.check().expect("a feed").expect("an update");
    let folder = fixture.downloads().join("0.29.0");
    fs::create_dir_all(&folder).expect("a folder");
    fs::write(
        folder.join(format!("{FILE_NAME}.part")),
        vec![0_u8; fixture.body.len() + 5],
    )
    .expect("a partial file");
    let downloaded = updater
        .download(&update, fixture.downloads(), &never(), |_| {})
        .expect("a download");
    assert_eq!(fs::read(&downloaded.path).expect("the file"), fixture.body);
}

#[test]
fn a_file_that_was_downloaded_is_not_fetched_twice() {
    let fixture = Fixture::new();
    let updater = fixture.updater("0.28.0", true);
    fetch(&fixture, &updater).expect("a download");
    let before = fixture.server.requests().len();
    fetch(&fixture, &updater).expect("the kept download");
    let after = fixture.server.requests();
    // The feed was asked again; the file was not.
    assert_eq!(after.len(), before + 1);
    assert!(
        after
            .last()
            .is_some_and(|request| request.path == "/feed.json")
    );
}

#[test]
fn a_file_that_is_not_the_one_in_the_feed_is_rejected() {
    let fixture = Fixture::new();
    let mut tampered = fixture.body.clone();
    tampered[1234] ^= 0xff;
    fixture
        .server
        .serve(&format!("files/{FILE_NAME}"), Served::new(tampered));
    let outcome = fetch(&fixture, &fixture.updater("0.28.0", true));
    assert!(matches!(outcome, Err(Error::Digest { .. })), "{outcome:?}");
    assert!(
        !fixture
            .downloads()
            .join("0.29.0")
            .join(format!("{FILE_NAME}.part"))
            .exists(),
        "a wrong file is not kept for resuming"
    );
}

#[test]
fn a_file_signed_by_someone_else_is_rejected() {
    let fixture = Fixture::new();
    let intruder = Fixture::new();
    // The feed and the file are consistent, but the key is not ours.
    intruder.publish(&intruder.body, Served::new(intruder.body.clone()));
    let updater = Updater::new(Config {
        feed_url: intruder.server.url("feed.json"),
        channel: Channel::Stable,
        current: Version::new(0, 28, 0),
        flavor: Flavor::Installed,
        key: Some(fixture.keys.public()),
    });
    let update = updater.check().expect("a feed").expect("an update");
    let outcome = updater.download(&update, intruder.downloads(), &never(), |_| {});
    assert!(matches!(outcome, Err(Error::Signature)), "{outcome:?}");
}

#[test]
fn a_build_without_a_key_installs_nothing() {
    let fixture = Fixture::new();
    let outcome = fetch(&fixture, &fixture.updater("0.28.0", false));
    assert!(matches!(outcome, Err(Error::NoKey)), "{outcome:?}");
    assert!(
        fixture
            .server
            .requests()
            .iter()
            .all(|request| !request.path.ends_with(FILE_NAME)),
        "nothing is downloaded that cannot be trusted"
    );
}

#[test]
fn a_cancelled_download_keeps_what_arrived() {
    let fixture = Fixture::new();
    let updater = fixture.updater("0.28.0", true);
    let update = updater.check().expect("a feed").expect("an update");
    let cancel = AtomicBool::new(false);
    let outcome = updater.download(&update, fixture.downloads(), &cancel, |progress| {
        if progress.received > 30_000 {
            cancel.store(true, Ordering::Relaxed);
        }
    });
    assert!(matches!(outcome, Err(Error::Cancelled)), "{outcome:?}");
    let part = fixture
        .downloads()
        .join("0.29.0")
        .join(format!("{FILE_NAME}.part"));
    let kept = fs::metadata(&part).expect("a partial file").len();
    assert!(kept > 30_000 && kept < fixture.body.len() as u64);
}

/// A file is checked again when it is used, not only when it arrived: whatever
/// replaced it in between is not run.
#[test]
fn a_file_that_changed_after_the_download_is_not_applied() {
    let fixture = Fixture::new();
    let downloaded = fetch(&fixture, &fixture.updater("0.28.0", true)).expect("a download");
    fs::write(&downloaded.path, b"something else").expect("a replaced file");
    let exe = fixture.downloads().join("vireo");
    let outcome = downloaded.apply(&Install::from_command_line(exe, None));
    assert!(matches!(outcome, Err(Error::Digest { .. })), "{outcome:?}");
}

#[test]
fn a_file_larger_than_an_update_may_be_is_not_downloaded() {
    let fixture = Fixture::new();
    fixture.publish_sized(
        AssetKind::Installer,
        AssetKind::Installer,
        &fixture.body,
        u64::MAX,
        Served::new(fixture.body.clone()),
    );
    let outcome = fetch(&fixture, &fixture.updater("0.28.0", true));
    assert!(matches!(outcome, Err(Error::Feed(_))), "{outcome:?}");
    assert!(
        fixture
            .server
            .requests()
            .iter()
            .all(|request| !request.path.ends_with(FILE_NAME)),
        "nothing is asked for that could not be kept"
    );
}

#[test]
fn a_redirect_to_the_same_server_is_followed() {
    let fixture = Fixture::new();
    fixture.server.serve(
        "moved.json",
        Served::redirect(&fixture.server.url("feed.json")),
    );
    let updater = Updater::new(Config {
        feed_url: fixture.server.url("moved.json"),
        channel: Channel::Stable,
        current: Version::new(0, 28, 0),
        flavor: Flavor::Installed,
        key: None,
    });
    assert!(updater.check().expect("a feed").is_some());
}

#[test]
fn a_redirect_to_an_insecure_address_is_not_followed() {
    let fixture = Fixture::new();
    fixture.server.serve(
        "moved.json",
        Served::redirect("http://updates.example.org/feed.json"),
    );
    let updater = Updater::new(Config {
        feed_url: fixture.server.url("moved.json"),
        channel: Channel::Stable,
        current: Version::new(0, 28, 0),
        flavor: Flavor::Installed,
        key: None,
    });
    assert!(matches!(updater.check(), Err(Error::Url(_))));
}

#[test]
fn a_redirect_that_never_ends_is_given_up() {
    let fixture = Fixture::new();
    fixture.server.serve(
        "loop.json",
        Served::redirect(&fixture.server.url("loop.json")),
    );
    let updater = Updater::new(Config {
        feed_url: fixture.server.url("loop.json"),
        channel: Channel::Stable,
        current: Version::new(0, 28, 0),
        flavor: Flavor::Installed,
        key: None,
    });
    assert!(matches!(updater.check(), Err(Error::Network(_))));
}

/// The password of the feed's address is the person's secret; an error that
/// ends up in a log or on screen does not have it.
#[test]
fn an_error_does_not_tell_the_password_of_the_feed() {
    let fixture = Fixture::new();
    let address =
        fixture
            .server
            .url("missing.json")
            .replacen("http://", "http://reader:hunter2@", 1);
    let updater = Updater::new(Config {
        feed_url: address,
        channel: Channel::Stable,
        current: Version::new(0, 28, 0),
        flavor: Flavor::Installed,
        key: None,
    });
    let error = updater.check().expect_err("a missing feed").to_string();
    assert!(error.contains("404"), "{error}");
    assert!(!error.contains("hunter2"), "{error}");
}

#[cfg(unix)]
#[test]
fn the_download_folder_is_closed_to_other_users() {
    use std::os::unix::fs::PermissionsExt as _;
    let fixture = Fixture::new();
    fs::set_permissions(fixture.downloads(), fs::Permissions::from_mode(0o755)).expect("a mode");
    let downloaded = fetch(&fixture, &fixture.updater("0.28.0", true)).expect("a download");
    for folder in [
        fixture.downloads(),
        downloaded.path.parent().expect("a folder"),
    ] {
        let mode = fs::metadata(folder).expect("a folder").permissions().mode();
        assert_eq!(mode & 0o077, 0, "{}", folder.display());
    }
}

#[cfg(unix)]
#[test]
fn a_link_in_place_of_the_version_folder_is_refused() {
    let fixture = Fixture::new();
    let elsewhere = fixture.downloads().join("elsewhere");
    fs::create_dir(&elsewhere).expect("a folder");
    std::os::unix::fs::symlink(&elsewhere, fixture.downloads().join("0.29.0")).expect("a link");
    let outcome = fetch(&fixture, &fixture.updater("0.28.0", true));
    assert!(matches!(outcome, Err(Error::Unsupported(_))), "{outcome:?}");
    assert_eq!(fs::read_dir(&elsewhere).expect("a folder").count(), 0);
}
