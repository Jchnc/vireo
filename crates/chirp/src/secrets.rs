//! The secrets a request carries in plain sight: the values of headers that sign in (such as
//! `Authorization`) and the password or key in an address. A history that is kept in a file must
//! not keep them there. Here they are found, and each is replaced by a placeholder that names
//! where the secret is kept instead, which is the caller's to choose (the keychain of the system,
//! for Vireo). The placeholder is a variable that nothing defines, so a request that lost its
//! secret fails to be sent rather than being sent without it.
//!
//! Bodies are not searched: what is a secret in a body is not for the client to guess.

use std::ops::Range;

use crate::model::Request;
use crate::vars::{Piece, pieces};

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
    found.retain(|range| !range.is_empty() && is_secret(&url[range.clone()]));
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
}

/// Puts back the secrets of `request` that `lookup` knows by id; the others stay placeholders.
pub fn reveal(request: &mut Request, lookup: &mut impl FnMut(&str) -> Option<String>) {
    for header in &mut request.headers {
        header.value = reveal_text(&header.value, lookup);
    }
    request.url = reveal_text(&request.url, lookup);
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
        .chain([request.url.as_str()]);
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

/// Whether `request` holds a secret in plain text.
pub fn holds_secret(request: &Request) -> bool {
    request.headers.iter().any(|header| {
        HEADERS
            .iter()
            .any(|name| header.name.eq_ignore_ascii_case(name))
            && is_secret(&header.value)
    }) || !address_secrets(&request.url).is_empty()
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
}
