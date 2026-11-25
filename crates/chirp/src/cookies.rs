//! The cookies of a session: what servers set, and what is sent back to them.
//!
//! This is the part of RFC 6265 a testing tool needs: the domain, path, `Secure`, `Max-Age` and
//! `Expires` attributes decide which cookie goes where and for how long. A session keeps them
//! until it is cleared, and never writes them to disk.

use std::time::{SystemTime, UNIX_EPOCH};

use url::Url;

/// A cookie a server set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cookie {
    /// The name.
    pub name: String,
    /// The value.
    pub value: String,
    /// The host it belongs to, in lower case.
    pub domain: String,
    /// Whether only that very host gets it, not the hosts below it.
    pub host_only: bool,
    /// The path it applies to.
    pub path: String,
    /// Whether it is sent over `https` only.
    pub secure: bool,
    /// When it ends, in seconds since the Unix epoch; `None` for a cookie of the session.
    pub expires: Option<i64>,
}

/// The cookies of a session.
#[derive(Debug, Clone, Default)]
pub struct CookieJar {
    cookies: Vec<Cookie>,
}

impl CookieJar {
    /// The cookies held, in the order they were set.
    pub fn cookies(&self) -> &[Cookie] {
        &self.cookies
    }

    /// Forgets every cookie.
    pub fn clear(&mut self) {
        self.cookies.clear();
    }

    /// Takes the `Set-Cookie` value `header` that came with the response of `url`.
    pub fn store(&mut self, url: &Url, header: &str) {
        self.store_at(url, header, now());
    }

    fn store_at(&mut self, url: &Url, header: &str, now: i64) {
        let mut parts = header.split(';');
        let Some((name, value)) = parts.next().and_then(|pair| pair.split_once('=')) else {
            return;
        };
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
        let mut cookie = Cookie {
            name: name.to_owned(),
            value: value.trim().trim_matches('"').to_owned(),
            domain: host.clone(),
            host_only: true,
            path: default_path(url.path()),
            secure: false,
            expires: None,
        };
        let mut max_age = None;
        for attribute in parts {
            let (key, text) = attribute
                .split_once('=')
                .map_or((attribute.trim(), ""), |(key, text)| {
                    (key.trim(), text.trim())
                });
            match key.to_ascii_lowercase().as_str() {
                "domain" if !text.is_empty() => {
                    let domain = text.trim_start_matches('.').to_ascii_lowercase();
                    // A server can only set cookies for itself and for the domains above it.
                    if domain_matches(&host, &domain) {
                        cookie.domain = domain;
                        cookie.host_only = false;
                    } else {
                        return;
                    }
                }
                "path" if text.starts_with('/') => text.clone_into(&mut cookie.path),
                "secure" => cookie.secure = true,
                "max-age" => max_age = text.parse::<i64>().ok(),
                "expires" => cookie.expires = parse_date(text),
                _ => {}
            }
        }
        if let Some(seconds) = max_age {
            cookie.expires = Some(now.saturating_add(seconds));
        }
        self.cookies.retain(|held| {
            !(held.name == cookie.name && held.domain == cookie.domain && held.path == cookie.path)
        });
        if cookie.expires.is_none_or(|end| end > now) {
            self.cookies.push(cookie);
        }
    }

    /// The `Cookie` header value for a request to `url`, if any cookie applies.
    pub fn header_for(&self, url: &Url) -> Option<String> {
        self.header_at(url, now())
    }

    fn header_at(&self, url: &Url, now: i64) -> Option<String> {
        let host = url.host_str()?.to_ascii_lowercase();
        let secure = url.scheme() == "https";
        let mut matching: Vec<&Cookie> = self
            .cookies
            .iter()
            .filter(|cookie| {
                (if cookie.host_only {
                    cookie.domain == host
                } else {
                    domain_matches(&host, &cookie.domain)
                }) && path_matches(url.path(), &cookie.path)
                    && (secure || !cookie.secure)
                    && cookie.expires.is_none_or(|end| end > now)
            })
            .collect();
        if matching.is_empty() {
            return None;
        }
        // The more specific path first, as servers expect.
        matching.sort_by_key(|cookie| std::cmp::Reverse(cookie.path.len()));
        Some(
            matching
                .iter()
                .map(|cookie| format!("{}={}", cookie.name, cookie.value))
                .collect::<Vec<_>>()
                .join("; "),
        )
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

/// The directory of a request path, where a cookie without a `Path` applies.
fn default_path(path: &str) -> String {
    match path.rfind('/') {
        Some(0) | None => "/".to_owned(),
        Some(end) => path[..end].to_owned(),
    }
}

/// Whether `host` is `domain` or a host below it.
fn domain_matches(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|before| before.ends_with('.'))
}

fn path_matches(request: &str, cookie: &str) -> bool {
    request == cookie
        || request
            .strip_prefix(cookie)
            .is_some_and(|rest| cookie.ends_with('/') || rest.starts_with('/'))
}

/// The date of `Expires=Wed, 21 Oct 2026 07:28:00 GMT`, in seconds since the Unix epoch.
fn parse_date(text: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let words: Vec<&str> = text
        .split([' ', ',', '-'])
        .filter(|word| !word.is_empty())
        .collect();
    let (mut day, mut month, mut year, mut time) = (None, None, None, None);
    for word in words {
        if word.contains(':') {
            let mut parts = word.split(':').map(|part| part.parse::<i64>().ok());
            time = Some((
                parts.next()??,
                parts.next()??,
                parts.next().flatten().unwrap_or(0),
            ));
        } else if let Some(index) = MONTHS
            .iter()
            .position(|name| word.len() >= 3 && word[..3].eq_ignore_ascii_case(name))
        {
            month = Some(i64::try_from(index).ok()? + 1);
        } else if let Ok(number) = word.parse::<i64>() {
            if day.is_none() && number <= 31 {
                day = Some(number);
            } else {
                year = Some(if number < 70 {
                    number + 2000
                } else if number < 100 {
                    number + 1900
                } else {
                    number
                });
            }
        }
    }
    let (hour, minute, second) = time?;
    Some(days_from_civil(year?, month?, day?) * 86_400 + hour * 3600 + minute * 60 + second)
}

/// The days from 1970-01-01 to the given day.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let shifted = (month + 9) % 12;
    let day_of_year = (153 * shifted + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn a_cookie_goes_back_to_its_host_and_path() {
        let mut jar = CookieJar::default();
        jar.store_at(&url("http://a.test/app/login"), "sid=1; Path=/app", 100);
        // Without a `Path`, a cookie applies to the directory it was set in: `/`.
        jar.store_at(&url("http://a.test/login"), "theme=dark", 100);
        // The more specific path comes first.
        assert_eq!(
            jar.header_at(&url("http://a.test/app/x"), 101).as_deref(),
            Some("sid=1; theme=dark")
        );
        assert_eq!(
            jar.header_at(&url("http://a.test/other"), 101).as_deref(),
            Some("theme=dark")
        );
        assert_eq!(
            jar.header_at(&url("http://a.test/application"), 101)
                .as_deref(),
            Some("theme=dark")
        );
        assert_eq!(jar.header_at(&url("http://b.test/app"), 101), None);
    }

    #[test]
    fn domain_cookies_reach_the_hosts_below_and_host_cookies_do_not() {
        let mut jar = CookieJar::default();
        jar.store_at(&url("http://www.a.test/"), "wide=1; Domain=a.test", 0);
        jar.store_at(&url("http://www.a.test/"), "narrow=1", 0);
        let below = jar.header_at(&url("http://api.a.test/"), 1);
        assert_eq!(below.as_deref(), Some("wide=1"));
        assert_eq!(
            jar.header_at(&url("http://www.a.test/"), 1).as_deref(),
            Some("wide=1; narrow=1")
        );
        // A server cannot set a cookie for a domain that is not above it.
        jar.store_at(&url("http://www.a.test/"), "evil=1; Domain=b.test", 0);
        assert!(jar.cookies().iter().all(|cookie| cookie.name != "evil"));
    }

    #[test]
    fn secure_cookies_stay_on_https() {
        let mut jar = CookieJar::default();
        jar.store_at(&url("https://a.test/"), "s=1; Secure", 0);
        assert_eq!(
            jar.header_at(&url("https://a.test/"), 1).as_deref(),
            Some("s=1")
        );
        assert_eq!(jar.header_at(&url("http://a.test/"), 1), None);
    }

    #[test]
    fn cookies_expire_and_are_deleted() {
        let mut jar = CookieJar::default();
        let at = url("http://a.test/");
        jar.store_at(&at, "a=1; Max-Age=10", 100);
        jar.store_at(&at, "b=1; Expires=Thu, 01 Jan 1970 00:02:00 GMT", 100);
        assert_eq!(jar.header_at(&at, 105).as_deref(), Some("a=1; b=1"));
        assert_eq!(jar.header_at(&at, 115).as_deref(), Some("b=1"));
        assert_eq!(jar.header_at(&at, 121), None);
        jar.store_at(&at, "c=1", 100);
        jar.store_at(&at, "c=; Max-Age=0", 100);
        assert!(jar.cookies().iter().all(|cookie| cookie.name != "c"));
        // Max-Age wins over Expires.
        jar.store_at(
            &at,
            "d=1; Max-Age=1000; Expires=Thu, 01 Jan 1970 00:00:01 GMT",
            100,
        );
        assert_eq!(jar.header_at(&at, 500).as_deref(), Some("d=1"));
    }

    #[test]
    fn a_cookie_set_again_replaces_itself() {
        let mut jar = CookieJar::default();
        let at = url("http://a.test/");
        jar.store_at(&at, "a=1", 0);
        jar.store_at(&at, "a=2", 0);
        assert_eq!(jar.cookies().len(), 1);
        assert_eq!(jar.header_at(&at, 1).as_deref(), Some("a=2"));
        jar.clear();
        assert_eq!(jar.cookies(), []);
    }

    #[test]
    fn dates_are_read() {
        assert_eq!(parse_date("Thu, 01 Jan 1970 00:00:10 GMT"), Some(10));
        assert_eq!(
            parse_date("Wed, 25 Nov 2026 12:30:45 GMT"),
            Some(1_795_609_845)
        );
        assert_eq!(
            parse_date("Sunday, 06-Nov-94 08:49:37 GMT"),
            Some(784_111_777)
        );
        assert_eq!(parse_date("never"), None);
    }
}
