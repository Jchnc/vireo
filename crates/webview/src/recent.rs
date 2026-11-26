//! The pages the browser was at lately, which an empty tab offers again.

use std::io::ErrorKind;
use std::path::Path;

use serde::{Deserialize, Serialize};
use url::Url;

/// The most pages remembered.
pub const LIMIT: usize = 12;

/// A page that was visited.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    /// Its address.
    pub url: String,
    /// What it called itself; empty when it did not.
    #[serde(default)]
    pub title: String,
}

/// The pages visited, the latest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent {
    pages: Vec<Page>,
}

/// Whether a page at `url` is one to remember: a site or a file, not the blank page, a
/// script's data or a search that is only a question.
fn worth_keeping(url: &str) -> bool {
    Url::parse(url).is_ok_and(|url| match url.scheme() {
        "http" | "https" => url.host_str().is_some(),
        "file" => true,
        _ => false,
    })
}

impl Recent {
    /// The pages, the latest first.
    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    /// Notes that the browser was at `url`, called `title`. Visiting a page again moves it to
    /// the front and keeps its last title if it has no new one. Whether anything changed.
    pub fn visit(&mut self, url: &str, title: &str) -> bool {
        if !worth_keeping(url) {
            return false;
        }
        let title = title.trim();
        let kept = self.pages.iter().position(|page| page.url == url);
        if kept == Some(0) && (title.is_empty() || self.pages[0].title == title) {
            return false;
        }
        let old = kept.map(|at| self.pages.remove(at));
        let title = if title.is_empty() {
            old.map(|page| page.title).unwrap_or_default()
        } else {
            title.to_owned()
        };
        self.pages.insert(
            0,
            Page {
                url: url.to_owned(),
                title,
            },
        );
        self.pages.truncate(LIMIT);
        true
    }

    /// Forgets the page at `url`. Whether it was there.
    pub fn forget(&mut self, url: &str) -> bool {
        let before = self.pages.len();
        self.pages.retain(|page| page.url != url);
        self.pages.len() != before
    }

    /// Forgets every page.
    pub fn clear(&mut self) {
        self.pages.clear();
    }

    /// Reads what [`Recent::save`] wrote, or nothing when there is none or it is not in order.
    pub fn load(path: &Path) -> Self {
        let read = std::fs::read_to_string(path).map_err(|err| err.kind());
        let mut recent: Self = match read {
            Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
            Err(ErrorKind::NotFound) => Self::default(),
            Err(kind) => {
                tracing::warn!("recent pages: cannot read {}: {kind}", path.display());
                Self::default()
            }
        };
        recent.pages.retain(|page| worth_keeping(&page.url));
        recent.pages.truncate(LIMIT);
        recent
    }

    /// Writes the pages to `path`, making its folder if need be.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(recent: &Recent) -> Vec<&str> {
        recent
            .pages()
            .iter()
            .map(|page| page.url.as_str())
            .collect()
    }

    #[test]
    fn the_latest_page_is_first_and_a_visit_again_moves_it_up() {
        let mut recent = Recent::default();
        assert!(recent.visit("http://localhost:3000/", "App"));
        assert!(recent.visit("https://docs.rs/", "Docs"));
        assert!(recent.visit("http://localhost:3000/", "App"));
        assert_eq!(
            urls(&recent),
            ["http://localhost:3000/", "https://docs.rs/"]
        );
        // Nothing changed when the page that is first is visited as it was.
        assert!(!recent.visit("http://localhost:3000/", "App"));
    }

    #[test]
    fn a_page_keeps_its_title_until_it_has_a_new_one() {
        let mut recent = Recent::default();
        recent.visit("https://a.dev/", "A");
        recent.visit("https://b.dev/", "B");
        recent.visit("https://a.dev/", "");
        assert_eq!(recent.pages()[0].title, "A");
        assert!(recent.visit("https://a.dev/", "A, renamed"));
        assert_eq!(recent.pages()[0].title, "A, renamed");
    }

    #[test]
    fn only_sites_and_files_are_remembered() {
        let mut recent = Recent::default();
        for skipped in [
            "about:blank",
            "data:text/html,hi",
            "blob:https://a.dev/1",
            "",
            "x",
        ] {
            assert!(!recent.visit(skipped, "t"), "{skipped}");
        }
        assert!(recent.visit("file:///c:/site/index.html", "Local"));
        assert_eq!(recent.pages().len(), 1);
    }

    #[test]
    fn the_oldest_pages_fall_off() {
        let mut recent = Recent::default();
        for index in 0..LIMIT + 5 {
            recent.visit(&format!("https://site{index}.dev/"), "");
        }
        assert_eq!(recent.pages().len(), LIMIT);
        assert_eq!(
            recent.pages()[0].url,
            format!("https://site{}.dev/", LIMIT + 4)
        );
    }

    #[test]
    fn a_page_can_be_forgotten() {
        let mut recent = Recent::default();
        recent.visit("https://a.dev/", "");
        recent.visit("https://b.dev/", "");
        assert!(recent.forget("https://a.dev/"));
        assert!(!recent.forget("https://a.dev/"));
        assert_eq!(urls(&recent), ["https://b.dev/"]);
        recent.clear();
        assert_eq!(recent.pages(), []);
    }

    #[test]
    fn pages_are_kept_between_runs_and_a_bad_file_is_nothing() {
        let folder = std::env::temp_dir().join(format!("vireo-recent-{}", std::process::id()));
        let path = folder.join("nested").join("recent.json");
        let mut recent = Recent::default();
        recent.visit("https://a.dev/", "A");
        recent.save(&path).expect("saves");
        assert_eq!(Recent::load(&path), recent);
        std::fs::write(&path, "not json").expect("writes");
        assert_eq!(Recent::load(&path), Recent::default());
        assert_eq!(Recent::load(&folder.join("none.json")), Recent::default());
        let _ = std::fs::remove_dir_all(&folder);
    }
}
