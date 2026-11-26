//! JSON Web Tokens, read but never verified.

use serde_json::Value;

use crate::args::{Input, after_keyword};
use crate::json::{Layout, reformat};
use crate::time::{iso, relative};
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage, base64};

pub(crate) struct Jwt;

/// What a token holds: its header and payload as JSON.
struct Token {
    header: String,
    payload: String,
}

/// One part of the token, from base64url to formatted JSON.
fn part(text: &str) -> Option<String> {
    let bytes = base64::decode(text)?;
    let json = String::from_utf8(bytes).ok()?;
    reformat(&json, Layout::Pretty).ok()
}

/// The token in `text`: three parts divided by dots, the first two JSON.
fn read(text: &str) -> Option<Token> {
    let mut parts = text.trim().split('.');
    let (header, payload) = (parts.next()?, parts.next()?);
    // The signature may be empty, as it is for an unsecured token.
    parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    Some(Token {
        header: part(header)?,
        payload: part(payload)?,
    })
}

/// The claims that are moments, read from the payload.
fn moments(payload: &str, now_ms: i64) -> Vec<Answer> {
    let Ok(Value::Object(claims)) = serde_json::from_str::<Value>(payload) else {
        return Vec::new();
    };
    [
        ("exp", "Expires"),
        ("nbf", "Not valid before"),
        ("iat", "Issued"),
    ]
    .into_iter()
    .filter_map(|(claim, label)| {
        let seconds = claims.get(claim)?.as_i64()?;
        let ms = seconds.checked_mul(1000)?;
        let when = relative(ms, now_ms);
        let note = if claim == "exp" && ms < now_ms {
            format!("{label} · expired {when}")
        } else {
            format!("{label} · {when}")
        };
        Some(Answer::new(Glyph::Shield, note, iso(ms, 0)))
    })
    .collect()
}

impl PaletteTool for Jwt {
    fn name(&self) -> &'static str {
        "JWT"
    }

    fn about(&self) -> &'static str {
        "Read a JSON Web Token, without verifying it"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Shield
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[Usage::new(
            "jwt",
            "<token>",
            "jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ2aXJlbyIsImV4cCI6MTczMjQ1MDAwMH0.sig",
        )];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, _: &mut dyn Rng) -> Vec<Answer> {
        let text = request.text.trim();
        let rest = match after_keyword(text, &["jwt", "token"]) {
            Some(rest) => rest,
            // A token pasted into the box is known by its first part.
            None if text.starts_with("eyJ") => text,
            None => return Vec::new(),
        };
        let Some(input) = Input::of(request, rest) else {
            return Vec::new();
        };
        let Some(token) = read(input.text()) else {
            return vec![Answer::new(
                Glyph::Shield,
                "Not a JSON Web Token",
                input.text().to_owned(),
            )];
        };
        let mut answers = vec![Answer::new(
            Glyph::Shield,
            input.describe("Payload"),
            token.payload.clone(),
        )];
        answers.extend(moments(&token.payload, request.now_ms));
        answers.push(Answer::new(Glyph::Shield, "Header", token.header));
        answers
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{ask, ask_with};

    /// `{"alg":"HS256"}`, `{"sub":"vireo","exp":1732450100,"iat":1732440000}`.
    const TOKEN: &str = "eyJhbGciOiJIUzI1NiJ9.\
        eyJzdWIiOiJ2aXJlbyIsImV4cCI6MTczMjQ1MDEwMCwiaWF0IjoxNzMyNDQwMDAwfQ.sig";

    #[test]
    fn a_token_is_split_into_its_payload_and_header() {
        let answers = ask(&format!("jwt {TOKEN}"));
        assert_eq!(answers[0].detail, "Payload");
        assert!(answers[0].text.contains("\"sub\": \"vireo\""));
        assert_eq!(answers.last().map(|a| a.detail.as_str()), Some("Header"));
        assert_eq!(
            answers.last().map(|a| a.text.as_str()),
            Some("{\n  \"alg\": \"HS256\"\n}")
        );
    }

    #[test]
    fn the_moments_in_the_claims_are_written_out() {
        let answers = ask(&format!("jwt {TOKEN}"));
        let expires = answers
            .iter()
            .find(|a| a.detail.starts_with("Expires"))
            .expect("exp");
        assert_eq!(expires.text, "2024-11-24T12:08:20Z");
        assert_eq!(expires.detail, "Expires · in 1 minute");
        let issued = answers
            .iter()
            .find(|a| a.detail.starts_with("Issued"))
            .expect("iat");
        assert_eq!(issued.detail, "Issued · 2 hours ago");
    }

    #[test]
    fn a_token_that_ran_out_says_so() {
        let request = Request {
            text: &format!("jwt {TOKEN}"),
            selection: None,
            forced: false,
            now_ms: 1_732_460_000_000,
        };
        let answers = crate::answer(&request, &mut crate::OsRng);
        assert!(
            answers
                .iter()
                .any(|a| a.detail.starts_with("Expires · expired"))
        );
    }

    #[test]
    fn a_token_pasted_alone_or_selected_is_read() {
        assert_eq!(ask(TOKEN)[0].detail, "Payload");
        assert_eq!(
            ask_with("jwt", Some(TOKEN), false)[0].detail,
            "Payload · selection"
        );
    }

    #[test]
    fn what_is_not_a_token_is_said_to_be_none() {
        assert_eq!(ask("jwt abc.def")[0].detail, "Not a JSON Web Token");
        assert_eq!(ask("jwt a.b.c.d")[0].detail, "Not a JSON Web Token");
        assert!(ask("abc.def.ghi").is_empty());
    }
}
