//! The words of the welcome page: how long ago a folder was opened and a
//! path short enough to read at a glance.

use std::path::Path;

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
const WEEK: u64 = 7 * DAY;
const MONTH: u64 = 30 * DAY;
const YEAR: u64 = 365 * DAY;

/// How long ago `then` was, in words: `just now`, `3 hours ago`, `yesterday`,
/// `2 weeks ago`. Times in the future count as now.
pub(super) fn relative_time(now: u64, then: u64) -> String {
    let age = now.saturating_sub(then);
    let (count, unit) = if age < MINUTE {
        return "just now".to_owned();
    } else if age < HOUR {
        (age / MINUTE, "minute")
    } else if age < DAY {
        (age / HOUR, "hour")
    } else if age < 2 * DAY {
        return "yesterday".to_owned();
    } else if age < WEEK {
        (age / DAY, "day")
    } else if age < MONTH {
        (age / WEEK, "week")
    } else if age < YEAR {
        (age / MONTH, "month")
    } else {
        (age / YEAR, "year")
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural} ago")
}

/// `path` as the page shows it: the home folder written `~`, and a long path
/// cut in the middle, `~\dev\…\app`, so that its start and the folder's own
/// name both stay in view. `max` counts characters.
pub(in crate::workspace) fn display_path(path: &Path, home: Option<&Path>, max: usize) -> String {
    let text = path.display().to_string();
    let separator = if text.contains('\\') { '\\' } else { '/' };
    let text = match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~{separator}{}", rest.display()),
        None => text,
    };
    if text.chars().count() <= max {
        return text;
    }
    let parts: Vec<&str> = text
        .split(separator)
        .filter(|part| !part.is_empty())
        .collect();
    let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
        return text;
    };
    if parts.len() < 3 {
        return text;
    }
    // Folders are kept from the end while the whole still fits.
    let mut kept = vec![*last];
    let mut length = first.chars().count() + last.chars().count() + 4;
    for part in parts[1..parts.len() - 1].iter().rev() {
        length += part.chars().count() + 1;
        if length > max {
            break;
        }
        kept.push(part);
    }
    kept.reverse();
    let tail = kept.join(&separator.to_string());
    // A path from the root keeps its leading separator.
    let root = if text.starts_with(separator) {
        separator.to_string()
    } else {
        String::new()
    };
    format!("{root}{first}{separator}…{separator}{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_as_words() {
        let now = 10 * YEAR;
        for (age, words) in [
            (0, "just now"),
            (59, "just now"),
            (60, "1 minute ago"),
            (45 * MINUTE, "45 minutes ago"),
            (HOUR, "1 hour ago"),
            (23 * HOUR, "23 hours ago"),
            (DAY + HOUR, "yesterday"),
            (2 * DAY, "2 days ago"),
            (6 * DAY, "6 days ago"),
            (WEEK, "1 week ago"),
            (3 * WEEK, "3 weeks ago"),
            (MONTH, "1 month ago"),
            (11 * MONTH, "11 months ago"),
            (YEAR, "1 year ago"),
            (3 * YEAR, "3 years ago"),
        ] {
            assert_eq!(relative_time(now, now - age), words, "{age} seconds");
        }
        assert_eq!(relative_time(100, 200), "just now");
    }

    #[test]
    fn the_home_folder_is_a_tilde() {
        let home = Path::new("/home/ada");
        assert_eq!(
            display_path(Path::new("/home/ada/dev/app"), Some(home), 80),
            "~/dev/app"
        );
        assert_eq!(display_path(home, Some(home), 80), "~");
        assert_eq!(
            display_path(Path::new("/srv/app"), Some(home), 80),
            "/srv/app"
        );
        assert_eq!(display_path(Path::new("/srv/app"), None, 80), "/srv/app");
    }

    #[test]
    fn a_long_path_is_cut_in_the_middle() {
        let home = Path::new("/home/ada");
        let path = Path::new("/home/ada/dev/clients/acme/services/billing/app");
        let short = display_path(path, Some(home), 26);
        assert_eq!(short, "~/…/services/billing/app");
        assert!(short.chars().count() <= 26);
        // The folder's own name always stays, however tight the room.
        assert_eq!(display_path(path, Some(home), 4), "~/…/app");
        // A path from the root keeps the separator it starts with.
        assert_eq!(display_path(Path::new("/a/b/c/d/e"), None, 8), "/a/…/d/e");
    }

    #[test]
    fn windows_paths_keep_their_separators() {
        let far = display_path(
            Path::new("D:\\work\\clients\\acme\\services\\app"),
            None,
            20,
        );
        assert_eq!(far, "D:\\…\\services\\app");
    }

    #[cfg(windows)]
    #[test]
    fn the_home_folder_of_windows_is_a_tilde() {
        let home = Path::new("C:\\Users\\Ada");
        let text = display_path(Path::new("C:\\Users\\Ada\\dev\\app"), Some(home), 80);
        assert_eq!(text, "~\\dev\\app");
    }
}
