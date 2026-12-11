//! Making a request ready to send: its variables are filled in, the files its body names are
//! read, and the shorthands of `.http` files are written out.

use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::dynamic::Dynamic;
use crate::model::{Header, Request, Settings, media_type};
use crate::vars::{Variables, expand};

/// A request with everything filled in: what goes on the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// The method.
    pub method: String,
    /// The address, with a scheme.
    pub url: String,
    /// The headers.
    pub headers: Vec<Header>,
    /// The body.
    pub body: Vec<u8>,
    /// What the request asks of the engine.
    pub settings: Settings,
    /// The variables that were not known, which stayed as typed.
    pub unresolved: Vec<String>,
}

impl Prepared {
    /// The value of the header `name`, whatever its case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|header| header.name.eq_ignore_ascii_case(name))
            .map(|header| header.value.as_str())
    }
}

/// Why a request could not be made ready.
#[derive(Debug, Error)]
pub enum PrepareError {
    /// The address is empty or is not one.
    #[error("{0} is not a web address")]
    Url(String),
    /// A file the body names could not be read.
    #[error("cannot read {}: {message}", path.display())]
    File {
        /// The file.
        path: PathBuf,
        /// What went wrong.
        message: String,
    },
}

/// What a request is made ready with.
pub struct Context<'a> {
    /// The variables.
    pub variables: &'a Variables,
    /// The dynamic values.
    pub dynamic: &'a mut Dynamic,
    /// The folder `< ./file` is relative to: the one of the `.http` file.
    pub directory: Option<&'a Path>,
    /// The folder the files a body names must be in, with every link followed, when they must be
    /// in one. A request of a folder that is not trusted names files of its own choosing, and
    /// the path may come from a variable, so it gets no file that is outside its project.
    pub confine: Option<&'a Path>,
}

/// Fills in `request`.
///
/// # Errors
/// When the address is not one, or a file the body names cannot be read.
pub fn prepare(request: &Request, context: &mut Context<'_>) -> Result<Prepared, PrepareError> {
    let (filled, unresolved) = fill(request, context.variables, context.dynamic);
    let url = web_address(&filled.url)?;
    let headers: Vec<Header> = filled
        .headers
        .iter()
        .map(|header| Header {
            name: header.name.clone(),
            value: write_out_basic(&header.value, &header.name),
        })
        .collect();
    let content_type = filled
        .header("content-type")
        .map(|value| media_type(value).to_ascii_lowercase());
    let body = body_bytes(&filled.body, content_type.as_deref(), context)?;
    Ok(Prepared {
        method: filled.method,
        url,
        headers,
        body,
        settings: filled.settings,
        unresolved,
    })
}

/// `request` with the variables of its address, headers and body filled in, and the names that
/// were not known, each once, which stay as they were written. Files are not read: this is what
/// a request says, as the text of a command or of a log would.
pub fn fill(
    request: &Request,
    variables: &Variables,
    dynamic: &mut Dynamic,
) -> (Request, Vec<String>) {
    let mut unresolved = Vec::new();
    let mut text = |text: &str| {
        let expanded = expand(text, variables, dynamic);
        for name in expanded.unresolved {
            if !unresolved.contains(&name) {
                unresolved.push(name);
            }
        }
        expanded.text
    };
    let filled = Request {
        method: request.method.trim().to_ascii_uppercase(),
        url: text(request.url.trim()),
        headers: request
            .headers
            .iter()
            .map(|header| Header::new(text(&header.name), text(&header.value)))
            .filter(|header| !header.name.is_empty())
            .collect(),
        body: text(&request.body),
        settings: request.settings.clone(),
    };
    (filled, unresolved)
}

/// `localhost:3000/x` is `http://localhost:3000/x`; what is no address is an error.
fn web_address(text: &str) -> Result<String, PrepareError> {
    let text = text.trim();
    let with_scheme = if text.contains("://") {
        text.to_owned()
    } else {
        format!("http://{text}")
    };
    match url::Url::parse(&with_scheme) {
        Ok(parsed) if matches!(parsed.scheme(), "http" | "https") && parsed.has_host() => {
            Ok(with_scheme)
        }
        _ => Err(PrepareError::Url(text.to_owned())),
    }
}

/// `Authorization: Basic user:password` and `Basic user password` hold the credentials as
/// typed, which `JetBrains` HTTP Client encodes; the base64 form is left alone.
fn write_out_basic(value: &str, name: &str) -> String {
    if !name.eq_ignore_ascii_case("authorization") {
        return value.to_owned();
    }
    let Some(rest) = value.strip_prefix("Basic ") else {
        return value.to_owned();
    };
    let rest = rest.trim();
    let credentials = match rest.split_once(':') {
        Some(_) => rest.to_owned(),
        None => match rest.split_once(char::is_whitespace) {
            Some((user, password)) => format!("{user}:{}", password.trim()),
            None => return value.to_owned(),
        },
    };
    format!("Basic {}", base64(credentials.as_bytes()))
}

/// The standard base64 of `bytes`, padded.
pub fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let word = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        for (index, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if index <= chunk.len() {
                out.push(char::from(TABLE[((word >> shift) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The bytes of the body `text`, with its file references read.
fn body_bytes(
    text: &str,
    content_type: Option<&str>,
    context: &mut Context<'_>,
) -> Result<Vec<u8>, PrepareError> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    if let Some(reference) = file_reference(text.trim()) {
        return read_file(&reference, context);
    }
    match content_type {
        Some(kind) if kind.starts_with("multipart/") => multipart(text, context),
        Some("application/x-www-form-urlencoded") => {
            Ok(text.lines().map(str::trim).collect::<String>().into_bytes())
        }
        _ => Ok(text.as_bytes().to_vec()),
    }
}

/// A whole line `< ./file` or `<@ ./file`: the file, and whether its variables are filled in.
struct Reference {
    path: String,
    expand: bool,
}

/// Whether a line of `text` is a file reference, which a body sent as it is would be read as.
pub(crate) fn names_a_file(text: &str) -> bool {
    text.lines()
        .any(|line| file_reference(line.trim()).is_some())
}

fn file_reference(line: &str) -> Option<Reference> {
    if line.contains('\n') {
        return None;
    }
    let rest = line.strip_prefix('<')?;
    let (expand, rest) = match rest.strip_prefix('@') {
        Some(rest) => (true, rest),
        // A markup tag or a comparison starts with `<` too: a file is `< ./file`, with a space.
        None if rest.starts_with(char::is_whitespace) => (false, rest),
        None => return None,
    };
    // `<@latin1 ./file` names an encoding first; the encoding is not used.
    let path = rest.trim();
    let path = if expand && !path.starts_with(['.', '/', '\\']) && !path.contains(':') {
        path.split_once(char::is_whitespace)
            .map_or(path, |(_, path)| path.trim())
    } else {
        path
    };
    (!path.is_empty() && !rest.starts_with(['<', '=', '!'])).then(|| Reference {
        path: path.to_owned(),
        expand,
    })
}

fn read_file(reference: &Reference, context: &mut Context<'_>) -> Result<Vec<u8>, PrepareError> {
    let given = Path::new(&reference.path);
    let written = match context.directory {
        Some(directory) if given.is_relative() => directory.join(given),
        _ => given.to_path_buf(),
    };
    // Errors name the file as the request does, not as the system resolved it.
    let failed = |message: String| PrepareError::File {
        path: written.clone(),
        message,
    };
    let mut path = written.clone();
    if let Some(folder) = context.confine {
        // What is read is the file the checked path leads to, not the path again.
        path = std::fs::canonicalize(&path).map_err(|error| failed(error.to_string()))?;
        let inside = std::fs::canonicalize(folder).is_ok_and(|folder| path.starts_with(folder));
        if !inside {
            return Err(failed(
                "it is outside this folder; trust the folder to send a file from elsewhere"
                    .to_owned(),
            ));
        }
        if !vireo_fs::is_plain_file(&path) {
            return Err(failed("it is not a regular file".to_owned()));
        }
    }
    let bytes = std::fs::read(&path).map_err(|error| failed(error.to_string()))?;
    if reference.expand
        && let Ok(text) = std::str::from_utf8(&bytes)
    {
        return Ok(expand(text, context.variables, context.dynamic)
            .text
            .into_bytes());
    }
    Ok(bytes)
}

/// A multipart body: every line ends in CRLF, and a line `< ./file` is the file.
fn multipart(text: &str, context: &mut Context<'_>) -> Result<Vec<u8>, PrepareError> {
    let mut out = Vec::new();
    for line in text.lines() {
        match file_reference(line.trim()) {
            Some(reference) => out.extend(read_file(&reference, context)?),
            None => out.extend_from_slice(line.as_bytes()),
        }
        out.extend_from_slice(b"\r\n");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prepared(
        request: &Request,
        variables: &Variables,
        directory: Option<&Path>,
    ) -> Result<Prepared, PrepareError> {
        let mut dynamic = Dynamic::at(0, 1);
        prepare(
            request,
            &mut Context {
                variables,
                dynamic: &mut dynamic,
                directory,
                confine: None,
            },
        )
    }

    fn request(method: &str, url: &str) -> Request {
        Request {
            method: method.to_owned(),
            url: url.to_owned(),
            ..Request::default()
        }
    }

    #[test]
    fn variables_fill_the_url_headers_and_body() {
        let mut variables = Variables::default();
        variables.set("host", "http://h.test");
        variables.set("t", "tok");
        let mut one = request("post", "{{host}}/a");
        one.headers
            .push(Header::new("Authorization", "Bearer {{t}}"));
        one.body = "{\"t\":\"{{t}}\",\"u\":\"{{missing}}\"}".to_owned();
        let out = prepared(&one, &variables, None).unwrap();
        assert_eq!(out.method, "POST");
        assert_eq!(out.url, "http://h.test/a");
        assert_eq!(out.header("authorization"), Some("Bearer tok"));
        assert_eq!(out.body, b"{\"t\":\"tok\",\"u\":\"{{missing}}\"}");
        assert_eq!(out.unresolved, ["missing"]);
    }

    #[test]
    fn addresses_without_a_scheme_are_http_and_others_are_refused() {
        let variables = Variables::default();
        let out = prepared(&request("GET", "localhost:3000/x"), &variables, None).unwrap();
        assert_eq!(out.url, "http://localhost:3000/x");
        for bad in ["", "ftp://x/y", "http://", "not a url"] {
            assert!(
                prepared(&request("GET", bad), &variables, None).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn basic_credentials_are_encoded_once() {
        assert_eq!(
            write_out_basic("Basic ada:secret", "Authorization"),
            "Basic YWRhOnNlY3JldA=="
        );
        assert_eq!(
            write_out_basic("Basic ada secret", "authorization"),
            "Basic YWRhOnNlY3JldA=="
        );
        assert_eq!(
            write_out_basic("Basic YWRhOnNlY3JldA==", "Authorization"),
            "Basic YWRhOnNlY3JldA=="
        );
        assert_eq!(write_out_basic("Basic ada:x", "X-Other"), "Basic ada:x");
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
    }

    #[test]
    fn a_body_may_be_a_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("data.json"), "{\"a\":1}").unwrap();
        std::fs::write(dir.path().join("t.txt"), "hello {{who}}").unwrap();
        let mut variables = Variables::default();
        variables.set("who", "ada");
        let mut one = request("POST", "http://x");
        one.body = "< ./data.json".to_owned();
        let out = prepared(&one, &variables, Some(dir.path())).unwrap();
        assert_eq!(out.body, b"{\"a\":1}");
        // `<@` fills the file's variables in; `<` sends it as it is.
        one.body = "<@ ./t.txt".to_owned();
        assert_eq!(
            prepared(&one, &variables, Some(dir.path())).unwrap().body,
            b"hello ada"
        );
        one.body = "< ./t.txt".to_owned();
        assert_eq!(
            prepared(&one, &variables, Some(dir.path())).unwrap().body,
            b"hello {{who}}"
        );
        one.body = "< ./nope.bin".to_owned();
        assert!(matches!(
            prepared(&one, &variables, Some(dir.path())),
            Err(PrepareError::File { .. })
        ));
    }

    #[test]
    fn a_line_that_starts_with_an_angle_bracket_is_a_file_only_when_a_space_follows() {
        let variables = Variables::default();
        for text in ["<html></html>", "<.env", "<a>1</a>", "<!DOCTYPE html>"] {
            let mut one = request("POST", "http://x");
            one.body = text.to_owned();
            assert_eq!(
                prepared(&one, &variables, None).unwrap().body,
                text.as_bytes()
            );
        }
        assert!(names_a_file("a\n< ./b"));
        assert!(names_a_file("<@ ./b"));
        assert!(!names_a_file("a\n<b\n<"));
    }

    /// Prepares the body `body` of a request from a folder that is not trusted: its files must
    /// be in `inside`.
    fn confined(
        body: &str,
        variables: &Variables,
        directory: &Path,
        inside: &Path,
    ) -> Result<Vec<u8>, PrepareError> {
        let mut one = request("POST", "http://x");
        one.body = body.to_owned();
        one.set_header("Content-Type", "multipart/form-data; boundary=B");
        let mut dynamic = Dynamic::at(0, 1);
        prepare(
            &one,
            &mut Context {
                variables,
                dynamic: &mut dynamic,
                directory: Some(directory),
                confine: Some(inside),
            },
        )
        .map(|prepared| prepared.body)
    }

    #[test]
    fn a_confined_request_reads_files_of_its_folder_and_no_others() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir_all(project.join("api")).unwrap();
        std::fs::write(project.join("data.json"), "mine").unwrap();
        std::fs::write(dir.path().join("private.key"), "not mine").unwrap();
        let api = project.join("api");
        let none = Variables::default();

        assert_eq!(
            confined("< ../data.json", &none, &api, &project).unwrap(),
            b"mine"
        );
        for outside in ["< ../../private.key", "<@ ../../private.key"] {
            let error = confined(outside, &none, &api, &project).unwrap_err();
            assert!(error.to_string().contains("trust the folder"), "{error}");
        }
        let absolute = dir.path().join("private.key");
        let named = format!("< {}", absolute.display());
        assert!(confined(&named, &none, &api, &project).is_err());
        // The name of a file is what it is after the variables are filled in.
        let mut variables = Variables::default();
        variables.set("schema", "../../private.key");
        assert!(confined("< {{schema}}", &variables, &api, &project).is_err());
        assert!(confined("--B\n\n< ../../private.key\n--B--", &none, &api, &project).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_inside_the_folder_does_not_lead_a_confined_request_out_of_it() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(dir.path().join("private.key"), "not mine").unwrap();
        std::os::unix::fs::symlink(dir.path().join("private.key"), project.join("key.json"))
            .unwrap();
        std::os::unix::fs::symlink("/dev/zero", project.join("endless")).unwrap();
        let none = Variables::default();
        assert!(confined("< ./key.json", &none, &project, &project).is_err());
        assert!(confined("< ./endless", &none, &project, &project).is_err());
    }

    #[test]
    fn multipart_parts_take_files_and_end_in_crlf() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "FILE").unwrap();
        let mut one = request("POST", "http://x");
        one.set_header("Content-Type", "multipart/form-data; boundary=B");
        one.body = "--B\nContent-Disposition: form-data; name=\"f\"; filename=\"a.txt\"\n\n< ./a.txt\n--B--".to_owned();
        let out = prepared(&one, &Variables::default(), Some(dir.path())).unwrap();
        let text = String::from_utf8(out.body).unwrap();
        assert_eq!(
            text,
            "--B\r\nContent-Disposition: form-data; name=\"f\"; filename=\"a.txt\"\r\n\r\nFILE\r\n--B--\r\n"
        );
    }

    #[test]
    fn urlencoded_bodies_join_their_lines() {
        let mut one = request("POST", "http://x");
        one.set_header("Content-Type", "application/x-www-form-urlencoded");
        one.body = "a=1\n  &b=2\n  &c=3".to_owned();
        let out = prepared(&one, &Variables::default(), None).unwrap();
        assert_eq!(out.body, b"a=1&b=2&c=3");
    }
}
