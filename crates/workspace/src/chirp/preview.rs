//! Showing an answer that is a page: it is written to a file of its own, with the address it came
//! from as its base so that what it links to is found, and the browser tab opens that file.

use std::io;
use std::path::PathBuf;

/// The folder the pages are written to, below the system's temporary one.
fn folder() -> PathBuf {
    std::env::temp_dir().join("vireo-chirp-preview")
}

/// `html` with a `<base>` of `address` at the top of its head, or at its start when it has no
/// head, unless it names a base already.
pub(super) fn with_base(html: &str, address: &str) -> String {
    let lower = html.to_ascii_lowercase();
    if lower.contains("<base ") {
        return html.to_owned();
    }
    let tag = format!(
        "<base href=\"{}\">",
        address.replace('&', "&amp;").replace('"', "&quot;")
    );
    let at = lower
        .find("<head")
        .and_then(|start| lower[start..].find('>').map(|end| start + end + 1))
        .unwrap_or(0);
    let mut page = String::with_capacity(html.len() + tag.len());
    page.push_str(&html[..at]);
    page.push_str(&tag);
    page.push_str(&html[at..]);
    page
}

/// Writes the page `body` that answered `address` to a file called `name`, and returns where.
pub(super) fn write(address: &str, body: &[u8], name: &str) -> io::Result<PathBuf> {
    let folder = folder();
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(name);
    let text = String::from_utf8_lossy(body);
    std::fs::write(&path, with_base(&text, address))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_base_goes_into_the_head() {
        let page = with_base(
            "<!doctype html><HTML><head lang=x><title>a</title></head><body></body></HTML>",
            "https://x.test/a/b?c=\"d\"&e",
        );
        assert!(
            page.contains(
                "<head lang=x><base href=\"https://x.test/a/b?c=&quot;d&quot;&amp;e\"><title>"
            ),
            "{page}"
        );
    }

    #[test]
    fn a_page_without_a_head_gets_it_first_and_one_with_a_base_is_left_alone() {
        assert_eq!(
            with_base("<p>hi", "http://x/"),
            "<base href=\"http://x/\"><p>hi"
        );
        let own = "<head><base href=\"/other/\"></head>";
        assert_eq!(with_base(own, "http://x/"), own);
    }

    #[test]
    fn a_page_is_written_where_it_can_be_opened() {
        let path = write("http://x/", b"<p>hi", "test-preview.html").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with("<p>hi"), "{text}");
        std::fs::remove_file(path).unwrap();
    }
}
