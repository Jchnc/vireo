//! The skeletons of whole pages: `!` and `html:5`, and the older doctypes.

use crate::output::Output;

/// What differs between the skeletons.
struct Page {
    doctype: &'static str,
    html: &'static str,
    charset: &'static str,
    close_meta: &'static str,
    viewport: bool,
}

const HTML5: Page = Page {
    doctype: "<!DOCTYPE html>",
    html: "<html lang=\"en\">",
    charset: "<meta charset=\"UTF-8\">",
    close_meta: "",
    viewport: true,
};

const HTML4_TRANSITIONAL: Page = Page {
    doctype: "<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 4.01 Transitional//EN\" \"http://www.w3.org/TR/html4/loose.dtd\">",
    html: "<html lang=\"en\">",
    charset: "<meta http-equiv=\"Content-Type\" content=\"text/html;charset=UTF-8\">",
    close_meta: "",
    viewport: false,
};

const HTML4_STRICT: Page = Page {
    doctype: "<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 4.01//EN\" \"http://www.w3.org/TR/html4/strict.dtd\">",
    ..HTML4_TRANSITIONAL
};

const XHTML_TRANSITIONAL: Page = Page {
    doctype: "<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Transitional//EN\" \"http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd\">",
    html: "<html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"en\">",
    charset: "<meta http-equiv=\"Content-Type\" content=\"text/html;charset=UTF-8\"",
    close_meta: " />",
    viewport: false,
};

const XHTML_STRICT: Page = Page {
    doctype: "<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Strict//EN\" \"http://www.w3.org/TR/xhtml1/DTD/xhtml1-strict.dtd\">",
    ..XHTML_TRANSITIONAL
};

/// The page that `abbreviation` stands for, with the cursor in the body.
pub(super) fn page(abbreviation: &str) -> Option<Output> {
    let page = match abbreviation {
        "!" | "html:5" => HTML5,
        "html:4t" => HTML4_TRANSITIONAL,
        "html:4s" => HTML4_STRICT,
        "html:xt" => XHTML_TRANSITIONAL,
        "html:xs" => XHTML_STRICT,
        _ => return None,
    };
    let mut out = Output::new();
    for line in [page.doctype, page.html, "<head>"] {
        out.text(line);
        out.text("\n");
    }
    out.text("\t");
    out.text(page.charset);
    out.text(page.close_meta);
    out.text("\n");
    if page.viewport {
        out.text("\t<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">\n");
    }
    out.text("\t<title>Document</title>\n</head>\n<body>\n\t");
    out.stop("");
    out.text("\n</body>\n</html>");
    Some(out)
}
