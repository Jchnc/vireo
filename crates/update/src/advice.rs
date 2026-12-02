//! What to tell a person whose copy of Vireo does not update itself, in the
//! words a window and `vireo update` both use.

use std::path::Path;

use crate::feed::{AssetKind, Update};
use crate::install::{Flavor, is_translocated};

/// Why `flavor` leaves an `update` to the person, and what they can do about
/// it. For the copies that do install an update themselves it says why this
/// one cannot be.
pub fn why_not_automatic(flavor: Flavor, update: &Update, exe: &Path) -> String {
    if flavor == Flavor::Misplaced {
        return misplaced(exe).to_owned();
    }
    if flavor.asset_kind().is_some() && update.asset.is_none() {
        return "The release has no download for this computer yet. See its notes.".to_owned();
    }
    if cfg!(windows) {
        "This copy was not installed by Vireo's installer, so it does not update itself."
    } else if cfg!(target_os = "macos") {
        "This copy is not an installed application, so it does not update itself: download the new version from its release page."
    } else {
        "This copy was not put in place by Vireo's install script or its package, so it does not update itself: download the new version from its release page."
    }
    .to_owned()
}

/// What to do about a macOS application that cannot update itself where it is.
fn misplaced(exe: &Path) -> &'static str {
    if is_translocated(exe) {
        "macOS is running Vireo from a temporary place, because it was opened straight from where it was downloaded. Drag it to your Applications folder and open it from there, once; after that it updates itself."
    } else {
        "Vireo is in a folder you may not change, so it cannot replace itself there. Drag it to your Applications folder, or any folder of yours, and open it from there, once; after that it updates itself."
    }
}

/// What to do with a download that the person installs, once it is checked.
pub fn manual_steps(kind: AssetKind) -> &'static str {
    match kind {
        AssetKind::Package => {
            "Vireo has no way to ask your system for the right to install it here. Run the command that Copy Command puts on the clipboard in a terminal, then start Vireo again."
        }
        AssetKind::Archive => {
            "Install it with the command that Copy Command puts on the clipboard, then start Vireo again."
        }
        AssetKind::Installer | AssetKind::Portable | AssetKind::Bundle => {
            "Install it, then start Vireo again."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::{Asset, Release};

    fn update(asset: bool) -> Update {
        Update {
            release: Release {
                version: "0.30.0".parse().expect("a version"),
                date: None,
                notes: String::new(),
                notes_url: None,
                assets: Vec::new(),
            },
            asset: asset.then(|| Asset {
                platform: "linux-x86_64".into(),
                kind: AssetKind::Package,
                url: "https://updates.example.org/vireo.deb".into(),
                size: 1,
                sha256: "00".into(),
                signature: "00".into(),
            }),
        }
    }

    #[test]
    fn a_missing_download_is_not_blamed_on_the_copy() {
        let exe = Path::new("/usr/bin/vireo");
        let manual = Flavor::Manual(AssetKind::Package);
        assert!(why_not_automatic(manual, &update(false), exe).contains("no download"));
        assert!(!why_not_automatic(manual, &update(true), exe).contains("no download"));
        assert!(
            why_not_automatic(Flavor::Unmanaged, &update(false), exe).contains("does not update")
        );
    }

    #[test]
    fn a_misplaced_application_is_told_to_move_once() {
        let moved =
            |exe: &str| why_not_automatic(Flavor::Misplaced, &update(false), Path::new(exe));
        let temporary =
            moved("/private/var/folders/x/T/AppTranslocation/6B/d/Vireo.app/Contents/MacOS/vireo");
        assert!(temporary.contains("temporary place"), "{temporary}");
        assert!(temporary.contains("Applications"), "{temporary}");
        let readonly = moved("/Volumes/Vireo/Vireo.app/Contents/MacOS/vireo");
        assert!(readonly.contains("folder you may not change"), "{readonly}");
        assert!(!readonly.contains("reinstall"), "{readonly}");
    }

    #[test]
    fn what_the_person_installs_is_told_how() {
        assert!(manual_steps(AssetKind::Package).contains("Copy Command"));
        assert!(manual_steps(AssetKind::Archive).contains("Copy Command"));
    }
}
