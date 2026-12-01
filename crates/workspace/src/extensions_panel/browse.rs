//! The Browse side of the Extensions view: the pills that switch between what is installed and
//! what the registries offer, the categories, and the rows of the extensions that can be
//! installed.

use std::ops::Range;

use vireo_gallery::{Source, Trust};
use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, h_flex};
use vireo_ui::gpui::{
    AnyElement, App, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, img,
};
use vireo_ui::list::{ListRow, TabItem, TabShape};
use vireo_ui::loading::Spinner;
use vireo_ui::menu::{ContextMenuExt as _, Menu, MenuItem};
use vireo_ui::sidebar::{EmptyNote, EmptyState, LinkButton};
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::{crisp, zoomed};

use super::{ExtensionsEvent, ExtensionsPanel, IconSlot, Mode, Row, first_line};
use crate::extensions::gallery::{self, Entry, PAGE_PREFIX, Phase};

/// The height of every row of the Browse tab, headings and notes too, which the list needs to be
/// the same for all of them: the two lines of an extension and the room around them.
const BROWSE_ROW: f32 = 40.0;

/// The side of the tile an extension's icon sits in.
const ICON_TILE: f32 = 28.0;

impl ExtensionsPanel {
    /// Puts `row`, a heading or a note, in a slot as tall as an extension's row, at its bottom,
    /// so the lines of a list that has two-line rows stay evenly spaced.
    pub(super) fn browse_slot(row: impl IntoElement) -> AnyElement {
        div()
            .w_full()
            .h(crisp(BROWSE_ROW))
            .flex()
            .flex_col()
            .justify_end()
            .child(row)
            .into_any_element()
    }

    /// Starts fetching the icons of the extensions in `range` that have one and are not fetched
    /// yet. Each is fetched once, away from the interface thread, and the row shows it when it
    /// is there.
    pub(super) fn fetch_icons(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let wanted: Vec<String> = range
            .filter_map(|at| match self.rows.get(at)? {
                Row::Listed(entry)
                    if entry.listing.icon.is_some()
                        && matches!(entry.source, Source::Registry(_))
                        && !self.icons.contains_key(entry.id()) =>
                {
                    Some(entry.id().to_owned())
                }
                _ => None,
            })
            .collect();
        for id in wanted {
            self.icons.insert(id.clone(), IconSlot::Pending);
            let fetching = gallery::icon(&id, cx);
            cx.spawn(async move |this, cx| {
                let path = fetching.await;
                let _ = this.update(cx, |this, cx| {
                    this.icons
                        .insert(id, path.map_or(IconSlot::Missing, IconSlot::Ready));
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Forgets the icons that were fetched, so that the next rows in view fetch them again.
    pub(super) fn forget_icons(&mut self) {
        self.icons.clear();
    }

    /// The tile at the start of a row: the extension's own icon once it is fetched, or the glyph
    /// of its kind on a tint of the accent.
    fn icon_tile(&self, entry: &Entry, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let tile = div()
            .flex_none()
            .size(zoomed(ICON_TILE))
            .rounded(zoomed(7.0))
            .flex()
            .items_center()
            .justify_center();
        match self.icons.get(entry.id()) {
            Some(IconSlot::Ready(path)) => tile
                .child(img(path.clone()).size(zoomed(ICON_TILE - 2.0)))
                .into_any_element(),
            _ => tile
                .bg(theme.primary.opacity(0.12))
                .child(
                    Icon::new(category_icon(entry))
                        .size(zoomed(15.0))
                        .text_color(theme.primary),
                )
                .into_any_element(),
        }
    }

    /// The rows of the Browse tab: what the registries offer that answers the filter, the
    /// featured first when nothing is asked, and what went wrong with a registry at the end.
    pub(super) fn browse_rows(&self, query: &str, cx: &App) -> Vec<Row> {
        let entries = gallery::entries(query, self.category.as_deref(), cx);
        let mut rows = Vec::new();
        let plain = query.is_empty() && self.category.is_none();
        let (featured, rest): (Vec<Entry>, Vec<Entry>) = if plain {
            entries
                .into_iter()
                .partition(|entry| entry.listing.featured)
        } else {
            (Vec::new(), entries)
        };
        if !featured.is_empty() {
            rows.push(Row::Section {
                title: "Featured",
                count: featured.len(),
            });
            rows.extend(
                featured
                    .into_iter()
                    .map(|entry| Row::Listed(Box::new(entry))),
            );
        }
        if !rest.is_empty() {
            rows.push(Row::Section {
                title: if plain { "All extensions" } else { "Results" },
                count: rest.len(),
            });
            rows.extend(rest.into_iter().map(|entry| Row::Listed(Box::new(entry))));
        }
        if let Some(browse) = gallery::state(cx) {
            for registry in browse.registries.iter().filter(|registry| registry.offline) {
                rows.push(Row::Note(format!(
                    "{} could not be reached. Showing what was saved on the last visit.",
                    registry.name
                )));
            }
            for problem in &browse.problems {
                rows.push(Row::Note(format!(
                    "{}: {}",
                    problem.registry, problem.message
                )));
            }
        }
        rows
    }

    /// The pills that switch between what is installed and what can be installed, with the
    /// button that looks for updates at the end.
    pub(super) fn render_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let tab = |mode: Mode, label: String, id: &'static str| {
            let selected = self.mode == mode;
            TabItem::new(id)
                .shape(TabShape::Pill)
                .label(label)
                .selected(selected)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_mode(mode, window, cx);
                }))
        };
        let browsing = self.mode == Mode::Browse;
        let looking = gallery::state(cx).is_some_and(|browse| browse.phase == Phase::Loading);
        h_flex()
            .px_2()
            .pb_1()
            .gap_1()
            .items_center()
            .child(tab(
                Mode::Installed,
                "Installed".to_owned(),
                "extensions-tab-installed",
            ))
            .child(tab(
                Mode::Browse,
                "Browse".to_owned(),
                "extensions-tab-browse",
            ))
            .child(div().flex_1())
            .child(
                IconButton::new("extensions-check", IconName::RefreshCw)
                    .size(FieldSize::Small)
                    .tooltip(if browsing {
                        "Read the registries again"
                    } else {
                        "Check for updates"
                    })
                    .disabled(looking)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.forget_icons();
                        cx.emit(ExtensionsEvent::CheckUpdates);
                    })),
            )
            .into_any_element()
    }

    /// The categories to narrow the Browse tab to, as pills in one row that scrolls sideways
    /// when the sidebar is too narrow for all of them.
    pub(super) fn render_categories(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let categories = gallery::categories(cx);
        if categories.len() < 2 {
            return None;
        }
        let pill = |id: String, label: String, category: Option<String>| {
            let selected = self.category == category;
            div().flex_none().child(
                TabItem::new(SharedString::from(id))
                    .shape(TabShape::Pill)
                    .label(label)
                    .selected(selected)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.category.clone_from(&category);
                        this.changed(cx);
                    })),
            )
        };
        Some(
            h_flex()
                .id("extensions-categories")
                .px_2()
                .pb_1p5()
                .gap_1()
                .overflow_x_scroll()
                .child(pill(
                    "extensions-category-all".to_owned(),
                    "All".to_owned(),
                    None,
                ))
                .children(categories.into_iter().map(|(name, _)| {
                    pill(
                        format!("extensions-category-{name}"),
                        name.clone(),
                        Some(name),
                    )
                }))
                .into_any_element(),
        )
    }

    /// The line under the pills while the registries are read or when nothing matched.
    pub(super) fn render_browse_empty(
        &self,
        searching: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let looking = gallery::state(cx).is_none_or(|browse| browse.phase != Phase::Ready);
        if looking {
            return div()
                .p_4()
                .child(vireo_ui::loading::Loading::new("Reading the registries…"))
                .into_any_element();
        }
        if searching || self.category.is_some() {
            return EmptyState::new(IconName::SearchX, "Nothing matches")
                .hint("Try other words, or another category.")
                .action(
                    LinkButton::new("extensions-browse-clear", "Show everything")
                        .icon(IconName::X)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.category = None;
                            this.clear_filter_text(window, cx);
                        })),
                )
                .into_any_element();
        }
        EmptyState::new(IconName::Blocks, "No extensions to show")
            .hint("Add a registry in the settings to find more extensions.")
            .into_any_element()
    }

    /// A line of text that is not an extension: a registry that could not be read. It is one
    /// line, cut off, and says all of it on hover.
    pub(super) fn render_note(&self, at: usize, text: &str) -> AnyElement {
        let note = Tipped::new(
            ("extensions-note", at),
            Tip::new(text.to_owned()),
            div().id(("extensions-note-line", at)).px_2().child(
                EmptyNote::new(SharedString::from(first_line(text).to_owned()))
                    .icon(IconName::TriangleAlert),
            ),
        );
        if self.mode == Mode::Browse {
            Self::browse_slot(note)
        } else {
            note.into_any_element()
        }
    }

    /// The row of an extension a registry offers: what it is and who published it, how it is
    /// vouched for, and the button that installs or updates it.
    pub(super) fn render_listed(
        &self,
        at: usize,
        entry: &Entry,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let id = entry.id().to_owned();
        let key = format!("{PAGE_PREFIX}{id}");
        let busy = gallery::state(cx)
            .and_then(|browse| browse.busy.get(&id))
            .is_some();
        let row = ListRow::new(("extension-listed", at))
            .w_full()
            .leading(self.icon_tile(entry, cx))
            .label(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.sidebar_foreground)
                    .child(SharedString::from(entry.listing.name.clone())),
            )
            .detail(SharedString::from(entry.release.version.clone()))
            .subtitle(SharedString::from(subtitle(entry)))
            .trailing(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(permission_mark(at, entry, cx))
                    .child(trust_mark(at, entry, cx))
                    .child(Self::state_button(at, entry, busy, cx)),
            )
            .selected(self.selected_at == Some(at))
            .focused(focused)
            .on_click(cx.listener({
                let key = key.clone();
                move |this, _, _, cx| {
                    this.selected = Some(key.clone());
                    this.selected_at = this.row_of(&key);
                    cx.emit(ExtensionsEvent::OpenListed(id.clone()));
                }
            }));
        let (snapshot, panel) = (entry.clone(), cx.entity().downgrade());
        row.context_menu(move |_, cx| {
            let snapshot = snapshot.clone();
            panel
                .update(cx, |_, cx| Self::listed_menu(&snapshot, cx))
                .unwrap_or_default()
        })
        .into_any_element()
    }

    /// What the end of a row of Browse shows: the button that installs or updates, a check once
    /// the extension is installed, or how far the download has come.
    fn state_button(at: usize, entry: &Entry, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let id = entry.id().to_owned();
        if busy {
            let text = gallery::state(cx)
                .and_then(|browse| browse.busy.get(&id))
                .map_or_else(String::new, gallery::busy_label);
            return h_flex()
                .gap_1()
                .items_center()
                .text_size(zoomed(11.0))
                .text_color(theme.muted_foreground)
                .child(Spinner::new().size(12.0).color(theme.muted_foreground))
                .child(SharedString::from(text))
                .into_any_element();
        }
        let emit = |event: fn(String) -> ExtensionsEvent| {
            let id = id.clone();
            cx.listener(move |_, _, _, cx| cx.emit(event(id.clone())))
        };
        match (&entry.installed, entry.update, &entry.trust) {
            (_, _, None) => tipped_icon(
                ("extension-listed-broken", at),
                "The signature of this release is not valid, so it cannot be installed.",
                IconName::OctagonAlert,
                theme.danger,
            ),
            (Some(_), true, _) => IconButton::new(("extension-update", at), IconName::ArrowUp)
                .size(FieldSize::Small)
                .text_color(theme.primary)
                .tooltip(format!("Update to {}", entry.release.version))
                .on_click(emit(ExtensionsEvent::Update))
                .into_any_element(),
            (Some(_), false, _) => tipped_icon(
                ("extension-installed", at),
                "Installed",
                IconName::Check,
                theme.success,
            ),
            (None, _, _) => IconButton::new(("extension-install", at), IconName::Download)
                .size(FieldSize::Small)
                .tooltip("Install")
                .on_click(emit(ExtensionsEvent::Install))
                .into_any_element(),
        }
    }

    fn listed_menu(entry: &Entry, cx: &mut Context<Self>) -> Menu {
        let panel = cx.entity().downgrade();
        let id = entry.id().to_owned();
        let emit = move |event: fn(String) -> ExtensionsEvent| {
            let id = id.clone();
            move |_: &mut Self, _: &mut vireo_ui::gpui::Window, cx: &mut Context<Self>| {
                cx.emit(event(id.clone()));
            }
        };
        let mut menu = Menu::new().item(
            MenuItem::new("Details")
                .icon(IconName::BookOpenText)
                .on_view(&panel, emit(ExtensionsEvent::OpenListed)),
        );
        if entry.installed.is_none() && entry.trust.is_some() {
            menu = menu.item(
                MenuItem::new("Install")
                    .icon(IconName::Download)
                    .on_view(&panel, emit(ExtensionsEvent::Install)),
            );
        }
        if entry.update {
            menu = menu.item(
                MenuItem::new("Update")
                    .icon(IconName::ArrowUp)
                    .on_view(&panel, emit(ExtensionsEvent::Update)),
            );
        }
        menu
    }
}

/// The second line of a row: who publishes the extension and what it does.
fn subtitle(entry: &Entry) -> String {
    let publisher = &entry.listing.publisher.name;
    let description = entry.listing.description.trim();
    if description.is_empty() {
        publisher.clone()
    } else {
        format!("{publisher} \u{b7} {description}")
    }
}

/// The icon of an extension in a list: one for its kind, as the registry files it.
pub(crate) fn category_icon(entry: &Entry) -> IconName {
    let filed = |name: &str| {
        entry
            .listing
            .categories
            .iter()
            .any(|category| category.eq_ignore_ascii_case(name))
    };
    if filed("themes") {
        IconName::Palette
    } else if filed("languages") {
        IconName::Code
    } else if filed("productivity") {
        IconName::ListChecks
    } else {
        IconName::Blocks
    }
}

/// A key after the name of an extension that asks to be allowed to do more than edit text, which
/// says what on hover.
fn permission_mark(at: usize, entry: &Entry, cx: &App) -> AnyElement {
    let lines = entry.permission_lines();
    if lines.is_empty() {
        return div().into_any_element();
    }
    let text = lines
        .iter()
        .map(|(_, sentence)| sentence.trim_end_matches('.'))
        .collect::<Vec<_>>()
        .join("; ");
    tipped_icon(
        ("extension-access", at),
        format!("Asks to: {text}."),
        IconName::KeyRound,
        cx.theme().muted_foreground,
    )
}

/// The mark after a name that says how the release is vouched for: a shield for a publisher
/// whose signature checks, a warning for a package nobody signed. What ships in Vireo has none.
fn trust_mark(at: usize, entry: &Entry, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (icon, color, tip) = match &entry.trust {
        Some(trust @ Trust::Verified { .. }) => {
            (IconName::ShieldCheck, theme.success, trust.explanation())
        }
        Some(trust @ Trust::Unsigned) => {
            (IconName::ShieldAlert, theme.warning, trust.explanation())
        }
        Some(Trust::Bundled) | None => return div().into_any_element(),
    };
    tipped_icon(("extension-trust", at), tip, icon, color)
}

/// An icon with a tip that shows while the pointer rests on it.
fn tipped_icon(
    id: (&'static str, usize),
    tip: impl Into<SharedString>,
    icon: IconName,
    color: Hsla,
) -> AnyElement {
    Tipped::new(
        id,
        Tip::new(tip),
        div()
            .id(id)
            .child(Icon::new(icon).size(zoomed(13.0)).text_color(color)),
    )
    .into_any_element()
}
