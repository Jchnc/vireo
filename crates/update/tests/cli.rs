//! `vireo update` against a web server inside the test: no network.

use std::fs;
use std::path::PathBuf;

use vireo_update::cli::{
    Context, Defaults, EXIT_AVAILABLE, EXIT_DONE, EXIT_FAILED, EXIT_MANUAL, EXIT_USAGE, execute,
};
use vireo_update::signature::Subject;
use vireo_update::testing::{Served, Server};
use vireo_update::{
    Asset, AssetKind, Channel, Feed, Flavor, KeyPair, Release, Version, platform, sha256_file,
};

const NEW: &str = "0.30.0";
const OLD: &str = "0.29.0";

/// A server that has a release of `NEW` signed by a key, as one file.
struct Fixture {
    server: Server,
    keys: KeyPair,
    dir: tempfile::TempDir,
    kind: AssetKind,
}

impl Fixture {
    /// A release whose file is `body`, of kind `kind`, signed by the key the
    /// copy trusts.
    fn new(kind: AssetKind, body: &[u8]) -> Self {
        let fixture = Self {
            server: Server::start(),
            keys: KeyPair::generate().expect("a key"),
            dir: tempfile::tempdir().expect("a folder"),
            kind,
        };
        fixture.publish(body, body, &fixture.keys);
        fixture
    }

    /// Lists `described` in the feed, signed by `signer`, and serves `served`.
    fn publish(&self, described: &[u8], served: &[u8], signer: &KeyPair) {
        let source = self.dir.path().join("described");
        fs::write(&source, described).expect("a file");
        let sha256 = sha256_file(&source).expect("a digest");
        let version: Version = NEW.parse().expect("a version");
        let signature = signer.sign(&Subject {
            version: &version,
            platform: &platform(),
            kind: self.kind,
            sha256: &sha256,
        });
        let feed = Feed {
            schema: 2,
            releases: vec![Release {
                version,
                date: None,
                notes: "## New".into(),
                notes_url: None,
                assets: vec![Asset {
                    platform: platform(),
                    kind: self.kind,
                    url: "files/vireo-update".into(),
                    size: described.len() as u64,
                    sha256,
                    signature,
                }],
            }],
        };
        self.server.serve(
            "feed-2.json",
            Served::new(serde_json::to_vec(&feed).expect("a feed")),
        );
        self.server
            .serve("files/vireo-update", Served::new(served.to_vec()));
    }

    fn context(&self, flavor: Flavor, current: &str, exe: PathBuf) -> Context {
        Context {
            defaults: Defaults {
                feed_url: self.server.url("feed-2.json"),
                channel: Channel::Stable,
                log: None,
            },
            flavor,
            key: Some(self.keys.public()),
            current: current.parse().expect("a version"),
            exe,
            downloads: self.dir.path().join("downloads"),
        }
    }
}

/// Runs `vireo update` with `args`; the code, what it said and what it complained of.
fn run(context: &Context, args: &[&str]) -> (i32, String, String) {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = execute(&args, context, &mut out, &mut err);
    (
        code,
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    )
}

fn fixture() -> Fixture {
    Fixture::new(AssetKind::Archive, b"the archive")
}

#[test]
fn an_up_to_date_copy_says_so() {
    let fixture = fixture();
    let context = fixture.context(Flavor::Archive, NEW, PathBuf::from("vireo"));
    let (code, out, _) = run(&context, &[]);
    assert_eq!(code, EXIT_DONE);
    assert!(out.contains("up to date"), "{out}");
}

#[test]
fn checking_only_reports_a_newer_version_without_downloading() {
    let fixture = fixture();
    let context = fixture.context(Flavor::Archive, OLD, PathBuf::from("vireo"));
    let (code, out, _) = run(&context, &["--check"]);
    assert_eq!(code, EXIT_AVAILABLE);
    assert!(out.contains("Vireo 0.30.0 is available"), "{out}");
    assert!(!context.downloads.exists(), "nothing was downloaded");
}

#[test]
fn a_copy_that_does_not_update_itself_is_told_what_to_do() {
    let fixture = fixture();
    let context = fixture.context(Flavor::Unmanaged, OLD, PathBuf::from("vireo"));
    let (code, _, err) = run(&context, &[]);
    assert_eq!(code, EXIT_MANUAL);
    assert!(err.contains("does not update itself"), "{err}");
    assert!(!context.downloads.exists());
}

#[test]
fn a_download_that_is_not_the_release_is_refused() {
    let fixture = fixture();
    let context = fixture.context(Flavor::Archive, OLD, PathBuf::from("vireo"));
    // The same size, one byte different.
    fixture.publish(b"the archive", b"the archivf", &fixture.keys);
    let (code, _, err) = run(&context, &[]);
    assert_eq!(code, EXIT_FAILED);
    assert!(err.contains("damaged"), "{err}");
    assert!(err.contains("as it was"), "{err}");
}

#[test]
fn a_release_signed_by_another_key_is_refused() {
    let fixture = fixture();
    let context = fixture.context(Flavor::Archive, OLD, PathBuf::from("vireo"));
    let intruder = KeyPair::generate().expect("a key");
    fixture.publish(b"the archive", b"the archive", &intruder);
    let (code, _, err) = run(&context, &[]);
    assert_eq!(code, EXIT_FAILED);
    assert!(err.contains("signature"), "{err}");
    let folder = context.downloads.join(NEW);
    let kept = fs::read_dir(&folder).map_or(0, Iterator::count);
    assert_eq!(kept, 0, "a file that was refused is not kept");
}

#[test]
fn a_feed_that_cannot_be_reached_is_a_failure_and_a_bad_command_line_is_not() {
    let fixture = fixture();
    let context = fixture.context(Flavor::Archive, OLD, PathBuf::from("vireo"));
    let (code, _, err) = run(
        &context,
        &["--feed-url", &fixture.server.url("missing.json")],
    );
    assert_eq!(code, EXIT_FAILED);
    assert!(err.contains("could not be reached"), "{err}");
    let (code, _, err) = run(&context, &["--frobnicate"]);
    assert_eq!(code, EXIT_USAGE);
    assert!(err.contains("Usage: vireo update"), "{err}");
    let (code, out, _) = run(&context, &["--help"]);
    assert_eq!(code, EXIT_DONE);
    assert!(out.contains("Exit codes"), "{out}");
}

#[test]
fn updates_that_are_turned_off_say_so() {
    let fixture = fixture();
    let mut context = fixture.context(Flavor::Archive, OLD, PathBuf::from("vireo"));
    context.defaults.channel = Channel::Off;
    let (code, _, err) = run(&context, &[]);
    assert_eq!(code, EXIT_FAILED);
    assert!(err.contains("update.channel"), "{err}");
    // Naming a channel is asking.
    let (code, _, _) = run(&context, &["--check", "--channel", "stable"]);
    assert_eq!(code, EXIT_AVAILABLE);
}

#[cfg(unix)]
mod installing {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    /// A program that says `version` when asked.
    fn program(version: &str) -> String {
        format!("#!/bin/sh\necho 'Vireo {version}'\n")
    }

    /// A `.tar.gz` that holds the program as the release's archive does.
    fn archive(version: &str) -> Vec<u8> {
        let text = program(version);
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        let mut header = tar::Header::new_gnu();
        header.set_size(text.len() as u64);
        header.set_mode(0o755);
        header.set_entry_type(tar::EntryType::Regular);
        tar.append_data(
            &mut header,
            "Vireo-0.30.0-x86_64-linux/vireo",
            text.as_bytes(),
        )
        .expect("an entry");
        tar.into_inner()
            .expect("an encoder")
            .finish()
            .expect("an archive")
    }

    /// A copy `install.sh` put in place: a program in a `bin` folder.
    fn installed(fixture: &Fixture) -> PathBuf {
        let exe = fixture.dir.path().join("prefix").join("bin").join("vireo");
        fs::create_dir_all(exe.parent().expect("a folder")).expect("a folder");
        fs::write(&exe, program(OLD)).expect("a program");
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).expect("a mode");
        exe
    }

    #[test]
    fn a_copy_that_install_sh_put_in_place_replaces_its_program() {
        let fixture = Fixture::new(AssetKind::Archive, &archive(NEW));
        let exe = installed(&fixture);
        let context = fixture.context(Flavor::Archive, OLD, exe.clone());
        let (code, out, err) = run(&context, &[]);
        assert_eq!(code, EXIT_DONE, "{out}{err}");
        assert!(out.contains("Vireo 0.30.0 is installed"), "{out}");
        assert_eq!(fs::read_to_string(&exe).expect("a program"), program(NEW));
        let mode = fs::metadata(&exe).expect("a file").permissions().mode();
        assert_eq!(mode & 0o111, 0o111, "it can be run");
        let beside: Vec<_> = fs::read_dir(exe.parent().expect("a folder"))
            .expect("a folder")
            .map(|entry| entry.expect("an entry").file_name())
            .collect();
        assert_eq!(beside, ["vireo"], "no backup or staging is left");
    }

    #[test]
    fn a_new_program_that_does_not_say_its_version_never_replaces_the_old() {
        // A release whose program is not the version it is released as.
        let fixture = Fixture::new(AssetKind::Archive, &archive("9.9.9"));
        let exe = installed(&fixture);
        let context = fixture.context(Flavor::Archive, OLD, exe.clone());
        let (code, _, err) = run(&context, &[]);
        assert_eq!(code, EXIT_FAILED, "{err}");
        assert!(err.contains("cannot be used"), "{err}");
        assert_eq!(fs::read_to_string(&exe).expect("a program"), program(OLD));
        let beside = fs::read_dir(exe.parent().expect("a folder"))
            .expect("a folder")
            .count();
        assert_eq!(beside, 1, "the staged files are gone");
    }
}
