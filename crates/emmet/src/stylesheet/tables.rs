//! What the abbreviations of stylesheets stand for: the properties, and the declarations that
//! have a name of their own.

/// The property that `name` is short for.
pub(super) fn property_alias(name: &str) -> Option<&'static str> {
    boxes(name).or_else(|| text(name))
}

/// The properties that lay out boxes: the names that start with `a` to `l`.
fn boxes(name: &str) -> Option<&'static str> {
    Some(match name {
        "ac" => "align-content",
        "ai" => "align-items",
        "as" => "align-self",
        "anim" => "animation",
        "animn" => "animation-name",
        "ar" => "aspect-ratio",
        "b" => "bottom",
        "bd" => "border",
        "bdb" => "border-bottom",
        "bdc" => "border-color",
        "bdcl" => "border-collapse",
        "bdl" => "border-left",
        "bdr" => "border-right",
        "bdrs" => "border-radius",
        "bds" => "border-style",
        "bdsp" => "border-spacing",
        "bdt" => "border-top",
        "bdw" => "border-width",
        "bf" => "backdrop-filter",
        "bg" => "background",
        "bga" => "background-attachment",
        "bgc" => "background-color",
        "bgi" => "background-image",
        "bgp" => "background-position",
        "bgr" => "background-repeat",
        "bgs" => "background-size",
        "bxsh" => "box-shadow",
        "bxz" => "box-sizing",
        "c" => "color",
        "cl" => "clear",
        "cnt" => "content",
        "cur" => "cursor",
        "d" => "display",
        "fil" => "filter",
        "fl" => "float",
        "ff" => "font-family",
        "fs" => "font-style",
        "fv" => "font-variant",
        "fw" => "font-weight",
        "fx" => "flex",
        "fxb" => "flex-basis",
        "fxd" => "flex-direction",
        "fxf" => "flex-flow",
        "fxg" => "flex-grow",
        "fxs" => "flex-shrink",
        "fxw" => "flex-wrap",
        "fz" => "font-size",
        "gc" => "grid-column",
        "gr" => "grid-row",
        "gtc" => "grid-template-columns",
        "gtr" => "grid-template-rows",
        "h" => "height",
        "jc" => "justify-content",
        "ji" => "justify-items",
        "l" => "left",
        "lh" => "line-height",
        "lis" => "list-style",
        "ls" => "letter-spacing",
        _ => return None,
    })
}

/// The properties of spacing, text and effects: the names that start with `m` to `z`.
fn text(name: &str) -> Option<&'static str> {
    Some(match name {
        "m" => "margin",
        "mah" => "max-height",
        "maw" => "max-width",
        "mb" => "margin-bottom",
        "mih" => "min-height",
        "miw" => "min-width",
        "ml" => "margin-left",
        "mr" => "margin-right",
        "mt" => "margin-top",
        "obf" => "object-fit",
        "ol" => "outline",
        "olc" => "outline-color",
        "olo" => "outline-offset",
        "ols" => "outline-style",
        "olw" => "outline-width",
        "op" => "opacity",
        "or" => "order",
        "ov" => "overflow",
        "ovx" => "overflow-x",
        "ovy" => "overflow-y",
        "p" => "padding",
        "pb" => "padding-bottom",
        "pe" => "pointer-events",
        "pl" => "padding-left",
        "pos" => "position",
        "pr" => "padding-right",
        "pt" => "padding-top",
        "q" => "quotes",
        "r" => "right",
        "rsz" => "resize",
        "t" => "top",
        "ta" => "text-align",
        "td" => "text-decoration",
        "te" => "text-overflow",
        "ti" => "text-indent",
        "trf" => "transform",
        "trfo" => "transform-origin",
        "trs" => "transition",
        "ts" => "text-shadow",
        "tt" => "text-transform",
        "us" => "user-select",
        "v" => "visibility",
        "va" => "vertical-align",
        "w" => "width",
        "wc" => "will-change",
        "wob" => "word-break",
        "wos" => "word-spacing",
        "ws" => "white-space",
        "z" => "z-index",
        _ => return None,
    })
}

/// The declaration that `name` is short for, as its property and its value.
pub(super) fn declaration(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "aib" => ("align-items", "baseline"),
        "aic" => ("align-items", "center"),
        "aife" => ("align-items", "flex-end"),
        "aifs" => ("align-items", "flex-start"),
        "ais" => ("align-items", "stretch"),
        "bdn" => ("border", "none"),
        "bgn" => ("background", "none"),
        "bxzb" => ("box-sizing", "border-box"),
        "curp" => ("cursor", "pointer"),
        "db" => ("display", "block"),
        "dc" => ("display", "contents"),
        "df" => ("display", "flex"),
        "dg" => ("display", "grid"),
        "di" => ("display", "inline"),
        "dib" => ("display", "inline-block"),
        "dif" => ("display", "inline-flex"),
        "dn" => ("display", "none"),
        "fll" => ("float", "left"),
        "fln" => ("float", "none"),
        "flr" => ("float", "right"),
        "fsi" => ("font-style", "italic"),
        "fwb" => ("font-weight", "bold"),
        "fwn" => ("font-weight", "normal"),
        "fxdc" => ("flex-direction", "column"),
        "fxdr" => ("flex-direction", "row"),
        "fxww" => ("flex-wrap", "wrap"),
        "jcc" => ("justify-content", "center"),
        "jcfe" => ("justify-content", "flex-end"),
        "jcfs" => ("justify-content", "flex-start"),
        "jcsa" => ("justify-content", "space-around"),
        "jcsb" => ("justify-content", "space-between"),
        "jcse" => ("justify-content", "space-evenly"),
        "m0a" => ("margin", "0 auto"),
        "oln" => ("outline", "none"),
        "ova" => ("overflow", "auto"),
        "ovh" => ("overflow", "hidden"),
        "ovs" => ("overflow", "scroll"),
        "ovv" => ("overflow", "visible"),
        "pen" => ("pointer-events", "none"),
        "posa" => ("position", "absolute"),
        "posf" => ("position", "fixed"),
        "posr" => ("position", "relative"),
        "poss" => ("position", "sticky"),
        "tac" => ("text-align", "center"),
        "taj" => ("text-align", "justify"),
        "tal" => ("text-align", "left"),
        "tar" => ("text-align", "right"),
        "tdn" => ("text-decoration", "none"),
        "tdu" => ("text-decoration", "underline"),
        "usn" => ("user-select", "none"),
        "vam" => ("vertical-align", "middle"),
        "vh" => ("visibility", "hidden"),
        "vv" => ("visibility", "visible"),
        "whn" => ("white-space", "nowrap"),
        _ => return None,
    })
}

/// Whether a number that has no unit is written as it is for `property`.
pub(super) fn is_unitless(property: &str) -> bool {
    matches!(
        property,
        "column-count"
            | "counter-increment"
            | "counter-reset"
            | "fill-opacity"
            | "flex"
            | "flex-grow"
            | "flex-shrink"
            | "flood-opacity"
            | "font-weight"
            | "grid-column"
            | "grid-row"
            | "opacity"
            | "order"
            | "orphans"
            | "stop-opacity"
            | "stroke-opacity"
            | "tab-size"
            | "widows"
            | "z-index"
            | "zoom"
    )
}
