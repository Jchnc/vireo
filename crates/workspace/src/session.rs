//! The folder and files open when Vireo last closed, reopened at startup.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const SESSION_FILE: &str = "session.json";

/// What a window had open.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Session {
    pub folder: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    pub active: usize,
}

fn session_path() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join(SESSION_FILE))
}

impl Session {
    /// The last session, keeping only what still exists on this machine.
    pub(crate) fn load() -> Option<Self> {
        let text = std::fs::read_to_string(session_path()?).ok()?;
        let mut session: Self = serde_json::from_str(&text).ok()?;
        session.folder = session.folder.filter(|folder| folder.is_dir());
        let active = session.files.get(session.active).cloned();
        session.files.retain(|file| file.is_file());
        session.active = active
            .and_then(|active| session.files.iter().position(|file| *file == active))
            .unwrap_or(0);
        (session.folder.is_some() || !session.files.is_empty()).then_some(session)
    }

    /// Writes the session; remote files are left out since their host may
    /// not be reachable at the next start.
    pub(crate) fn save(&self) {
        let Some(path) = session_path() else {
            return;
        };
        let local = |path: &Path| !vireo_remote::is_remote_path(path);
        let active = self.files.get(self.active).cloned();
        let files: Vec<PathBuf> = self
            .files
            .iter()
            .filter(|file| local(file))
            .cloned()
            .collect();
        let session = Self {
            folder: self.folder.clone().filter(|folder| local(folder)),
            active: active
                .and_then(|active| files.iter().position(|file| *file == active))
                .unwrap_or(0),
            files,
        };
        let write = || -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let text = serde_json::to_string_pretty(&session).map_err(std::io::Error::other)?;
            std::fs::write(&path, text)
        };
        if let Err(err) = write() {
            tracing::debug!("cannot save the session: {err}");
        }
    }
}
