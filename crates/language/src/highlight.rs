//! Highlight classes, the capture-name table and span flattening.

use std::{cmp::Reverse, ops::Range};

/// Theme style a capture maps to; names match the theme `[syntax]` keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Highlight {
    /// Reserved words and `self`.
    Keyword,
    /// String and character literals.
    String,
    /// Comments.
    Comment,
    /// Function, method and macro names.
    Function,
    /// Types, traits, namespaces and modules.
    Type,
    /// Named constants, booleans and `null`.
    Constant,
    /// Numeric literals.
    Number,
    /// Variables and parameters.
    Variable,
    /// Fields, object keys and similar members.
    Property,
    /// Operators.
    Operator,
    /// Brackets and delimiters.
    Punctuation,
    /// Attributes, decorators, lifetimes and labels.
    Attribute,
    /// Markup tags.
    Tag,
    /// Titles of Markdown and similar markup.
    Heading,
    /// The text of a link or reference in markup.
    Link,
    /// The address a link points to.
    LinkUrl,
    /// Emphasized (italic) text in markup.
    Emphasis,
    /// Strongly emphasized (bold) text in markup.
    Strong,
    /// Code in markup: spans, indented blocks and fenced blocks without a known language.
    Code,
    /// Quoted passages of markup.
    Quote,
    /// Escape sequences in strings and markup.
    StringEscape,
    /// Regular expression literals.
    Regex,
    /// Documentation comments.
    CommentDoc,
}

impl Highlight {
    /// Every highlight class, in declaration order.
    pub const ALL: [Highlight; 23] = [
        Highlight::Keyword,
        Highlight::String,
        Highlight::Comment,
        Highlight::Function,
        Highlight::Type,
        Highlight::Constant,
        Highlight::Number,
        Highlight::Variable,
        Highlight::Property,
        Highlight::Operator,
        Highlight::Punctuation,
        Highlight::Attribute,
        Highlight::Tag,
        Highlight::Heading,
        Highlight::Link,
        Highlight::LinkUrl,
        Highlight::Emphasis,
        Highlight::Strong,
        Highlight::Code,
        Highlight::Quote,
        Highlight::StringEscape,
        Highlight::Regex,
        Highlight::CommentDoc,
    ];

    /// Key of this class in the theme's `[syntax]` table.
    pub fn theme_key(self) -> &'static str {
        self.theme_keys()[0]
    }

    /// The keys of the theme's `[syntax]` table that style this class, the first that the theme
    /// sets winning: the class's own key, then the keys of the classes that colored this text
    /// before the class existed. A theme written for fewer classes thus looks as it always did,
    /// and one that sets the new key makes the text its own. `None` of them set leaves the text
    /// in the editor's color.
    pub fn theme_keys(self) -> &'static [&'static str] {
        match self {
            Highlight::Keyword => &["keyword"],
            Highlight::String => &["string"],
            Highlight::Comment => &["comment"],
            Highlight::Function => &["function"],
            Highlight::Type => &["type"],
            Highlight::Constant => &["constant"],
            Highlight::Number => &["number"],
            Highlight::Variable => &["variable"],
            Highlight::Property => &["property"],
            Highlight::Operator => &["operator"],
            Highlight::Punctuation => &["punctuation"],
            Highlight::Attribute => &["attribute"],
            Highlight::Tag => &["tag"],
            Highlight::Heading => &["heading", "keyword"],
            Highlight::Link => &["link", "function"],
            Highlight::LinkUrl => &["link_url", "link", "attribute"],
            Highlight::Emphasis => &["emphasis", "type"],
            Highlight::Strong => &["strong", "constant"],
            Highlight::Code => &["code", "string"],
            Highlight::Quote => &["quote"],
            Highlight::StringEscape => &["string_escape", "constant"],
            Highlight::Regex => &["regex", "string"],
            Highlight::CommentDoc => &["comment_doc", "comment"],
        }
    }
}

/// A highlighted byte range of the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightSpan {
    /// Byte range in the document.
    pub range: Range<usize>,
    /// Class to paint the range with.
    pub highlight: Highlight,
}

/// What a capture does to the text it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Style(Highlight),
    /// Clears the styles of enclosing captures without adding one, so text
    /// such as a code block's body or a string interpolation is not painted
    /// with the colour of the construct around it.
    Mask,
}

use Highlight as H;
use Role::{Mask, Style};

/// Capture names and the role they play. Names are matched whole first, then
/// with trailing `.segment`s dropped, so `function.builtin` falls back to
/// `function` while `variable.builtin` can still be listed on its own.
const CAPTURE_TABLE: &[(&str, Role)] = &[
    ("keyword", Style(H::Keyword)),
    ("conditional", Style(H::Keyword)),
    ("repeat", Style(H::Keyword)),
    ("include", Style(H::Keyword)),
    ("exception", Style(H::Keyword)),
    ("storageclass", Style(H::Keyword)),
    ("preproc", Style(H::Keyword)),
    ("charset", Style(H::Keyword)),
    ("import", Style(H::Keyword)),
    ("keyframes", Style(H::Keyword)),
    ("media", Style(H::Keyword)),
    ("supports", Style(H::Keyword)),
    ("variable.builtin", Style(H::Keyword)),
    ("text.title", Style(H::Heading)),
    ("markup.heading", Style(H::Heading)),
    ("string", Style(H::String)),
    ("character", Style(H::String)),
    ("text.literal", Style(H::Code)),
    ("markup.raw", Style(H::Code)),
    ("markup.quote", Style(H::Quote)),
    ("string.escape", Style(H::StringEscape)),
    ("escape", Style(H::StringEscape)),
    ("string.regexp", Style(H::Regex)),
    ("string.regex", Style(H::Regex)),
    ("string.special.key", Style(H::Property)),
    ("comment", Style(H::Comment)),
    ("comment.documentation", Style(H::CommentDoc)),
    ("comment.doc", Style(H::CommentDoc)),
    ("function", Style(H::Function)),
    ("method", Style(H::Function)),
    ("text.reference", Style(H::Link)),
    ("markup.link", Style(H::Link)),
    ("type", Style(H::Type)),
    ("namespace", Style(H::Type)),
    ("module", Style(H::Type)),
    ("constructor", Style(H::Type)),
    ("text.emphasis", Style(H::Emphasis)),
    ("markup.italic", Style(H::Emphasis)),
    ("constant", Style(H::Constant)),
    ("boolean", Style(H::Constant)),
    ("text.strong", Style(H::Strong)),
    ("markup.bold", Style(H::Strong)),
    ("number", Style(H::Number)),
    ("float", Style(H::Number)),
    ("variable", Style(H::Variable)),
    ("parameter", Style(H::Variable)),
    ("property", Style(H::Property)),
    ("field", Style(H::Property)),
    ("operator", Style(H::Operator)),
    ("punctuation", Style(H::Punctuation)),
    ("delimiter", Style(H::Punctuation)),
    ("attribute", Style(H::Attribute)),
    ("decorator", Style(H::Attribute)),
    ("annotation", Style(H::Attribute)),
    ("label", Style(H::Attribute)),
    ("text.uri", Style(H::LinkUrl)),
    ("markup.link.url", Style(H::LinkUrl)),
    ("tag", Style(H::Tag)),
    // The classes that came after the first thirteen, by their own names, so that a query can
    // ask for them directly.
    ("heading", Style(H::Heading)),
    ("link", Style(H::Link)),
    ("link_url", Style(H::LinkUrl)),
    ("emphasis", Style(H::Emphasis)),
    ("strong", Style(H::Strong)),
    ("code", Style(H::Code)),
    ("quote", Style(H::Quote)),
    ("string_escape", Style(H::StringEscape)),
    ("regex", Style(H::Regex)),
    ("comment_doc", Style(H::CommentDoc)),
    ("none", Mask),
    ("embedded", Mask),
];

/// Role of a tree-sitter capture name, or `None` for names that produce no span.
pub(crate) fn role_for_capture(name: &str) -> Option<Role> {
    let mut candidate = name;
    loop {
        if let Some((_, role)) = CAPTURE_TABLE.iter().find(|(key, _)| *key == candidate) {
            return Some(*role);
        }
        candidate = candidate.rsplit_once('.')?.0;
    }
}

/// A capture before overlaps are resolved.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RawSpan {
    pub start: usize,
    pub end: usize,
    pub role: Role,
    /// Injection depth of the layer the capture came from.
    pub depth: u8,
    /// Index of the query pattern that produced it.
    pub pattern: usize,
}

/// Resolves overlapping captures into sorted, disjoint spans.
///
/// Where captures nest the innermost one wins. Where they cover exactly the
/// same bytes the one from the deeper layer wins, then the later pattern, so
/// a query can refine an earlier, more general pattern by listing it after.
pub(crate) fn flatten(raw: &mut [RawSpan]) -> Vec<HighlightSpan> {
    raw.sort_unstable_by_key(|s| (s.start, Reverse(s.end), s.depth, s.pattern));

    let mut out: Vec<HighlightSpan> = Vec::with_capacity(raw.len());
    let mut stack: Vec<RawSpan> = Vec::new();
    let mut pos = 0;

    for span in raw.iter() {
        while let Some(top) = stack.last().copied() {
            if top.end > span.start {
                break;
            }
            emit(&mut out, pos, top.end, top.role);
            pos = pos.max(top.end);
            stack.pop();
        }
        if let Some(top) = stack.last() {
            emit(&mut out, pos, span.start, top.role);
        }
        pos = pos.max(span.start);
        stack.push(*span);
    }
    while let Some(top) = stack.pop() {
        emit(&mut out, pos, top.end, top.role);
        pos = pos.max(top.end);
    }
    out
}

fn emit(out: &mut Vec<HighlightSpan>, start: usize, end: usize, role: Role) {
    let Style(highlight) = role else { return };
    if start >= end {
        return;
    }
    // Neighbouring captures of one class (`:` `:` of a path) read better as a single span.
    if let Some(last) = out.last_mut()
        && last.range.end == start
        && last.highlight == highlight
    {
        last.range.end = end;
        return;
    }
    out.push(HighlightSpan {
        range: start..end,
        highlight,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(start: usize, end: usize, role: Role, depth: u8, pattern: usize) -> RawSpan {
        RawSpan {
            start,
            end,
            role,
            depth,
            pattern,
        }
    }

    fn spans(flat: &[HighlightSpan]) -> Vec<(usize, usize, Highlight)> {
        flat.iter()
            .map(|s| (s.range.start, s.range.end, s.highlight))
            .collect()
    }

    #[test]
    fn table_maps_exact_and_prefixed_names() {
        let style = |name| role_for_capture(name);
        assert_eq!(style("keyword"), Some(Style(H::Keyword)));
        assert_eq!(style("keyword.return"), Some(Style(H::Keyword)));
        assert_eq!(style("function.builtin"), Some(Style(H::Function)));
        assert_eq!(style("function.method.call"), Some(Style(H::Function)));
        assert_eq!(style("method.call"), Some(Style(H::Function)));
        assert_eq!(style("variable"), Some(Style(H::Variable)));
        assert_eq!(style("variable.parameter"), Some(Style(H::Variable)));
        assert_eq!(style("variable.builtin"), Some(Style(H::Keyword)));
        assert_eq!(style("string.special.key"), Some(Style(H::Property)));
        assert_eq!(style("string.special"), Some(Style(H::String)));
        assert_eq!(style("string.escape"), Some(Style(H::StringEscape)));
        assert_eq!(style("string.regexp"), Some(Style(H::Regex)));
        assert_eq!(style("constant.builtin"), Some(Style(H::Constant)));
        assert_eq!(style("type.builtin"), Some(Style(H::Type)));
        assert_eq!(style("comment.documentation"), Some(Style(H::CommentDoc)));
        assert_eq!(style("comment.line"), Some(Style(H::Comment)));
        assert_eq!(style("punctuation.bracket"), Some(Style(H::Punctuation)));
        assert_eq!(style("text.title"), Some(Style(H::Heading)));
        assert_eq!(style("markup.heading.2"), Some(Style(H::Heading)));
        assert_eq!(style("text.emphasis"), Some(Style(H::Emphasis)));
        assert_eq!(style("text.strong"), Some(Style(H::Strong)));
        assert_eq!(style("text.literal"), Some(Style(H::Code)));
        assert_eq!(style("markup.quote"), Some(Style(H::Quote)));
        assert_eq!(style("text.reference"), Some(Style(H::Link)));
        assert_eq!(style("text.uri"), Some(Style(H::LinkUrl)));
        assert_eq!(style("markup.link.label"), Some(Style(H::Link)));
        assert_eq!(style("tag.error"), Some(Style(H::Tag)));
        assert_eq!(style("none"), Some(Mask));
        assert_eq!(style("embedded"), Some(Mask));
    }

    #[test]
    fn unknown_names_produce_nothing() {
        for name in ["", "spell", "_private", "injection.content", "glimmer"] {
            assert_eq!(role_for_capture(name), None, "{name}");
        }
    }

    #[test]
    fn every_class_has_a_theme_key_and_a_table_entry() {
        for highlight in Highlight::ALL {
            assert!(
                CAPTURE_TABLE
                    .iter()
                    .any(|(_, role)| *role == Style(highlight)),
                "no capture maps to {highlight:?}"
            );
            assert_ne!(highlight.theme_key(), "");
            // A capture named like the class is that class.
            assert_eq!(
                role_for_capture(highlight.theme_key()),
                Some(Style(highlight)),
                "{highlight:?}"
            );
        }
        let keys: std::collections::HashSet<_> =
            Highlight::ALL.iter().map(|h| h.theme_key()).collect();
        assert_eq!(keys.len(), Highlight::ALL.len());
    }

    #[test]
    fn a_class_falls_back_to_the_class_that_colored_its_text_before_it() {
        let keys = |highlight: Highlight| highlight.theme_keys();
        assert_eq!(keys(H::Keyword), ["keyword"]);
        assert_eq!(keys(H::Heading), ["heading", "keyword"]);
        assert_eq!(keys(H::Link), ["link", "function"]);
        assert_eq!(keys(H::LinkUrl), ["link_url", "link", "attribute"]);
        assert_eq!(keys(H::Emphasis), ["emphasis", "type"]);
        assert_eq!(keys(H::Strong), ["strong", "constant"]);
        assert_eq!(keys(H::Code), ["code", "string"]);
        assert_eq!(keys(H::StringEscape), ["string_escape", "constant"]);
        assert_eq!(keys(H::CommentDoc), ["comment_doc", "comment"]);
        // Quoted text had no color of its own, so it keeps the editor's.
        assert_eq!(keys(H::Quote), ["quote"]);
    }

    #[test]
    fn innermost_capture_wins() {
        let mut input = [
            raw(0, 10, Style(H::Attribute), 0, 0),
            raw(3, 6, Style(H::String), 0, 1),
        ];
        assert_eq!(
            spans(&flatten(&mut input)),
            [
                (0, 3, H::Attribute),
                (3, 6, H::String),
                (6, 10, H::Attribute)
            ]
        );
    }

    #[test]
    fn same_range_prefers_depth_then_later_pattern() {
        let mut input = [
            raw(0, 4, Style(H::Variable), 0, 0),
            raw(0, 4, Style(H::Function), 0, 5),
            raw(0, 4, Style(H::Type), 0, 2),
        ];
        assert_eq!(spans(&flatten(&mut input)), [(0, 4, H::Function)]);

        let mut input = [
            raw(0, 4, Style(H::Keyword), 1, 0),
            raw(0, 4, Style(H::Function), 0, 9),
        ];
        assert_eq!(spans(&flatten(&mut input)), [(0, 4, H::Keyword)]);
    }

    #[test]
    fn mask_clears_the_enclosing_style() {
        let mut input = [
            raw(0, 20, Style(H::String), 0, 0),
            raw(5, 15, Mask, 0, 1),
            raw(7, 9, Style(H::Keyword), 1, 0),
        ];
        assert_eq!(
            spans(&flatten(&mut input)),
            [(0, 5, H::String), (7, 9, H::Keyword), (15, 20, H::String)]
        );
    }

    #[test]
    fn partial_overlap_gives_the_region_to_the_later_start() {
        let mut input = [
            raw(0, 10, Style(H::String), 0, 0),
            raw(5, 15, Style(H::Comment), 0, 0),
        ];
        assert_eq!(
            spans(&flatten(&mut input)),
            [(0, 5, H::String), (5, 15, H::Comment)]
        );
    }

    #[test]
    fn touching_spans_of_one_class_merge() {
        let mut input = [
            raw(0, 1, Style(H::Punctuation), 0, 0),
            raw(1, 2, Style(H::Punctuation), 0, 0),
            raw(2, 3, Style(H::Operator), 0, 1),
        ];
        assert_eq!(
            spans(&flatten(&mut input)),
            [(0, 2, H::Punctuation), (2, 3, H::Operator)]
        );
    }
}
