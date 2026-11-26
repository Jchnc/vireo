//! Variables: `{{name}}` in a request is replaced by what the file, the environment or an
//! earlier response says it is.
//!
//! A name is looked up among, in this order, the variables the file declares, those of the
//! chosen environment (with the `$shared` ones below them), and the responses of the requests
//! that were named: `{{login.response.body.$.token}}` is a field of the JSON body of the request
//! `# @name login`, and `{{login.response.headers.X-Id}}` one of its headers.

use std::collections::HashMap;

use serde_json::Value;

use crate::dynamic::Dynamic;

/// How deep a variable may name another before it is given up as a loop.
const DEPTH: usize = 10;

/// What is known of the response to a named request.
#[derive(Debug, Clone, Default)]
pub struct Answer {
    /// The status code.
    pub status: u16,
    /// The headers.
    pub headers: Vec<(String, String)>,
    /// The body, read as text.
    pub body: String,
}

/// The values `{{name}}` can take.
#[derive(Debug, Clone, Default)]
pub struct Variables {
    values: HashMap<String, String>,
    answers: HashMap<String, Answer>,
}

impl Variables {
    /// Sets `name`; a name set again takes the later value.
    pub fn set(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.values.insert(name.into(), value.into());
    }

    /// Sets each of `pairs`, which win over what is set already.
    pub fn extend(&mut self, pairs: impl IntoIterator<Item = (String, String)>) {
        self.values.extend(pairs);
    }

    /// The value of `name`, as it was set.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    /// Remembers the response to the request called `name`.
    pub fn answer(&mut self, name: impl Into<String>, answer: Answer) {
        self.answers.insert(name.into(), answer);
    }

    /// The value a reference to a response names.
    fn answer_value(&self, name: &str) -> Option<String> {
        let (request, rest) = name.split_once(".response.")?;
        let answer = self.answers.get(request)?;
        let (part, path) = rest.split_once('.').unwrap_or((rest, ""));
        match part {
            "status" => Some(answer.status.to_string()),
            "headers" => answer
                .headers
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(path))
                .map(|(_, value)| value.clone()),
            "body" => body_value(&answer.body, path),
            _ => None,
        }
    }
}

/// The value at `path` of a JSON body: `$.data[0].id`; `$` or no path is the whole body.
fn body_value(body: &str, path: &str) -> Option<String> {
    if path.is_empty() || path == "*" {
        return Some(body.to_owned());
    }
    let json: Value = serde_json::from_str(body).ok()?;
    let mut at = &json;
    let path = path.strip_prefix('$').unwrap_or(path);
    for step in path.split('.').filter(|step| !step.is_empty()) {
        let (key, indexes) = step
            .split_once('[')
            .map_or((step, ""), |(key, rest)| (key, rest));
        if !key.is_empty() {
            at = at.get(key)?;
        }
        for index in indexes.split('[').filter(|index| !index.is_empty()) {
            at = at.get(index.trim_end_matches(']').parse::<usize>().ok()?)?;
        }
    }
    Some(match at {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    })
}

/// Text with its variables filled in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Expanded {
    /// The text. A reference to a variable that is not known stays as it was written.
    pub text: String,
    /// The names that were not known, each once, in the order they were met.
    pub unresolved: Vec<String>,
}

/// A part of a text: plain text, or a reference to a variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Piece<'a> {
    /// Text that is not a reference.
    Text(&'a str),
    /// A `{{name}}`, as it is written and by the name inside.
    Variable {
        /// With its braces.
        written: &'a str,
        /// Without them or the space around it.
        name: &'a str,
    },
}

/// The parts of `text`: what is between the references and each reference, in order, so that
/// putting them together gives `text` again. A `{{` that is never closed is plain text.
pub fn pieces(text: &str) -> Vec<Piece<'_>> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find("{{") {
        let after = &rest[open + 2..];
        let Some(close) = after.find("}}") else {
            break;
        };
        if open > 0 {
            found.push(Piece::Text(&rest[..open]));
        }
        found.push(Piece::Variable {
            written: &rest[open..open + close + 4],
            name: after[..close].trim(),
        });
        rest = &after[close + 2..];
    }
    if !rest.is_empty() {
        found.push(Piece::Text(rest));
    }
    found
}

/// Fills the `{{...}}` of `text` in.
pub fn expand(text: &str, variables: &Variables, dynamic: &mut Dynamic) -> Expanded {
    let mut unresolved = Vec::new();
    let text = fill(text, variables, dynamic, &mut unresolved, 0);
    Expanded { text, unresolved }
}

fn fill(
    text: &str,
    variables: &Variables,
    dynamic: &mut Dynamic,
    unresolved: &mut Vec<String>,
    depth: usize,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("{{") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        let Some(close) = after.find("}}") else {
            out.push_str(&rest[open..]);
            return out;
        };
        let name = after[..close].trim();
        if let Some(value) = resolve(name, variables, dynamic, unresolved, depth) {
            out.push_str(&value);
        } else {
            if !unresolved.iter().any(|known| known == name) {
                unresolved.push(name.to_owned());
            }
            out.push_str(&rest[open..open + 2 + close + 2]);
        }
        rest = &after[close + 2..];
    }
    out.push_str(rest);
    out
}

fn resolve(
    name: &str,
    variables: &Variables,
    dynamic: &mut Dynamic,
    unresolved: &mut Vec<String>,
    depth: usize,
) -> Option<String> {
    if let Some(expression) = name.strip_prefix('$') {
        return dynamic.evaluate(expression);
    }
    if let Some(value) = variables.get(name) {
        if depth >= DEPTH {
            return None;
        }
        return Some(fill(value, variables, dynamic, unresolved, depth + 1));
    }
    variables.answer_value(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expand_with(text: &str, variables: &Variables) -> Expanded {
        expand(text, variables, &mut Dynamic::at(1_000_000, 7))
    }

    #[test]
    fn a_text_is_taken_apart_at_its_references() {
        let text = "{{host}}/users/{{ id }}?q={{open";
        let parts = pieces(text);
        assert_eq!(
            parts,
            [
                Piece::Variable {
                    written: "{{host}}",
                    name: "host"
                },
                Piece::Text("/users/"),
                Piece::Variable {
                    written: "{{ id }}",
                    name: "id"
                },
                Piece::Text("?q={{open"),
            ]
        );
        let joined: String = parts
            .iter()
            .map(|part| match part {
                Piece::Text(text) => *text,
                Piece::Variable { written, .. } => written,
            })
            .collect();
        assert_eq!(joined, text);
        assert_eq!(pieces(""), []);
    }

    #[test]
    fn names_are_replaced() {
        let mut variables = Variables::default();
        variables.set("host", "https://api.test");
        variables.set("id", "7");
        let out = expand_with("{{host}}/users/{{ id }}?x={{id}}", &variables);
        assert_eq!(out.text, "https://api.test/users/7?x=7");
        assert_eq!(out.unresolved, [] as [String; 0]);
    }

    #[test]
    fn unknown_names_stay_and_are_listed_once() {
        let variables = Variables::default();
        let out = expand_with("{{a}} {{b}} {{a}}", &variables);
        assert_eq!(out.text, "{{a}} {{b}} {{a}}");
        assert_eq!(out.unresolved, ["a", "b"]);
    }

    #[test]
    fn variables_may_name_variables() {
        let mut variables = Variables::default();
        variables.set("base", "http://x");
        variables.set("url", "{{base}}/v1");
        assert_eq!(expand_with("{{url}}", &variables).text, "http://x/v1");
    }

    #[test]
    fn a_loop_is_given_up_not_followed() {
        let mut variables = Variables::default();
        variables.set("a", "{{b}}");
        variables.set("b", "{{a}}");
        let out = expand_with("{{a}}", &variables);
        assert_ne!(out.unresolved, [] as [String; 0]);
        assert!(out.text.contains("{{"));
    }

    #[test]
    fn an_open_brace_pair_without_a_close_is_text() {
        let variables = Variables::default();
        assert_eq!(expand_with("a {{ b", &variables).text, "a {{ b");
        assert_eq!(expand_with("{ {x} }", &variables).text, "{ {x} }");
    }

    #[test]
    fn dynamic_values_are_filled_in() {
        let variables = Variables::default();
        let out = expand_with("{{$timestamp}} {{$randomInt 3 3}} {{$nope}}", &variables);
        assert_eq!(out.text, "1000 3 {{$nope}}");
        assert_eq!(out.unresolved, ["$nope"]);
    }

    #[test]
    fn responses_of_named_requests_are_readable() {
        let mut variables = Variables::default();
        variables.answer(
            "login",
            Answer {
                status: 200,
                headers: vec![("X-Id".to_owned(), "abc".to_owned())],
                body: r#"{"token":"t0k","user":{"ids":[4,5]},"ok":true,"none":null}"#.to_owned(),
            },
        );
        let out = expand_with(
            "{{login.response.body.$.token}} {{login.response.body.$.user.ids[1]}} {{login.response.headers.x-id}} {{login.response.status}} {{login.response.body.$.ok}}",
            &variables,
        );
        assert_eq!(out.text, "t0k 5 abc 200 true");
        let missing = expand_with(
            "{{login.response.body.$.nope}} {{other.response.status}}",
            &variables,
        );
        assert_eq!(missing.unresolved.len(), 2);
    }
}
