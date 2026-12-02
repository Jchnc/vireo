//! What the system asks an application to open: on macOS, the files that Finder opens with it and
//! the ones dropped on its icon arrive as URLs, once the application runs.

use std::path::PathBuf;

use url::Url;

/// The paths `urls` name: the `file:` URLs, whatever is written in them (spaces as `%20`), and
/// the paths written out whole. Any other kind of URL is not a file, and is left out, as is a
/// path that is not absolute.
#[must_use]
pub fn paths_of_urls(urls: &[String]) -> Vec<PathBuf> {
    urls.iter()
        .filter_map(|text| match Url::parse(text) {
            Ok(url) if url.scheme() == "file" => url.to_file_path().ok(),
            // The path of a drive, `C:\work`, reads as a URL of the scheme `c`.
            Ok(url) if url.scheme().len() > 1 => None,
            _ => Some(PathBuf::from(text)).filter(|path| path.is_absolute()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(list: &[&str]) -> Vec<String> {
        list.iter().map(|url| (*url).to_owned()).collect()
    }

    #[test]
    fn file_urls_are_paths_with_their_escapes_undone() {
        let (url, path) = if cfg!(windows) {
            (
                "file:///C:/Users/Ada%20Lovelace/a.rs",
                r"C:\Users\Ada Lovelace\a.rs",
            )
        } else {
            (
                "file:///Users/Ada%20Lovelace/a.rs",
                "/Users/Ada Lovelace/a.rs",
            )
        };
        assert_eq!(paths_of_urls(&urls(&[url])), [PathBuf::from(path)]);
    }

    #[test]
    fn a_path_written_out_is_kept_when_it_is_absolute() {
        let absolute = std::env::temp_dir().join("notes.md");
        let listed = urls(&[&absolute.to_string_lossy(), "relative/notes.md"]);
        assert_eq!(paths_of_urls(&listed), [absolute]);
    }

    #[test]
    fn what_is_not_a_file_is_left_out() {
        let listed = urls(&["https://example.com/a.rs", "mailto:ada@example.com"]);
        assert_eq!(paths_of_urls(&listed), Vec::<PathBuf>::new());
    }
}
