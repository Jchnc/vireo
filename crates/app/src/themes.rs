use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc;
use tracing::{info, warn};
use vireo_theme::{Appearance, Theme, ThemeRegistry, ThemeWatcher};
use vireo_ui::gpui::App;

const SCHEMA_FILE: &str = "theme.schema.json";

/// Built-in themes plus those in the user theme directory.
pub struct Themes {
    registry: ThemeRegistry,
    user_dir: Option<PathBuf>,
}

/// Themes after one has been applied, ready to follow file changes.
pub struct ActiveThemes {
    registry: ThemeRegistry,
    user_dir: Option<PathBuf>,
    active: String,
}

impl Themes {
    pub fn load(user_dir: Option<PathBuf>) -> Self {
        let mut registry = ThemeRegistry::with_builtins();
        if let Some(dir) = user_dir.as_deref().filter(|dir| dir.is_dir()) {
            for err in registry.load_dir(dir) {
                warn!("{err}");
            }
        }
        Self { registry, user_dir }
    }

    pub fn activate(self, appearance: Appearance, cx: &mut App) -> ActiveThemes {
        let theme = Arc::clone(self.registry.default_for(appearance));
        let active = theme.name.clone();
        vireo_ui::apply_theme(theme, cx);
        ActiveThemes {
            registry: self.registry,
            user_dir: self.user_dir,
            active,
        }
    }
}

impl ActiveThemes {
    // Runs after the first frame so watching never delays startup.
    pub fn watch(mut self, cx: &mut App) {
        let Some(dir) = self.user_dir.clone() else {
            return;
        };
        if let Err(err) = fs::create_dir_all(&dir) {
            warn!("cannot create {}: {err}", dir.display());
            return;
        }
        write_schema(&dir);

        let (tx, mut rx) = mpsc::unbounded();
        let watcher = match ThemeWatcher::new(&dir, move |paths| {
            let _ = tx.unbounded_send(paths);
        }) {
            Ok(watcher) => watcher,
            Err(err) => {
                warn!("theme hot reload disabled: {err}");
                return;
            }
        };

        cx.spawn(async move |cx| {
            let _watcher = watcher;
            while let Some(changed) = rx.next().await {
                for err in self.registry.load_dir(&dir) {
                    warn!("{err}");
                }
                // Saving a theme shows it, which makes authoring one live.
                if let Some(name) = changed.iter().find_map(|path| self.registry.name_of(path)) {
                    self.active = name.to_owned();
                }
                let Some(theme) = self.current() else {
                    continue;
                };
                info!(theme = %theme.name, "theme reloaded");
                cx.update(|cx| vireo_ui::apply_theme(theme, cx));
            }
        })
        .detach();
    }

    fn current(&self) -> Option<Arc<Theme>> {
        self.registry.get(&self.active).map(Arc::clone)
    }
}

// Theme files reference this with `#:schema ./theme.schema.json`, which gives
// editors validation and completion. Rewritten only when it changed.
fn write_schema(dir: &Path) {
    let path = dir.join(SCHEMA_FILE);
    let schema = vireo_theme::json_schema();
    if fs::read_to_string(&path).is_ok_and(|current| current == schema) {
        return;
    }
    if let Err(err) = fs::write(&path, schema) {
        warn!("cannot write {}: {err}", path.display());
    }
}
