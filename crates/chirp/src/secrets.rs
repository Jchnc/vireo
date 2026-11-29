//! The secrets a request carries in plain sight: the values of headers that sign in (such as
//! `Authorization`) and the password or key in an address. A history that is kept in a file must
//! not keep them there. Here they are found, and each is replaced by a placeholder that names
//! where the secret is kept instead, which is the caller's to choose (the keychain of the system,
//! for Vireo). The placeholder is a variable that nothing defines, so a request that lost its
//! secret fails to be sent rather than being sent without it.
//!
//! A body is searched by what it says its kind is, and a value is a secret there when the name it
//! is given says so, the way a variable's name does (see [`looks_secret`]): the members of a JSON
//! object, the fields of a form, the parts of a multipart body and the elements of an XML
//! document. A value that is not named so is kept out of a file by being made a variable, which
//! the environment can keep in the keychain, or by being marked: the person picks the value and
//! its text is swapped for a placeholder of its own, so the mark lives in the text and goes where
//! the text goes. A stored copy of a request keeps such a placeholder as it is
//! ([`reveal`] puts back only what [`conceal`] took out); the request that is about to be sent
//! has them all filled in ([`resolve`]).

use std::ops::Range;

use crate::model::Request;
use crate::vars::{Piece, pieces};

mod body;

/// What a placeholder begins with, up to the id of the secret.
const OPENING: &str = "{{vireo-secret:";

/// What a placeholder ends with.
const CLOSING: &str = "}}";

/// The headers whose value is a secret, in lower case.
const HEADERS: [&str; 8] = [
    "authorization",
    "proxy-authorization",
    "cookie",
    "x-api-key",
    "api-key",
    "x-auth-token",
    "x-access-token",
    "x-csrf-token",
];

/// The parameters of a query whose value is a secret, in lower case.
const PARAMETERS: [&str; 12] = [
    "access_token",
    "refresh_token",
    "id_token",
    "api_key",
    "apikey",
    "api-key",
    "client_secret",
    "secret",
    "password",
    "passwd",
    "token",
    "key",
];

/// The words that begin a sign-in header's value and are not secret themselves.
const SCHEMES: [&str; 5] = ["bearer", "basic", "digest", "token", "negotiate"];

/// An id for a secret to be kept under: random, so that it says nothing of the secret.
///
/// # Panics
/// When the system has no source of random numbers, which it always has.
pub fn fresh_id() -> String {
    use std::fmt::Write as _;
    let mut bytes = [0_u8; 12];
    getrandom::fill(&mut bytes).expect("the system gives random numbers");
    bytes.iter().fold(String::new(), |mut id, byte| {
        let _ = write!(id, "{byte:02x}");
        id
    })
}

/// The placeholder that stands for secret `id`.
pub fn placeholder(id: &str) -> String {
    format!("{OPENING}{id}{CLOSING}")
}

/// Whether `text` holds anything that is a secret: some text that is not a variable and not only
/// the name of a way to sign in. `Bearer {{token}}` holds none, its secret is the variable's.
fn is_secret(text: &str) -> bool {
    pieces(text).iter().any(|piece| match piece {
        Piece::Text(text) => {
            let word = text.trim();
            !word.is_empty()
                && !SCHEMES
                    .iter()
                    .any(|scheme| word.eq_ignore_ascii_case(scheme))
        }
        Piece::Variable { .. } => false,
    })
}

/// The parts of the address that are secret, as byte ranges in order: the password of the user
/// info, and the value of each sensitive parameter of the query.
fn address_secrets(url: &str) -> Vec<Range<usize>> {
    let mut found = address_places(url);
    found.retain(|range| !range.is_empty() && is_secret(&url[range.clone()]));
    found
}

/// Where the address keeps what is secret in it, whatever those places hold now.
fn address_places(url: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let authority_start = url.find("://").map_or(0, |at| at + 3);
    let authority_end = url[authority_start..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |at| authority_start + at);
    let authority = &url[authority_start..authority_end];
    if let Some(at) = authority.rfind('@')
        && let Some(colon) = authority[..at].find(':')
    {
        let start = authority_start + colon + 1;
        found.push(start..authority_start + at);
    }
    if let Some(question) = url[authority_end..].find('?') {
        let query_start = authority_end + question + 1;
        let query_end = url[query_start..]
            .find('#')
            .map_or(url.len(), |at| query_start + at);
        let mut start = query_start;
        for pair in url[query_start..query_end].split('&') {
            if let Some((name, value)) = pair.split_once('=')
                && PARAMETERS
                    .iter()
                    .any(|known| name.eq_ignore_ascii_case(known))
            {
                let from = start + name.len() + 1;
                found.push(from..from + value.len());
            }
            start += pair.len() + 1;
        }
    }
    found
}

/// Replaces each secret of `request` by what `keep` says stands for it: the id of the place it is
/// kept at, or `None` when it could not be kept, which drops it.
pub fn conceal(request: &mut Request, keep: &mut impl FnMut(&str) -> Option<String>) {
    let mut stand_for = |secret: &str| keep(secret).map_or_else(String::new, |id| placeholder(&id));
    for header in &mut request.headers {
        let sensitive = HEADERS
            .iter()
            .any(|name| header.name.eq_ignore_ascii_case(name));
        if sensitive && is_secret(&header.value) {
            header.value = stand_for(&header.value);
        }
    }
    let spans = address_secrets(&request.url);
    let stand_ins: Vec<String> = spans
        .iter()
        .map(|span| stand_for(&request.url[span.clone()]))
        .collect();
    // Back to front, so that a replacement does not move the spans before it.
    for (span, stand_in) in spans.into_iter().zip(stand_ins).rev() {
        request.url.replace_range(span, &stand_in);
    }
    let spans = body::secrets(request);
    let stand_ins: Vec<String> = spans
        .iter()
        .map(|span| stand_for(&request.body[span.clone()]))
        .collect();
    for (span, stand_in) in spans.into_iter().zip(stand_ins).rev() {
        request.body.replace_range(span, &stand_in);
    }
}

/// Puts back the secrets that [`conceal`] took out of `request`, where `lookup` knows them by id;
/// the others stay placeholders. A placeholder anywhere else was put there by a person, to keep
/// that value out of the files, so it stays one: see [`resolve`] for sending.
pub fn reveal(request: &mut Request, lookup: &mut impl FnMut(&str) -> Option<String>) {
    for header in &mut request.headers {
        if HEADERS
            .iter()
            .any(|name| header.name.eq_ignore_ascii_case(name))
        {
            header.value = reveal_text(&header.value, lookup);
        }
    }
    let places = address_places(&request.url);
    reveal_places(&mut request.url, places, lookup);
    let places = body::places(request);
    reveal_places(&mut request.body, places, lookup);
}

/// Fills in the placeholders that lie in `places` of `text`, which are in order and apart.
fn reveal_places(
    text: &mut String,
    places: Vec<Range<usize>>,
    lookup: &mut impl FnMut(&str) -> Option<String>,
) {
    // Back to front, so that a replacement does not move the places before it.
    for place in places.into_iter().rev() {
        let revealed = reveal_text(&text[place.clone()], lookup);
        if revealed != text[place.clone()] {
            text.replace_range(place, &revealed);
        }
    }
}

/// Puts back every secret of `request` that `lookup` knows by id, wherever its placeholder is:
/// the request as it is sent.
pub fn resolve(request: &mut Request, lookup: &mut impl FnMut(&str) -> Option<String>) {
    for header in &mut request.headers {
        header.value = reveal_text(&header.value, lookup);
    }
    request.url = reveal_text(&request.url, lookup);
    request.body = reveal_text(&request.body, lookup);
}

/// Where the placeholders are in `text`, as byte ranges in order.
pub fn placeholders(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(open) = text[at..].find(OPENING).map(|offset| at + offset) {
        let after = open + OPENING.len();
        let Some(close) = text[after..].find(CLOSING).map(|offset| after + offset) else {
            break;
        };
        if close > after {
            found.push(open..close + CLOSING.len());
        }
        at = close + CLOSING.len();
    }
    found
}

/// The id of the secret when `text` is a placeholder and nothing else.
pub fn placeholder_id(text: &str) -> Option<&str> {
    let id = text.strip_prefix(OPENING)?.strip_suffix(CLOSING)?;
    (!id.is_empty() && !id.contains(CLOSING)).then_some(id)
}

/// Whether `text` is a value that should be kept in a keychain: some text that is not a variable,
/// not a placeholder already, and not only the name of a way to sign in.
pub fn is_plain_secret(text: &str) -> bool {
    placeholder_id(text).is_none() && is_secret(text)
}

/// `text` with the placeholders that `lookup` knows by id replaced by their secrets.
pub fn reveal_text(text: &str, lookup: &mut impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find(OPENING) {
        let after = &rest[open + OPENING.len()..];
        let Some(close) = after.find(CLOSING) else {
            break;
        };
        out.push_str(&rest[..open]);
        match lookup(&after[..close]) {
            Some(secret) => out.push_str(&secret),
            None => out.push_str(&rest[open..open + OPENING.len() + close + CLOSING.len()]),
        }
        rest = &after[close + CLOSING.len()..];
    }
    out.push_str(rest);
    out
}

/// The ids of the secrets whose placeholders `request` holds.
pub fn ids(request: &Request) -> Vec<String> {
    let texts = request
        .headers
        .iter()
        .map(|header| header.value.as_str())
        .chain([request.url.as_str(), request.body.as_str()]);
    texts.flat_map(ids_in).collect()
}

/// The ids of the secrets whose placeholders `text` holds.
pub fn ids_in(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find(OPENING) {
        let after = &rest[open + OPENING.len()..];
        let Some(close) = after.find(CLOSING) else {
            break;
        };
        found.push(after[..close].to_owned());
        rest = &after[close + CLOSING.len()..];
    }
    found
}

/// The texts of `request` that can hold a secret or its placeholder: the values of the headers,
/// the address and the body.
fn texts_mut(request: &mut Request) -> impl Iterator<Item = &mut String> {
    request
        .headers
        .iter_mut()
        .map(|header| &mut header.value)
        .chain([&mut request.url, &mut request.body])
}

/// The secrets that the placeholders of `request` stand for, as pairs of secret and id, as far as
/// `secret_of` knows them by id: the longest first, so that one that holds another is found whole.
pub fn marks(
    request: &Request,
    secret_of: &mut impl FnMut(&str) -> Option<String>,
) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = ids(request)
        .into_iter()
        .filter_map(|id| {
            let secret = secret_of(&id)?;
            (!secret.trim().is_empty()).then_some((secret, id))
        })
        .collect();
    found.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
    found.dedup_by(|a, b| a.0 == b.0);
    found
}

/// Swaps the plain copies of the secrets in `marks` that `request` still holds for their
/// placeholders: the copy of a request that is kept beside the one that was marked, as the file
/// had it, must not hold what the other has put in the keychain. Gives the ids it swapped in.
pub fn hide(request: &mut Request, marks: &[(String, String)]) -> Vec<String> {
    let mut hidden = Vec::new();
    for text in texts_mut(request) {
        if let Some(swapped) = hide_in(text, marks, &mut hidden) {
            *text = swapped;
        }
    }
    hidden.sort();
    hidden.dedup();
    hidden
}

/// `text` with each secret of `marks` swapped for its placeholder, or `None` when it holds none.
/// A placeholder that is already there is not looked into.
fn hide_in(text: &str, marks: &[(String, String)], hidden: &mut Vec<String>) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    let mut changed = false;
    while let Some(letter) = text[at..].chars().next() {
        let rest = &text[at..];
        let held = rest
            .starts_with(OPENING)
            .then(|| rest.find(CLOSING))
            .flatten();
        if let Some(end) = held {
            let end = end + CLOSING.len();
            out.push_str(&rest[..end]);
            at += end;
        } else if let Some((secret, id)) = marks.iter().find(|(secret, _)| rest.starts_with(secret))
        {
            out.push_str(&placeholder(id));
            hidden.push(id.clone());
            at += secret.len();
            changed = true;
        } else {
            out.push(letter);
            at += letter.len_utf8();
        }
    }
    changed.then_some(out)
}

/// Puts back, wherever `request` has them, the secrets of the placeholders among `only` that
/// `lookup` knows by id: what [`hide`] swapped out.
pub fn show(
    request: &mut Request,
    only: &[String],
    lookup: &mut impl FnMut(&str) -> Option<String>,
) {
    let mut lookup = |id: &str| {
        only.iter()
            .any(|one| one == id)
            .then(|| lookup(id))
            .flatten()
    };
    for text in texts_mut(request) {
        *text = reveal_text(text, &mut lookup);
    }
}

/// How many values of the body of `request` are kept in the keychain, or will be: the ones
/// named like a secret that are in plain text, and the placeholders of values that were marked.
pub fn kept_in_body(request: &Request) -> usize {
    body::secrets(request).len() + placeholders(&request.body).len()
}

/// Whether `request` holds a secret in plain text.
pub fn holds_secret(request: &Request) -> bool {
    request.headers.iter().any(|header| {
        HEADERS
            .iter()
            .any(|name| header.name.eq_ignore_ascii_case(name))
            && is_secret(&header.value)
    }) || !address_secrets(&request.url).is_empty()
        || !body::secrets(request).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Header;

    fn request(url: &str, headers: &[(&str, &str)]) -> Request {
        Request {
            url: url.to_owned(),
            headers: headers
                .iter()
                .map(|(name, value)| Header::new(*name, *value))
                .collect(),
            ..Request::get(url)
        }
    }

    /// Conceals with ids `s1`, `s2`, ... and returns what was kept.
    fn concealed(request: &mut Request) -> Vec<String> {
        let mut kept = Vec::new();
        conceal(request, &mut |secret| {
            kept.push(secret.to_owned());
            Some(format!("s{}", kept.len()))
        });
        kept
    }

    #[test]
    fn the_values_of_headers_that_sign_in_are_secret() {
        let mut one = request(
            "http://a/x",
            &[
                ("Authorization", "Bearer abc"),
                ("accept", "text/plain"),
                ("X-API-KEY", "k"),
            ],
        );
        let kept = concealed(&mut one);
        assert_eq!(kept, ["Bearer abc", "k"]);
        assert_eq!(one.headers[0].value, "{{vireo-secret:s1}}");
        assert_eq!(one.headers[1].value, "text/plain");
        assert_eq!(one.headers[2].value, "{{vireo-secret:s2}}");
    }

    #[test]
    fn variables_are_not_secrets_and_neither_is_the_name_of_a_scheme() {
        let mut one = request(
            "http://a/x?token={{token}}",
            &[("Authorization", "Bearer {{token}}"), ("Cookie", "{{jar}}")],
        );
        assert!(!holds_secret(&one));
        assert_eq!(concealed(&mut one), Vec::<String>::new());
        assert_eq!(one.headers[0].value, "Bearer {{token}}");
    }

    #[test]
    fn the_password_and_the_keys_of_an_address_are_secret() {
        let mut one = request(
            "https://ana:hunter2@api.test:8080/v1/items?page=2&api_key=abc&Token=def#top",
            &[],
        );
        let kept = concealed(&mut one);
        assert_eq!(kept, ["hunter2", "abc", "def"]);
        assert_eq!(
            one.url,
            "https://ana:{{vireo-secret:s1}}@api.test:8080/v1/items?page=2&api_key={{vireo-secret:s2}}&Token={{vireo-secret:s3}}#top"
        );
        // A user without a password has nothing to hide, and an address without a scheme works.
        let mut plain = request("https://ana@api.test/x?q=1", &[]);
        assert!(!holds_secret(&plain));
        assert_eq!(concealed(&mut plain), Vec::<String>::new());
        let mut bare = request("localhost:3000/x?key=k", &[]);
        assert_eq!(concealed(&mut bare), ["k"]);
    }

    #[test]
    fn secrets_come_back_where_they_were_and_unknown_ones_stay_placeholders() {
        let mut one = request(
            "https://ana:hunter2@api.test/x?api_key=abc",
            &[("Authorization", "Bearer abc")],
        );
        let original = one.clone();
        let kept = concealed(&mut one);
        let lookup = |id: &str| {
            let at: usize = id[1..].parse().ok()?;
            kept.get(at - 1).cloned()
        };
        let mut back = one.clone();
        reveal(&mut back, &mut |id| lookup(id));
        assert_eq!(back, original);

        let mut lost = one.clone();
        reveal(&mut lost, &mut |id| {
            (id == "s2").then(|| "hunter2".to_owned())
        });
        assert_eq!(
            lost.url,
            "https://ana:hunter2@api.test/x?api_key={{vireo-secret:s3}}"
        );
        assert_eq!(ids(&one), ["s1", "s2", "s3"]);
    }

    #[test]
    fn a_secret_that_could_not_be_kept_is_dropped_not_written() {
        let mut one = request("http://a/x", &[("Authorization", "Bearer abc")]);
        conceal(&mut one, &mut |_| None);
        assert_eq!(one.headers[0].value, "");
        assert!(!holds_secret(&one));
    }

    #[test]
    fn a_value_is_a_placeholder_only_when_it_is_nothing_else() {
        assert_eq!(placeholder_id("{{vireo-secret:ab12}}"), Some("ab12"));
        assert_eq!(placeholder_id("Bearer {{vireo-secret:ab12}}"), None);
        assert_eq!(placeholder_id("{{vireo-secret:}}"), None);
        assert_eq!(placeholder_id("{{token}}"), None);
        assert!(is_plain_secret("hunter2"));
        assert!(!is_plain_secret("{{vireo-secret:ab12}}"));
        assert!(!is_plain_secret("{{token}}"));
        assert!(!is_plain_secret(""));
        assert_eq!(ids_in("a{{vireo-secret:x}}b{{vireo-secret:y}}"), ["x", "y"]);
    }

    #[test]
    fn a_request_with_a_placeholder_holds_no_plain_secret() {
        let one = request("http://a/x", &[("Authorization", "{{vireo-secret:s1}}")]);
        assert!(!holds_secret(&one));
        assert_eq!(ids(&one), ["s1"]);
    }

    fn with_body(content_type: &str, body: &str) -> Request {
        Request {
            method: "POST".to_owned(),
            body: body.to_owned(),
            ..request("http://a/x", &[("Content-Type", content_type)])
        }
    }

    #[test]
    fn the_members_of_a_json_body_named_like_a_secret_are_secret() {
        let text = r#"{"user": "ana", "password": "hunter2", "nested": {"clientSecret": "a\"b", "api_key": "{{key}}", "pin": 1234}, "tokens": ["x"]}"#;
        let mut one = with_body("application/json", text);
        let kept = concealed(&mut one);
        assert_eq!(kept, ["hunter2", r#"a\"b"#]);
        assert_eq!(
            one.body,
            r#"{"user": "ana", "password": "{{vireo-secret:s1}}", "nested": {"clientSecret": "{{vireo-secret:s2}}", "api_key": "{{key}}", "pin": 1234}, "tokens": ["x"]}"#
        );
        assert!(!holds_secret(&one));
        assert_eq!(ids(&one), ["s1", "s2"]);
        let mut back = one.clone();
        reveal(&mut back, &mut |id| {
            Some(kept[id[1..].parse::<usize>().ok()? - 1].clone())
        });
        assert_eq!(back.body, text);
    }

    #[test]
    fn a_body_that_is_not_valid_json_yet_is_searched_as_far_as_it_goes() {
        let mut one = with_body("", "{\"password\" : \"hunter2\", \"a\": \"unfinished");
        assert!(holds_secret(&one));
        assert_eq!(concealed(&mut one), ["hunter2"]);
        let mut none = with_body("", "{\"password\": \"unfinished");
        assert!(!holds_secret(&none));
        assert_eq!(concealed(&mut none), Vec::<String>::new());
    }

    #[test]
    fn the_fields_of_a_form_named_like_a_secret_are_secret() {
        let mut one = with_body(
            "application/x-www-form-urlencoded; charset=utf-8",
            "grant_type=password&client%5Fsecret=abc%21&user=ana&Password=hunter2\n",
        );
        let kept = concealed(&mut one);
        assert_eq!(kept, ["abc%21", "hunter2"]);
        assert_eq!(
            one.body,
            "grant_type=password&client%5Fsecret={{vireo-secret:s1}}&user=ana&Password={{vireo-secret:s2}}\n"
        );
    }

    #[test]
    fn the_text_parts_of_a_multipart_body_named_like_a_secret_are_secret() {
        let body = "--B\r\nContent-Disposition: form-data; name=\"user\"\r\n\r\nana\r\n--B\r\nContent-Disposition: form-data; name=\"password\"\r\n\r\nhunter2\r\n--B\r\nContent-Disposition: form-data; name=\"key\"; filename=\"k.pem\"\r\n\r\n< ./k.pem\r\n--B--";
        let mut one = with_body("multipart/form-data; boundary=B", body);
        assert_eq!(concealed(&mut one), ["hunter2"]);
        assert!(one.body.contains("\r\n\r\n{{vireo-secret:s1}}\r\n--B\r\n"));
        assert!(one.body.contains("< ./k.pem"));
        // The tab writes its own boundary and bare line feeds.
        let mut tab = with_body(
            "multipart/form-data; boundary=VireoFormBoundary",
            "--VireoFormBoundary\nContent-Disposition: form-data; name=\"passphrase\"\n\nopen sesame\n--VireoFormBoundary--",
        );
        assert_eq!(concealed(&mut tab), ["open sesame"]);
    }

    #[test]
    fn the_elements_of_an_xml_body_named_like_a_secret_are_secret() {
        let mut one = with_body(
            "application/xml",
            "<login><user>ana</user><ns:Password> hunter2 </ns:Password><token>{{t}}</token><key/></login>",
        );
        assert_eq!(concealed(&mut one), ["hunter2"]);
        assert_eq!(
            one.body,
            "<login><user>ana</user><ns:Password> {{vireo-secret:s1}} </ns:Password><token>{{t}}</token><key/></login>"
        );
    }

    #[test]
    fn other_bodies_are_left_alone() {
        let mut text = with_body("text/plain", "password=hunter2");
        assert!(!holds_secret(&text));
        assert_eq!(concealed(&mut text), Vec::<String>::new());
        // Without a content type a body is known by how it starts.
        let mut json = with_body("", r#"["a", {"secret": "s"}]"#);
        assert_eq!(concealed(&mut json), ["s"]);
        let mut secret_less = with_body("application/json", r#"{"keyboard": "qwerty"}"#);
        assert!(!holds_secret(&secret_less));
        assert_eq!(concealed(&mut secret_less), Vec::<String>::new());
    }

    #[test]
    fn a_value_marked_by_a_person_keeps_its_placeholder_until_the_request_is_sent() {
        let body =
            r#"{"user": "ana", "note": "{{vireo-secret:m1}}", "password": "{{vireo-secret:s1}}"}"#;
        let mut one = with_body("application/json", body);
        one.headers
            .push(Header::new("X-Signature", "{{vireo-secret:m2}}"));
        one.headers
            .push(Header::new("Authorization", "{{vireo-secret:s2}}"));
        let lookup = |id: &str| Some(format!("<{id}>"));

        // Stored copies get back what was taken out of them, and nothing else.
        let mut stored = one.clone();
        reveal(&mut stored, &mut |id| lookup(id));
        assert_eq!(
            stored.body,
            r#"{"user": "ana", "note": "{{vireo-secret:m1}}", "password": "<s1>"}"#
        );
        assert_eq!(stored.headers[1].value, "{{vireo-secret:m2}}");
        assert_eq!(stored.headers[2].value, "<s2>");
        assert_eq!(ids(&stored), ["m2", "m1"]);

        // What is sent has them all.
        resolve(&mut one, &mut |id| lookup(id));
        assert_eq!(
            one.body,
            r#"{"user": "ana", "note": "<m1>", "password": "<s1>"}"#
        );
        assert_eq!(one.headers[1].value, "<m2>");
    }

    #[test]
    fn a_marked_value_stays_a_placeholder_in_the_address_too() {
        let mut one = request(
            "https://api.test/x?sig={{vireo-secret:m1}}&api_key={{vireo-secret:s1}}",
            &[],
        );
        reveal(&mut one, &mut |id| Some(format!("<{id}>")));
        assert_eq!(
            one.url,
            "https://api.test/x?sig={{vireo-secret:m1}}&api_key=<s1>"
        );
    }

    #[test]
    fn placeholders_are_found_where_they_are_and_counted_with_the_secrets_of_a_body() {
        let text =
            "a{{vireo-secret:x}}b{{token}}{{vireo-secret:}}{{vireo-secret:y}}{{vireo-secret:z";
        let found = placeholders(text);
        assert_eq!(found, [1..19, 46..64]);
        assert_eq!(&text[found[1].clone()], "{{vireo-secret:y}}");
        assert_eq!(placeholders("").len(), 0);

        let marked = with_body(
            "application/json",
            r#"{"password": "hunter2", "note": "{{vireo-secret:m1}}", "a": "{{vireo-secret:m2}}"}"#,
        );
        assert_eq!(kept_in_body(&marked), 3);
        assert_eq!(kept_in_body(&with_body("text/plain", "plain")), 0);
    }

    #[test]
    fn the_copy_beside_a_marked_request_is_hidden_and_shown_by_the_marks() {
        let mut marked = request("http://a/x?q=1", &[("X-Sig", "{{vireo-secret:m1}}")]);
        marked.body = "name={{vireo-secret:m2}}&n={{vireo-secret:m1}}".to_owned();
        let secrets = |id: &str| match id {
            "m1" => Some("sig-9".to_owned()),
            "m2" => Some("ana".to_owned()),
            _ => None,
        };
        let found = marks(&marked, &mut |id| secrets(id));
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].0, "sig-9", "the longest first");

        let mut file = request("http://a/x?q=1", &[("X-Sig", "sig-9")]);
        file.body = "name=ana&n=sig-9&other=banana".to_owned();
        let original = file.clone();
        let hidden = hide(&mut file, &found);
        assert_eq!(hidden, ["m1", "m2"]);
        assert_eq!(file.headers[0].value, "{{vireo-secret:m1}}");
        assert!(
            !file.body.contains("sig-9") && !file.body.contains("name=ana"),
            "{}",
            file.body
        );
        // A placeholder that is there already is not looked into.
        assert_eq!(
            hide(&mut file, &found),
            Vec::<String>::new(),
            "nothing is left to swap"
        );

        show(&mut file, &hidden, &mut |id| secrets(id));
        assert_eq!(file, original);
        let mut some = file.clone();
        hide(&mut some, &found);
        show(&mut some, &["m2".to_owned()], &mut |id| secrets(id));
        assert_eq!(some.headers[0].value, "{{vireo-secret:m1}}");
        assert!(some.body.starts_with("name=ana&n={{vireo-secret:m1}}"));
    }

    #[test]
    fn a_mark_that_is_not_known_or_is_blank_hides_nothing() {
        let marked = request(
            "http://a/x",
            &[("X", "{{vireo-secret:m1}} {{vireo-secret:m2}}")],
        );
        let found = marks(&marked, &mut |id| (id == "m2").then(|| "  ".to_owned()));
        assert_eq!(found.len(), 0);
        let mut file = request("http://a/x", &[("X", "  ")]);
        assert_eq!(hide(&mut file, &found).len(), 0);
    }
}
