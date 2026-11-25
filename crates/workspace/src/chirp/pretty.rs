//! A body made readable: JSON, XML and HTML are laid out by the built-in formatters, and the
//! language to color it in is picked from what it is.

use vireo_chirp::view::Kind;
use vireo_format::{Language, Options};

/// What a body looks like once it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shown {
    /// The text, formatted when it could be.
    pub text: String,
    /// The name of the language to color it in.
    pub language: Option<&'static str>,
    /// Whether the text was laid out again: false for text that is shown as it came.
    pub formatted: bool,
}

/// The name of the language that colors a body of `kind`.
pub(crate) fn language_of(kind: Kind, media_type: Option<&str>) -> Option<&'static str> {
    match kind {
        Kind::Json => Some("JSON"),
        Kind::Xml | Kind::Html => Some("HTML"),
        Kind::Text => match media_type? {
            "text/css" => Some("CSS"),
            "text/javascript" | "application/javascript" | "application/x-javascript" => {
                Some("JavaScript")
            }
            "text/markdown" => Some("Markdown"),
            "application/yaml" | "text/yaml" | "application/x-yaml" => Some("YAML"),
            _ => None,
        },
        Kind::Image | Kind::Binary => None,
    }
}

/// The text of a body laid out for reading. What does not parse is left as it came: a server's
/// answer is not ours to correct.
pub(crate) fn pretty(kind: Kind, media_type: Option<&str>, text: &str) -> Shown {
    let language = language_of(kind, media_type);
    let engine = match kind {
        Kind::Json => Some(Language::Json),
        Kind::Xml => Some(Language::Xml),
        Kind::Html => Some(Language::Html),
        _ => None,
    };
    let formatted = engine.and_then(|engine| {
        vireo_format::format(engine, text, &Options::default())
            .ok()
            .map(|formatted| formatted.trim_end().to_owned())
    });
    match formatted {
        Some(text) => Shown {
            text,
            language,
            formatted: true,
        },
        None => Shown {
            text: text.to_owned(),
            language,
            formatted: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_laid_out() {
        let shown = pretty(
            Kind::Json,
            Some("application/json"),
            "{\"a\":[1,2],\"b\":{\"c\":null}}",
        );
        assert!(shown.formatted);
        assert_eq!(shown.language, Some("JSON"));
        // Short values stay on a line, as the formatter keeps them; what is minified is opened.
        assert_eq!(shown.text, "{ \"a\": [1, 2], \"b\": { \"c\": null } }");
        let long = pretty(
            Kind::Json,
            None,
            "{\"name\":\"a fairly long name to push the line\",\"other\":\"another long value here\",\"third\":[1,2,3]}",
        );
        assert!(long.text.lines().count() > 3, "{}", long.text);
    }

    #[test]
    fn xml_and_html_are_laid_out() {
        let xml = pretty(Kind::Xml, Some("application/xml"), "<a><b>1</b><c/></a>");
        assert!(xml.formatted, "{}", xml.text);
        assert!(xml.text.lines().count() > 1);
        let html = pretty(
            Kind::Html,
            Some("text/html"),
            "<!DOCTYPE html><html><body><p>hi</p></body></html>",
        );
        assert!(html.formatted, "{}", html.text);
        assert_eq!(html.language, Some("HTML"));
    }

    #[test]
    fn what_does_not_parse_is_shown_as_it_came() {
        let broken = "{\"a\": [1, 2";
        let shown = pretty(Kind::Json, None, broken);
        assert_eq!(shown.text, broken);
        assert!(!shown.formatted);
        assert_eq!(shown.language, Some("JSON"));
    }

    #[test]
    fn plain_text_is_not_touched_and_some_is_colored() {
        let shown = pretty(Kind::Text, Some("text/css"), "a{color:red}");
        assert_eq!(shown.text, "a{color:red}");
        assert_eq!(shown.language, Some("CSS"));
        assert_eq!(pretty(Kind::Text, Some("text/plain"), "hi").language, None);
        assert_eq!(language_of(Kind::Binary, None), None);
    }
}
