//! Where a request of a tab is saved, whether it has changed since, and what of it is kept for
//! the next start.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use vireo_chirp::collection::At;
use vireo_chirp::{Request, secrets};
use vireo_ui::gpui::{App, Context, Window};

use super::view::{ChirpView, Origin};

/// Where a request is saved: a request of a `.http` file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SavedAs {
    /// The file.
    pub path: PathBuf,
    /// The title that names the request in the file, when it has one.
    #[serde(default)]
    pub title: Option<String>,
    /// The line its request line was on when it was found, which names a request without a
    /// title.
    #[serde(default)]
    pub line: usize,
}

impl SavedAs {
    /// Which request of the file this is.
    pub(crate) fn at(&self) -> At<'_> {
        At {
            title: self.title.as_deref(),
            line: self.line,
        }
    }

    /// What the request is called in the file, when it has a name.
    pub(crate) fn name(&self) -> Option<&str> {
        self.title.as_deref()
    }
}

/// What a request tab keeps of itself between runs: the request as it is now, the one last
/// saved, and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    /// The request as the fields describe it.
    pub request: Request,
    /// The request as it was when it was saved or opened, to tell whether it changed.
    pub baseline: Request,
    /// Where it is saved.
    #[serde(default)]
    pub saved_as: Option<SavedAs>,
    /// The name the tab was given.
    #[serde(default)]
    pub title: Option<String>,
    /// The ids of the values that stand as placeholders in `baseline` only in a written copy: the
    /// request was marked after the file was read, so the file still has them in plain text, and
    /// the copy kept for the next start has them in the keychain like the request.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<String>,
}

impl Snapshot {
    /// The two requests, which hold the same kinds of secret.
    fn requests_mut(&mut self) -> [&mut Request; 2] {
        [&mut self.request, &mut self.baseline]
    }

    /// Replaces the secrets of the requests by what `keep` says stands for them, so that a file
    /// the snapshot is written to has none. The values the request has marked, which `secret_of`
    /// gives by id, are taken out of the baseline too: it is the request as the file had it, and
    /// has them in plain text until the request is saved.
    pub(crate) fn conceal(
        &mut self,
        keep: &mut impl FnMut(&str) -> Option<String>,
        secret_of: &mut impl FnMut(&str) -> Option<String>,
    ) {
        for request in self.requests_mut() {
            secrets::conceal(request, keep);
        }
        let marks = secrets::marks(&self.request, secret_of);
        self.hidden = secrets::hide(&mut self.baseline, &marks);
    }

    /// Puts back the secrets of the requests that `lookup` knows by id.
    pub(crate) fn reveal(&mut self, lookup: &mut impl FnMut(&str) -> Option<String>) {
        for request in self.requests_mut() {
            secrets::reveal(request, lookup);
        }
        let hidden = std::mem::take(&mut self.hidden);
        secrets::show(&mut self.baseline, &hidden, lookup);
    }

    /// The ids of the secrets the placeholders of the requests stand for.
    pub(crate) fn secret_ids(&self) -> Vec<String> {
        let mut ids = secrets::ids(&self.request);
        ids.extend(secrets::ids(&self.baseline));
        ids
    }

    /// Whether a request holds a secret in plain text.
    pub(crate) fn holds_secret(&self) -> bool {
        secrets::holds_secret(&self.request) || secrets::holds_secret(&self.baseline)
    }
}

impl ChirpView {
    /// Whether the request differs from the one that was saved or opened: what the dot of the
    /// tab tells. It is worked out again only after something was edited.
    pub(crate) fn is_dirty(&self, cx: &App) -> bool {
        if let Some((revision, dirty)) = self.dirty.get()
            && revision == self.revision
        {
            return dirty;
        }
        let dirty = self.collected(cx).to_request() != self.baseline;
        self.dirty.set(Some((self.revision, dirty)));
        dirty
    }

    /// Notes that something was edited, so the dot of the tab and the tab itself follow.
    pub(super) fn edited(&mut self, cx: &mut Context<Self>) {
        self.revision += 1;
        cx.notify();
    }

    /// Takes the request as it is now for the one that is saved.
    pub(crate) fn mark_clean(&mut self, cx: &mut Context<Self>) {
        self.baseline = self.collected(cx).to_request();
        self.dirty.set(None);
        cx.notify();
    }

    /// Notes where the request is saved and under what name, so that saving again writes to the
    /// same place, and that it has not changed since.
    pub(crate) fn saved(&mut self, saved_as: SavedAs, cx: &mut Context<Self>) {
        if let Some(name) = saved_as.name() {
            self.title = Some(name.to_owned());
        }
        self.saved_as = Some(saved_as);
        self.mark_clean(cx);
    }

    /// Points the tab at the place its request is saved in now, because the request or its
    /// file was renamed or moved. What was changed in the tab since stays changed.
    pub(crate) fn rebind(&mut self, saved_as: Option<SavedAs>, cx: &mut Context<Self>) {
        if let Some(name) = saved_as.as_ref().and_then(SavedAs::name)
            && self.title.is_some()
        {
            self.title = Some(name.to_owned());
        }
        self.saved_as = saved_as;
        cx.notify();
    }

    /// Where the request is saved, when it is.
    pub(crate) fn saved_as(&self) -> Option<&SavedAs> {
        self.saved_as.as_ref()
    }

    /// What the tab keeps for the next start.
    pub(crate) fn snapshot(&self, cx: &App) -> Snapshot {
        Snapshot {
            request: self.collected(cx).to_request(),
            baseline: self.baseline.clone(),
            saved_as: self.saved_as.clone(),
            title: self.title.clone(),
            hidden: Vec::new(),
        }
    }

    /// Puts back what [`Self::snapshot`] kept. `origin` is the request of the file it is saved
    /// in, read again, whose variables the request is sent with.
    pub(crate) fn restore(
        &mut self,
        snapshot: &Snapshot,
        origin: Option<Origin>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.load(
            &snapshot.request,
            origin,
            snapshot.title.clone(),
            window,
            cx,
        );
        self.saved_as.clone_from(&snapshot.saved_as);
        self.baseline.clone_from(&snapshot.baseline);
        self.dirty.set(None);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_found_by_its_title_or_by_its_line() {
        let named = SavedAs {
            path: PathBuf::from("a.http"),
            title: Some("list".to_owned()),
            line: 7,
        };
        assert_eq!(named.at().title, Some("list"));
        assert_eq!(named.name(), Some("list"));
        let bare = SavedAs {
            title: None,
            ..named
        };
        assert_eq!(bare.at().title, None);
        assert_eq!(bare.at().line, 7);
        assert_eq!(bare.name(), None);
    }

    #[test]
    fn a_saved_request_gets_the_variables_of_its_file_back() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("tides.http");
        let text = "@api = http://localhost:8080/api

### Tides
# @name tides
GET {{api}}/tides

### Bare
GET {{api}}/bare
";
        std::fs::write(&path, text).expect("written");
        let titled = SavedAs {
            path: path.clone(),
            title: Some("Tides".to_owned()),
            line: 0,
        };
        let origin = Origin::of_saved(&titled).expect("found by its title");
        assert_eq!(origin.file, path);
        assert_eq!(origin.name.as_deref(), Some("tides"));
        assert_eq!(
            origin.variables,
            vec![("api".to_owned(), "http://localhost:8080/api".to_owned())]
        );
        // Another request of the file is found by its own title, with its own key.
        let bare = SavedAs {
            title: Some("Bare".to_owned()),
            ..titled.clone()
        };
        let other = Origin::of_saved(&bare).expect("found");
        assert_eq!(other.key, "request:Bare");
        assert_eq!(other.name, None);
        // A request the file no longer has, or a file that is gone, gives nothing.
        let gone = SavedAs {
            title: Some("Removed".to_owned()),
            ..titled.clone()
        };
        assert_eq!(Origin::of_saved(&gone), None);
        let missing = SavedAs {
            path: folder.path().join("missing.http"),
            ..titled
        };
        assert_eq!(Origin::of_saved(&missing), None);
    }

    #[test]
    fn a_snapshot_is_written_without_its_secrets_and_gets_them_back() {
        let mut request = Request::get("https://api.test/x?api_key=abc");
        request
            .headers
            .push(vireo_chirp::Header::new("Authorization", "Bearer tok"));
        let mut snapshot = Snapshot {
            baseline: request.clone(),
            request,
            saved_as: None,
            title: None,
            hidden: Vec::new(),
        };
        let original = snapshot.clone();
        assert!(snapshot.holds_secret());

        let mut kept = Vec::new();
        snapshot.conceal(
            &mut |secret| {
                kept.push(secret.to_owned());
                Some(format!("s{}", kept.len()))
            },
            &mut |_| None,
        );
        assert!(!snapshot.holds_secret());
        let written = serde_json::to_string(&snapshot).unwrap();
        assert!(
            !written.contains("abc") && !written.contains("tok"),
            "{written}"
        );
        // The two requests are the same request, and so are what stands for them.
        assert_eq!(snapshot.secret_ids().len(), 4);

        snapshot.reveal(&mut |id| {
            let at: usize = id[1..].parse().ok()?;
            kept.get(at - 1).cloned()
        });
        assert_eq!(snapshot, original);
    }

    #[test]
    fn the_secrets_of_a_body_are_not_written_either() {
        let mut request = Request::get("https://api.test/login");
        request.method = "POST".to_owned();
        request.set_header("Content-Type", "application/json");
        request.body = r#"{"user": "ana", "password": "hunter2"}"#.to_owned();
        let mut snapshot = Snapshot {
            baseline: request.clone(),
            request,
            saved_as: None,
            title: None,
            hidden: Vec::new(),
        };
        let original = snapshot.clone();
        assert!(snapshot.holds_secret());
        let mut kept = Vec::new();
        snapshot.conceal(
            &mut |secret| {
                kept.push(secret.to_owned());
                Some(format!("s{}", kept.len()))
            },
            &mut |_| None,
        );
        let written = serde_json::to_string(&snapshot).unwrap();
        assert!(!written.contains("hunter2"), "{written}");
        assert!(
            written.contains("ana"),
            "the rest of the body stays readable"
        );
        snapshot.reveal(&mut |id| kept.get(id[1..].parse::<usize>().ok()? - 1).cloned());
        assert_eq!(snapshot, original);
    }

    #[test]
    fn a_snapshot_survives_the_file_it_is_kept_in() {
        let snapshot = Snapshot {
            request: Request::get("http://x/a"),
            baseline: Request::get("http://x/b"),
            saved_as: Some(SavedAs {
                path: PathBuf::from("api/users.http"),
                title: None,
                line: 3,
            }),
            title: None,
            hidden: Vec::new(),
        };
        let text = serde_json::to_string(&snapshot).unwrap();
        assert_eq!(serde_json::from_str::<Snapshot>(&text).unwrap(), snapshot);
        // What an older run did not write reads as nothing.
        let bare = r#"{"request":{},"baseline":{}}"#;
        let read: Snapshot = serde_json::from_str(bare).unwrap();
        assert_eq!(read.saved_as, None);
    }
}
