//! Saving the requests of the window: where a request goes, the questions that find out, and what
//! the Requests view asks that needs an answer.

use std::path::{Path, PathBuf};

use vireo_chirp::{Request, collection};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, Context, Entity, SharedString, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use crate::chirp::{Ask, ChirpView, Hub, SavedAs, Target, title_of};
use crate::quick_input::{QuickInputOptions, QuickItem};

/// A place a request can be saved in, as the picker lists it.
struct Place {
    path: PathBuf,
    label: String,
    detail: String,
    icon: IconName,
}

impl Workspace {
    /// Saves `request`: where the tab keeps it already, unless `ask` says to choose again, and
    /// otherwise under a name and in a place that are asked for.
    pub(super) fn request_save(
        &mut self,
        view: &Entity<ChirpView>,
        request: Request,
        saved_as: Option<SavedAs>,
        ask: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_requests_root(cx);
        if let Some(to) = saved_as.filter(|_| !ask) {
            let task = self
                .requests
                .hub
                .update(cx, |_, cx| Hub::save_over(to.clone(), request, cx));
            let view = view.clone();
            cx.spawn_in(window, async move |this, cx| {
                let result = task.await;
                let _ = this.update_in(cx, |_, window, cx| match result {
                    Ok(path) => {
                        view.update(cx, |view, cx| view.saved(to, cx));
                        window.push_notification(Toast::file(&path).title("Request saved"), cx);
                    }
                    Err(error) => {
                        Self::request_failed(&error, "The request was not saved", window, cx);
                    }
                });
            })
            .detach();
            return;
        }
        let suggestion = title_of(&request);
        let view = view.clone();
        self.ask_text(
            "Save the request as",
            "A name for the request",
            suggestion,
            "Save",
            window,
            cx,
            move |this, title, window, cx| {
                this.ask_place(Some(view), title, request, window, cx);
            },
        );
    }

    /// Tells that something with the requests went wrong.
    fn request_failed(
        error: &std::io::Error,
        what: &'static str,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.push_notification(Toast::error(error.to_string()).title(what), cx);
    }

    /// Asks for a line of text, and calls `done` with it when it is not empty.
    #[expect(
        clippy::too_many_arguments,
        reason = "what the question says, one part each"
    )]
    fn ask_text(
        &mut self,
        title: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        initial: String,
        button: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let options = QuickInputOptions {
            title: Some(title.into()),
            placeholder: placeholder.into(),
            initial,
            plain: true,
            free_text: Some(button.into()),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, text, _, _, window, cx| {
            let text = text.trim().to_owned();
            if !text.is_empty() {
                done(this, text, window, cx);
            }
        });
    }

    /// The collections of the folder, as places to save to.
    fn places(&self, cx: &Context<Self>, except: Option<&Path>) -> Vec<Place> {
        self.requests
            .hub
            .read(cx)
            .collections
            .iter()
            .filter(|collection| except != Some(collection.path.as_path()))
            .map(|collection| Place {
                path: collection.path.clone(),
                label: collection.name.clone(),
                detail: collection
                    .relative
                    .rsplit_once('/')
                    .map(|(folder, _)| folder.to_owned())
                    .unwrap_or_default(),
                icon: match collection.source {
                    collection::Source::Saved => IconName::FolderOpen,
                    collection::Source::Project => IconName::FileCode,
                },
            })
            .collect()
    }

    /// The picker of a collection: those there are, a way to choose any file, and, when a
    /// folder is open, what is typed as the name of a new collection.
    fn place_options(
        &self,
        title: String,
        places: &[Place],
        choose_file: bool,
        cx: &Context<Self>,
    ) -> QuickInputOptions {
        let has_folder = self.requests.hub.read(cx).root.is_some();
        let mut items: Vec<QuickItem> = places
            .iter()
            .map(|place| QuickItem {
                icon: Some(place.icon),
                label: place.label.clone().into(),
                detail: place.detail.clone().into(),
                ..QuickItem::default()
            })
            .collect();
        if choose_file {
            items.push(QuickItem {
                icon: Some(IconName::File),
                label: "Choose another file…".into(),
                ..QuickItem::default()
            });
        }
        QuickInputOptions {
            title: Some(title.into()),
            placeholder: "A collection, or a name for a new one".into(),
            plain: true,
            items,
            free_text: has_folder.then(|| "New Collection".into()),
            ..QuickInputOptions::default()
        }
    }

    /// Asks which collection `request` is saved to, and writes it there under `title`.
    fn ask_place(
        &mut self,
        view: Option<Entity<ChirpView>>,
        title: String,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let places = self.places(cx, None);
        let options = self.place_options(format!("Save {title} to"), &places, true, cx);
        self.show_quick_input(
            options,
            window,
            cx,
            move |this, text, item, _, window, cx| {
                let target = match item {
                    Some(at) if at < places.len() => Target::File(places[at].path.clone()),
                    Some(_) => {
                        this.choose_file(view, title, request, window, cx);
                        return;
                    }
                    None => Target::Collection(text.trim().to_owned()),
                };
                this.save_to(view, target, title, request, window, cx);
            },
        );
    }

    /// Asks for a file to save to, as a dialog of the system does.
    fn choose_file(
        &mut self,
        view: Option<Entity<ChirpView>>,
        title: String,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let directory = self
            .requests_root(cx)
            .or_else(std::env::home_dir)
            .unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&directory, Some("requests.http"));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut path))) = chosen.await else {
                return;
            };
            if path.extension().is_none() {
                path.set_extension("http");
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.save_to(view, Target::File(path), title, request, window, cx);
            });
        })
        .detach();
    }

    /// Writes `request` into `target` as `title`, and tells `view` where it is saved.
    fn save_to(
        &mut self,
        view: Option<Entity<ChirpView>>,
        target: Target,
        title: String,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = self
            .requests
            .hub
            .update(cx, |hub, cx| hub.save(target, title.clone(), request, cx));
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |_, window, cx| match result {
                Ok(path) => {
                    if let Some(view) = view {
                        let saved_as = SavedAs {
                            path: path.clone(),
                            title: Some(title),
                            line: 0,
                        };
                        view.update(cx, |view, cx| view.saved(saved_as, cx));
                    }
                    window.push_notification(Toast::file(&path).title("Request saved"), cx);
                }
                Err(error) => Self::request_failed(&error, "The request was not saved", window, cx),
            });
        })
        .detach();
    }

    /// Does the editing of the files of the collections that `work` is, and calls `then` with
    /// what it brings; a failure is told.
    fn run_edit<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
        failed: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let task = self.requests.hub.update(cx, |_, cx| Hub::edit(work, cx));
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(done) => then(this, done, window, cx),
                Err(error) => Self::request_failed(&error, failed, window, cx),
            });
        })
        .detach();
    }

    /// Points the tabs that were saved as `from` at `to`, after the request was renamed or moved.
    fn rebind_requests(&self, from: &SavedAs, to: &SavedAs, cx: &mut Context<Self>) {
        for tab in &self.requests.tabs {
            let bound = tab.view.read(cx).saved_as() == Some(from);
            if bound {
                tab.view
                    .update(cx, |view, cx| view.rebind(Some(to.clone()), cx));
            }
        }
    }

    // ---- What the Requests view asks --------------------------------------------------------

    /// Answers what the Requests view cannot do without a name or a place.
    pub(super) fn request_ask(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_requests_root(cx);
        match ask {
            Ask::NewCollection => self.ask_new_collection(window, cx),
            Ask::NewIn(path) => self.ask_new_in(path, window, cx),
            Ask::Rename(from) => self.ask_rename(from, window, cx),
            Ask::RenameCollection(path) => self.ask_rename_collection(path, window, cx),
            Ask::MoveTo(from) => self.ask_move(from, window, cx),
            Ask::SaveFromHistory(request) => {
                let suggestion = title_of(&request);
                self.ask_text(
                    "Save the request as",
                    "A name for the request",
                    suggestion,
                    "Save",
                    window,
                    cx,
                    move |this, title, window, cx| this.ask_place(None, title, request, window, cx),
                );
            }
        }
    }

    fn ask_new_collection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.requests_root(cx).is_none() {
            window.push_notification(
                Toast::info("Open a folder first: collections are kept in it, as .http files."),
                cx,
            );
            return;
        }
        self.ask_text(
            "New collection",
            "A name for the collection",
            String::new(),
            "Create",
            window,
            cx,
            |this, name, window, cx| {
                let task = this
                    .requests
                    .hub
                    .update(cx, |hub, cx| hub.create_collection(name, cx));
                cx.spawn_in(window, async move |_, cx| {
                    let result = task.await;
                    let _ = cx.update(|window, cx| match result {
                        Ok(path) => window
                            .push_notification(Toast::file(&path).title("Collection created"), cx),
                        Err(error) => {
                            Self::request_failed(&error, "The collection was not made", window, cx);
                        }
                    });
                })
                .detach();
            },
        );
    }

    /// A new request in the collection at `path`: it is named first, and shows in a tab, which
    /// writes it to the file when it is saved.
    fn ask_new_in(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.ask_text(
            format!("New request in {name}"),
            "A name for the request",
            "New request".to_owned(),
            "Create",
            window,
            cx,
            move |this, title, window, cx| {
                let saved_as = SavedAs {
                    path,
                    title: Some(title.clone()),
                    line: 0,
                };
                this.open_request(
                    Some(crate::chirp::Opened {
                        request: Request::get(""),
                        origin: None,
                        title: Some(title),
                        saved_as: Some(saved_as),
                        send: false,
                    }),
                    window,
                    cx,
                );
            },
        );
    }

    fn ask_rename(&mut self, from: SavedAs, window: &mut Window, cx: &mut Context<Self>) {
        let current = from.name().unwrap_or_default().to_owned();
        self.ask_text(
            "Rename the request",
            "A name for the request",
            current,
            "Rename",
            window,
            cx,
            move |this, title, window, cx| {
                let (path, at_from) = (from.path.clone(), from.clone());
                let new = title.clone();
                this.run_edit(
                    move || collection::rename(&path, at_from.at(), &new),
                    "The request was not renamed",
                    window,
                    cx,
                    move |this, (), _, cx| {
                        let to = SavedAs {
                            title: Some(title),
                            ..from.clone()
                        };
                        this.rebind_requests(&from, &to, cx);
                    },
                );
            },
        );
    }

    fn ask_rename_collection(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.ask_text(
            "Rename the collection",
            "A name for the collection",
            current,
            "Rename",
            window,
            cx,
            move |this, name, window, cx| {
                let old = path.clone();
                this.run_edit(
                    move || collection::rename_collection(&path, &name),
                    "The collection was not renamed",
                    window,
                    cx,
                    move |this, new, _, cx| this.rebind_collection(&old, &new, cx),
                );
            },
        );
    }

    /// Points the tabs saved in the file `old` at the file `new`.
    fn rebind_collection(&self, old: &Path, new: &Path, cx: &mut Context<Self>) {
        for tab in &self.requests.tabs {
            let bound = tab
                .view
                .read(cx)
                .saved_as()
                .filter(|saved| saved.path == old)
                .cloned();
            if let Some(saved) = bound {
                let moved = SavedAs {
                    path: new.to_path_buf(),
                    ..saved
                };
                tab.view.update(cx, |view, cx| view.rebind(Some(moved), cx));
            }
        }
    }

    fn ask_move(&mut self, from: SavedAs, window: &mut Window, cx: &mut Context<Self>) {
        let places = self.places(cx, Some(&from.path));
        let options = self.place_options(
            format!("Move {} to", from.name().unwrap_or("the request")),
            &places,
            false,
            cx,
        );
        self.show_quick_input(
            options,
            window,
            cx,
            move |this, text, item, _, window, cx| {
                let to = match item.and_then(|at| places.get(at)) {
                    Some(place) => place.path.clone(),
                    None => match this.requests.hub.read(cx).path_of(text.trim()) {
                        Some(path) => path,
                        None => return,
                    },
                };
                let (source, at_from, target) = (from.path.clone(), from.clone(), to.clone());
                this.run_edit(
                    move || collection::move_to(&source, at_from.at(), &target),
                    "The request was not moved",
                    window,
                    cx,
                    move |this, title, _, cx| {
                        let moved = SavedAs {
                            path: to,
                            title: Some(title),
                            line: 0,
                        };
                        this.rebind_requests(&from, &moved, cx);
                    },
                );
            },
        );
    }
}
