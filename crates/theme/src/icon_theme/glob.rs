//! The small pattern language of file-name globs.
//!
//! A pattern is matched against a bare file name, not a path, and ignores
//! case. `*` stands for any run of characters, `?` for one, and `{a,b}` for
//! either alternative (one may be empty), so `license{,.*,-*}` takes `LICENSE`,
//! `LICENSE.txt` and `LICENSE-MIT` but not `LICENSEE`.

/// The most plain patterns the braces of one pattern may expand to. Every group multiplies them, so
/// a pattern of a few hundred characters could otherwise ask for more than memory holds.
const MAX_ALTERNATIVES: usize = 64;

/// A pattern with its alternatives expanded and its case folded away.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Glob {
    /// The plain patterns the braces expanded to; a name matches if it
    /// matches one.
    alternatives: Vec<Vec<char>>,
}

impl Glob {
    /// Compiles `pattern`; `None` for an empty one or one with unbalanced
    /// braces.
    pub(super) fn new(pattern: &str) -> Option<Self> {
        if pattern.is_empty() {
            return None;
        }
        let pattern = pattern.to_lowercase();
        if alternative_count(&pattern) > MAX_ALTERNATIVES {
            return None;
        }
        let alternatives = expand(&pattern)?
            .into_iter()
            .map(|alternative| alternative.chars().collect())
            .collect();
        Some(Self { alternatives })
    }

    /// Whether `name` fits the pattern. `name` must be lowercase already.
    pub(super) fn matches(&self, name: &[char]) -> bool {
        self.alternatives
            .iter()
            .any(|pattern| wildcard(pattern, name))
    }
}

/// How many plain patterns the braces of `pattern` expand to, without expanding them.
fn alternative_count(pattern: &str) -> usize {
    let mut count = 1_usize;
    let mut rest = pattern;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        count = count.saturating_mul(rest[open + 1..open + close].split(',').count());
        rest = &rest[open + close + 1..];
    }
    count
}

/// Expands the first group of braces, then the rest of each result.
fn expand(pattern: &str) -> Option<Vec<String>> {
    let Some(open) = pattern.find('{') else {
        return (!pattern.contains('}')).then(|| vec![pattern.to_owned()]);
    };
    let close = open + pattern[open..].find('}')?;
    let (head, group, tail) = (
        &pattern[..open],
        &pattern[open + 1..close],
        &pattern[close + 1..],
    );
    if group.contains('{') {
        return None;
    }
    let mut expanded = Vec::new();
    for choice in group.split(',') {
        expanded.extend(expand(&format!("{head}{choice}{tail}"))?);
    }
    Some(expanded)
}

/// `*` and `?` matching without recursion, by remembering where the last
/// `*` can retry.
fn wildcard(pattern: &[char], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    let mut retry: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                retry = Some((p, n));
                p += 1;
            }
            Some(&c) if c == '?' || c == name[n] => {
                p += 1;
                n += 1;
            }
            _ => match retry {
                Some((star, at)) => {
                    retry = Some((star, at + 1));
                    p = star + 1;
                    n = at + 1;
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(pattern: &str, name: &str) -> bool {
        let name: Vec<char> = name.to_lowercase().chars().collect();
        Glob::new(pattern).is_some_and(|glob| glob.matches(&name))
    }

    #[test]
    fn a_star_stands_for_any_run() {
        assert!(hit("*.test.ts", "app.test.ts"));
        assert!(hit("*.test.ts", ".test.ts"));
        assert!(!hit("*.test.ts", "app.test.tsx"));
        assert!(hit(".env.*", ".env.local"));
        assert!(!hit(".env.*", ".envrc"));
        assert!(hit("a*b*c", "axxbxxc"));
        assert!(!hit("a*b*c", "axxbxx"));
    }

    #[test]
    fn a_question_mark_stands_for_one_character() {
        assert!(hit("v?.txt", "v1.txt"));
        assert!(!hit("v?.txt", "v.txt"));
        assert!(!hit("v?.txt", "v12.txt"));
        assert!(hit("?", "é"));
    }

    #[test]
    fn braces_offer_alternatives_and_may_be_empty() {
        assert!(hit("readme.{md,txt}", "README.MD"));
        assert!(!hit("readme.{md,txt}", "readme.rs"));
        for name in ["LICENSE", "LICENSE.txt", "LICENSE-MIT", "license_apache"] {
            assert!(hit("license{,.*,-*,_*}", name), "{name}");
        }
        assert!(!hit("license{,.*,-*,_*}", "LICENSEE"));
        assert!(hit("{a,b}{1,2}", "b2"));
    }

    #[test]
    fn braces_that_expand_to_too_many_patterns_compile_to_nothing() {
        let many = "{a,b}".repeat(40);
        assert!(Glob::new(&many).is_none());
        assert!(Glob::new(&"{a,b}".repeat(6)).is_some());
        assert!(Glob::new(&format!("{{{}}}", ["x"; 65].join(","))).is_none());
    }

    #[test]
    fn case_does_not_matter() {
        assert!(hit("Cargo.TOML", "cargo.toml"));
        assert!(hit("*.RS", "Main.rs"));
    }

    #[test]
    fn broken_patterns_compile_to_nothing() {
        for pattern in ["", "{a", "a}", "{a,{b}}"] {
            assert!(Glob::new(pattern).is_none(), "{pattern:?}");
        }
    }
}
