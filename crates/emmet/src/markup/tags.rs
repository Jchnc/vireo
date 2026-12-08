//! What is known about the elements of HTML.

/// The elements that are part of a line of text rather than blocks of their own.
pub(super) fn is_inline(name: &str) -> bool {
    matches!(
        name,
        "a" | "abbr"
            | "acronym"
            | "b"
            | "bdi"
            | "bdo"
            | "big"
            | "br"
            | "button"
            | "cite"
            | "code"
            | "data"
            | "del"
            | "dfn"
            | "em"
            | "font"
            | "i"
            | "iframe"
            | "img"
            | "input"
            | "ins"
            | "kbd"
            | "label"
            | "map"
            | "mark"
            | "object"
            | "output"
            | "q"
            | "ruby"
            | "s"
            | "samp"
            | "select"
            | "small"
            | "span"
            | "strike"
            | "strong"
            | "sub"
            | "sup"
            | "textarea"
            | "time"
            | "tt"
            | "u"
            | "var"
            | "wbr"
    )
}

/// The elements that have no content and no closing tag.
pub(super) fn is_void(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "basefont"
            | "br"
            | "col"
            | "embed"
            | "frame"
            | "hr"
            | "img"
            | "input"
            | "keygen"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

/// The attributes that mean something by being there, and are written without a value.
pub(super) fn is_boolean(name: &str) -> bool {
    matches!(
        name,
        "allowfullscreen"
            | "async"
            | "autofocus"
            | "autoplay"
            | "checked"
            | "controls"
            | "default"
            | "defer"
            | "disabled"
            | "formnovalidate"
            | "hidden"
            | "ismap"
            | "itemscope"
            | "loop"
            | "multiple"
            | "muted"
            | "nomodule"
            | "novalidate"
            | "open"
            | "playsinline"
            | "readonly"
            | "required"
            | "reversed"
            | "selected"
    )
}

/// The name an element has when it is not written, from the element it is in.
pub(super) fn implicit_name(parent: Option<&str>) -> &'static str {
    match parent {
        Some("ul" | "ol" | "menu") => "li",
        Some("table" | "tbody" | "thead" | "tfoot") => "tr",
        Some("tr") => "td",
        Some("colgroup") => "col",
        Some("select" | "optgroup" | "datalist") => "option",
        Some("audio" | "video") => "source",
        Some("object") => "param",
        Some("map") => "area",
        Some("dl") => "dt",
        Some(name) if is_inline(name) && !is_void(name) => "span",
        Some("p") => "span",
        _ => "div",
    }
}

/// What an element has inside it for a `+` that ends the abbreviation, as an abbreviation.
pub(super) fn implicit_child(name: &str) -> Option<&'static str> {
    match name {
        "ul" | "ol" | "menu" => Some("li"),
        "table" | "tbody" | "thead" | "tfoot" => Some("tr>td"),
        "tr" => Some("td"),
        "colgroup" => Some("col"),
        "select" | "optgroup" | "datalist" => Some("option"),
        "dl" => Some("dt+dd"),
        "em" | "strong" | "b" | "i" => Some("span"),
        _ => None,
    }
}

/// Whether `name` is the name of an element of HTML.
pub(super) fn is_element(name: &str) -> bool {
    is_inline(name)
        || is_void(name)
        || matches!(
            name,
            "address"
                | "article"
                | "aside"
                | "audio"
                | "blockquote"
                | "body"
                | "canvas"
                | "caption"
                | "colgroup"
                | "datalist"
                | "dd"
                | "details"
                | "dialog"
                | "div"
                | "dl"
                | "dt"
                | "fieldset"
                | "figcaption"
                | "figure"
                | "footer"
                | "form"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "head"
                | "header"
                | "hgroup"
                | "html"
                | "legend"
                | "li"
                | "main"
                | "menu"
                | "meter"
                | "nav"
                | "noscript"
                | "ol"
                | "optgroup"
                | "option"
                | "p"
                | "picture"
                | "pre"
                | "progress"
                | "script"
                | "section"
                | "slot"
                | "style"
                | "summary"
                | "svg"
                | "table"
                | "tbody"
                | "td"
                | "template"
                | "tfoot"
                | "th"
                | "thead"
                | "title"
                | "tr"
                | "ul"
                | "video"
        )
}
