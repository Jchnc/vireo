//! The names that stand for more than an element: each is the abbreviation it is short for.
//!
//! An element named so takes what the abbreviation writes, with whatever follows its name
//! added, so `a:link.btn` is `a[href=http://]` with a class. A name may lead to another, such
//! as `input:c` to `inp` to `input`, and an element is not looked up again inside what it
//! was found by.

/// The abbreviation `name` stands for.
pub(super) fn lookup(name: &str) -> Option<&'static str> {
    inputs(name)
        .or_else(|| links(name))
        .or_else(|| elements(name))
}

/// The elements that have attributes of their own.
fn elements(name: &str) -> Option<&'static str> {
    Some(match name {
        "a" => "a[href]",
        "a:link" => "a[href=http://]",
        "a:mail" => "a[href=mailto:]",
        "a:tel" => "a[href=tel:+]",
        "abbr" => "abbr[title]",
        "acr" | "acronym" => "acronym[title]",
        "adr" => "address",
        "area" => "area[shape coords href alt]",
        "area:c" => "area[shape=circle]",
        "area:d" => "area[shape=default]",
        "area:p" => "area[shape=poly]",
        "area:r" => "area[shape=rect]",
        "art" => "article",
        "audio" => "audio[src]",
        "base" => "base[href]",
        "bdo" => "bdo[dir]",
        "bdo:l" => "bdo[dir=ltr]",
        "bdo:r" => "bdo[dir=rtl]",
        "bq" => "blockquote",
        "btn" => "button",
        "btn:b" | "button:b" => "button[type=button]",
        "btn:r" | "button:r" => "button[type=reset]",
        "btn:s" | "button:s" => "button[type=submit]",
        "cap" => "caption",
        "colg" => "colgroup",
        "det" => "details",
        "datal" => "datalist",
        "dlg" => "dialog",
        "emb" | "embed" => "embed[src type]",
        "fig" => "figure",
        "figc" => "figcaption",
        "fset" | "fst" => "fieldset",
        "form" => "form[action]",
        "form:get" => "form[action method=get]",
        "form:post" => "form[action method=post]",
        "ftr" => "footer",
        "hdr" => "header",
        "ifr" | "iframe" => "iframe[src frameborder=0]",
        "img" => "img[src alt]",
        "label" => "label[for]",
        "leg" => "legend",
        "map" => "map[name]",
        "meta:compat" | "meta:edge" => "meta[http-equiv=X-UA-Compatible content=\"IE=edge\"]",
        "meta:redirect" => "meta[http-equiv=refresh content=\"0; url=http://example.com\"]",
        "meta:utf" => "meta[http-equiv=Content-Type content=\"text/html;charset=UTF-8\"]",
        "meta:vp" => "meta[name=viewport content=\"width=device-width, initial-scale=1.0\"]",
        "mn" => "main",
        "obj" | "object" => "object[data type]",
        "opt" | "option" => "option[value]",
        "optg" => "optgroup",
        "out" => "output",
        "param" => "param[name value]",
        "pic" => "picture",
        "prog" => "progress",
        "script:src" => "script[src]",
        "sect" => "section",
        "select" => "select[name id]",
        "select:d" | "select:disabled" => "select[disabled]",
        "source" => "source[src type]",
        "str" => "strong",
        "tarea" | "textarea" => "textarea[name id cols=30 rows=10]",
        "tem" => "template",
        "track" => "track[src]",
        "video" => "video[src]",
        _ => return None,
    })
}

/// The fields of a form.
fn inputs(name: &str) -> Option<&'static str> {
    Some(match name {
        "inp" => "input[name id]",
        "input" => "input[type=text]",
        "input:b" | "input:button" => "input[type=button value]",
        "input:c" | "input:checkbox" => "inp[type=checkbox]",
        "input:color" => "inp[type=color]",
        "input:d" | "input:date" => "inp[type=date]",
        "input:datetime" => "inp[type=datetime]",
        "input:datetime-local" => "inp[type=datetime-local]",
        "input:email" => "inp[type=email]",
        "input:f" | "input:file" => "inp[type=file]",
        "input:h" | "input:hidden" => "input[type=hidden name]",
        "input:i" | "input:image" => "input[type=image src alt]",
        "input:month" => "inp[type=month]",
        "input:number" => "inp[type=number]",
        "input:p" | "input:password" => "inp[type=password]",
        "input:r" | "input:radio" => "inp[type=radio]",
        "input:range" => "inp[type=range]",
        "input:reset" => "input[type=reset value]",
        "input:s" | "input:submit" => "input[type=submit value]",
        "input:search" => "inp[type=search]",
        "input:t" | "input:text" => "inp[type=text]",
        "input:tel" => "inp[type=tel]",
        "input:time" => "inp[type=time]",
        "input:url" => "inp[type=url]",
        "input:week" => "inp[type=week]",
        _ => return None,
    })
}

/// What a page links to.
fn links(name: &str) -> Option<&'static str> {
    Some(match name {
        "link" => "link[rel=stylesheet href]",
        "link:atom" => "link[rel=alternate type=application/atom+xml title=Atom href=atom.xml]",
        "link:css" => "link[href=style.css]",
        "link:favicon" => "link[rel=\"shortcut icon\" type=image/x-icon href=favicon.ico]",
        "link:mf" => "link[rel=manifest href=manifest.json]",
        "link:print" => "link[href=print.css media=print]",
        "link:rss" => "link[rel=alternate type=application/rss+xml title=RSS href=rss.xml]",
        "link:touch" => "link[rel=apple-touch-icon href=favicon.png]",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_leads_on_ends_at_a_plain_one() {
        let mut name = "input:c";
        for _ in 0..4 {
            let Some(next) = lookup(name) else { break };
            name = next.split('[').next().unwrap();
        }
        assert_eq!(name, "input");
    }
}
