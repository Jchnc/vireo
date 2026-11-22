//! Host definitions: OpenSSH `config` files and `user@host:port` targets.
//!
//! `russh-config` is not used: it rejects files with options before the first
//! `Host` line, splits only on single spaces, cannot list hosts and gives no
//! control over defaults, all of which matter here.

use std::path::{Path, PathBuf};

/// One SSH destination with every setting needed to connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostConfig {
    /// The name the user knows it by: a `Host` alias or the typed target.
    /// It names the virtual root of the host's files (see
    /// [`RemoteFs`](crate::RemoteFs)).
    pub alias: String,
    /// The address to connect to (`HostName`).
    pub host_name: String,
    /// TCP port.
    pub port: u16,
    /// Login name.
    pub user: String,
    /// Private keys to try, in order.
    pub identity_files: Vec<PathBuf>,
    /// A `ProxyJump` chain. Parsed so it can be reported; connecting through
    /// one is not supported yet.
    pub proxy_jump: Option<String>,
}

/// Facts about the local machine that fill gaps in a configuration.
#[derive(Debug, Clone)]
pub(crate) struct Environment {
    pub home: Option<PathBuf>,
    pub user: String,
}

impl Environment {
    pub(crate) fn current() -> Self {
        Self {
            home: std::env::home_dir(),
            user: current_user(),
        }
    }

    pub(crate) fn ssh_dir(&self) -> PathBuf {
        self.home
            .as_deref()
            .map_or_else(|| PathBuf::from(".ssh"), |home| home.join(".ssh"))
    }

    fn default_identities(&self) -> Vec<PathBuf> {
        let dir = self.ssh_dir();
        ["id_ed25519", "id_ecdsa", "id_rsa"]
            .into_iter()
            .map(|name| dir.join(name))
            .filter(|path| path.is_file())
            .collect()
    }
}

fn current_user() -> String {
    let names: &[&str] = if cfg!(windows) {
        &["USERNAME", "USER", "LOGNAME"]
    } else {
        &["USER", "LOGNAME", "USERNAME"]
    };
    names
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
        .unwrap_or_else(|| "user".to_owned())
}

/// The default OpenSSH configuration file, `~/.ssh/config`.
pub fn default_config_path() -> PathBuf {
    Environment::current().ssh_dir().join("config")
}

/// Lists the concrete `Host` entries of an OpenSSH config file, each fully
/// resolved as `ssh` would. Patterns containing `*` or `?` are not hosts and
/// are skipped, though they still supply settings. A missing or unreadable
/// file yields an empty list.
///
/// `Include` and `Match` are not supported: `Match` blocks never apply.
pub fn ssh_config_hosts(path: &Path) -> Vec<HostConfig> {
    match std::fs::read_to_string(path) {
        Ok(text) => hosts_in(&text, &Environment::current()),
        Err(error) => {
            tracing::debug!(path = %path.display(), %error, "ssh config not read");
            Vec::new()
        }
    }
}

/// Turns `alias`, `host`, `user@host` or `user@host:2222` into a connectable
/// configuration, applying the matching `Host` blocks of `config_path`
/// (default `~/.ssh/config`). Explicit user and port in `target` beat the file.
pub fn resolve(target: &str, config_path: Option<&Path>) -> HostConfig {
    let env = Environment::current();
    let path = config_path.map_or_else(|| env.ssh_dir().join("config"), Path::to_path_buf);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    resolve_in(target, &text, &env)
}

pub(crate) fn hosts_in(text: &str, env: &Environment) -> Vec<HostConfig> {
    let blocks = parse(text);
    let mut seen: Vec<&str> = Vec::new();
    let mut hosts = Vec::new();
    for pattern in blocks.iter().flat_map(|block| &block.patterns) {
        let name = pattern.text.as_str();
        if pattern.negated || name.contains(['*', '?']) || seen.contains(&name) {
            continue;
        }
        seen.push(name);
        hosts.push(build(
            name,
            &Target {
                user: None,
                host: name.to_owned(),
                port: None,
            },
            &blocks,
            env,
        ));
    }
    hosts
}

pub(crate) fn resolve_in(target: &str, text: &str, env: &Environment) -> HostConfig {
    let target = target.trim();
    let parsed = Target::parse(target);
    build(target, &parsed, &parse(text), env)
}

/// A typed destination split into its parts.
struct Target {
    user: Option<String>,
    host: String,
    port: Option<u16>,
}

impl Target {
    fn parse(text: &str) -> Self {
        let (user, rest) = match text.rsplit_once('@') {
            Some((user, rest)) if !user.is_empty() => (Some(user.to_owned()), rest),
            _ => (None, text),
        };
        let (host, port) = split_port(rest);
        Self {
            user,
            host: host.to_owned(),
            port,
        }
    }
}

/// Splits `host:port`, `[v6]:port` and bare hosts; a bare IPv6 address has
/// several colons and no port.
fn split_port(text: &str) -> (&str, Option<u16>) {
    if let Some(rest) = text.strip_prefix('[')
        && let Some((host, tail)) = rest.split_once(']')
    {
        return (host, tail.strip_prefix(':').and_then(|p| p.parse().ok()));
    }
    match text.split_once(':') {
        Some((host, port)) if !port.contains(':') => match port.parse() {
            Ok(port) => (host, Some(port)),
            Err(_) => (text, None),
        },
        _ => (text, None),
    }
}

fn build(alias: &str, target: &Target, blocks: &[Block], env: &Environment) -> HostConfig {
    let mut host_name = None;
    let mut port = None;
    let mut user = None;
    let mut identities: Vec<String> = Vec::new();
    let mut proxy_jump = None;

    // The first value wins for every option except `IdentityFile`, which
    // accumulates, exactly as in OpenSSH.
    for option in blocks
        .iter()
        .filter(|block| block.matches(&target.host))
        .flat_map(|block| &block.options)
    {
        match option.key.as_str() {
            "hostname" => host_name = host_name.or_else(|| Some(option.value.clone())),
            "port" => port = port.or_else(|| option.value.parse::<u16>().ok()),
            "user" => user = user.or_else(|| Some(option.value.clone())),
            "identityfile" => identities.push(option.value.clone()),
            "proxyjump" => proxy_jump = proxy_jump.or_else(|| Some(option.value.clone())),
            _ => {}
        }
    }

    let host_name = host_name.map_or_else(
        || target.host.clone(),
        |name| name.replace("%h", &target.host),
    );
    let user = target
        .user
        .clone()
        .or(user)
        .unwrap_or_else(|| env.user.clone());
    let identity_files = if identities.is_empty() {
        env.default_identities()
    } else {
        identities
            .iter()
            .map(|path| expand_identity(path, &host_name, &user, env))
            .collect()
    };

    HostConfig {
        alias: alias.to_owned(),
        host_name,
        port: target.port.or(port).unwrap_or(22),
        user,
        identity_files,
        proxy_jump: proxy_jump.filter(|jump| !jump.eq_ignore_ascii_case("none")),
    }
}

fn expand_identity(path: &str, host: &str, user: &str, env: &Environment) -> PathBuf {
    let home = env.home.as_deref().map(|home| home.to_string_lossy());
    let mut text = path
        .replace("%h", host)
        .replace("%r", user)
        .replace("%u", &env.user);
    if let Some(home) = &home {
        text = text.replace("%d", home);
    }
    match (text.strip_prefix("~/"), &env.home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(text),
    }
}

struct Pattern {
    text: String,
    negated: bool,
}

struct SshOption {
    key: String,
    value: String,
}

struct Block {
    patterns: Vec<Pattern>,
    /// Options before the first `Host` apply to everything.
    global: bool,
    options: Vec<SshOption>,
}

impl Block {
    fn matches(&self, host: &str) -> bool {
        if self.global {
            return true;
        }
        let mut matched = false;
        for pattern in &self.patterns {
            if wildcard_match(&pattern.text, host) {
                if pattern.negated {
                    return false;
                }
                matched = true;
            }
        }
        matched
    }
}

fn parse(text: &str) -> Vec<Block> {
    let mut blocks = vec![Block {
        patterns: Vec::new(),
        global: true,
        options: Vec::new(),
    }];
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = split_keyword(line) else {
            continue;
        };
        let key = key.to_ascii_lowercase();
        match key.as_str() {
            "host" => blocks.push(Block {
                patterns: value
                    .split_whitespace()
                    .map(|word| {
                        let word = unquote(word);
                        match word.strip_prefix('!') {
                            Some(rest) => Pattern {
                                text: rest.to_owned(),
                                negated: true,
                            },
                            None => Pattern {
                                text: word.to_owned(),
                                negated: false,
                            },
                        }
                    })
                    .collect(),
                global: false,
                options: Vec::new(),
            }),
            // Conditions are not evaluated, so the block applies to nothing.
            "match" => blocks.push(Block {
                patterns: Vec::new(),
                global: false,
                options: Vec::new(),
            }),
            _ => {
                if let Some(block) = blocks.last_mut() {
                    block.options.push(SshOption {
                        key,
                        value: unquote(value).to_owned(),
                    });
                }
            }
        }
    }
    blocks
}

/// Splits `Key value`, `Key=value` and `Key = value`.
fn split_keyword(line: &str) -> Option<(&str, &str)> {
    let end = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let (key, rest) = line.split_at(end);
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    (!key.is_empty() && !rest.is_empty()).then_some((key, rest))
}

fn unquote(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(value)
}

/// Glob matching with `*` and `?`, ignoring ASCII case like host names.
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let text: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let (mut p, mut t) = (0, 0);
    let mut backtrack: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                backtrack = Some((p, t));
                p += 1;
            }
            Some(&c) if c == '?' || Some(&c) == text.get(t) => {
                p += 1;
                t += 1;
            }
            _ => match backtrack {
                Some((star, matched)) => {
                    backtrack = Some((star, matched + 1));
                    p = star + 1;
                    t = matched + 1;
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    #![allow(clippy::assert_is_empty)]
    use super::*;

    fn env() -> Environment {
        Environment {
            home: Some(PathBuf::from("/nonexistent-home")),
            user: "localuser".to_owned(),
        }
    }

    const CONFIG: &str = r#"
# global options come before any Host
ServerAliveInterval 30

Host web
    HostName web.example.com
    User deploy
    Port 2200
    IdentityFile ~/.ssh/web_key
    IdentityFile "%d/.ssh/second_key"

Host db backup
	HostName=10.0.0.5
	User = admin
	ProxyJump bastion

Host *.internal !secret.internal
    User internal
    IdentityFile ~/.ssh/internal_key

Host *
    User fallback
    Port 2022
    IdentityFile ~/.ssh/common

Host ?x
    User shortname

Host plain
Match host plain
    User never
"#;

    #[test]
    fn lists_concrete_hosts_only() {
        let hosts = hosts_in(CONFIG, &env());
        let names: Vec<_> = hosts.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(names, ["web", "db", "backup", "plain"]);
    }

    #[test]
    fn applies_blocks_in_order_with_first_value_winning() {
        let hosts = hosts_in(CONFIG, &env());
        let web = &hosts[0];
        assert_eq!(web.host_name, "web.example.com");
        assert_eq!(web.user, "deploy");
        assert_eq!(web.port, 2200);
        assert_eq!(
            web.identity_files,
            [
                PathBuf::from("/nonexistent-home/.ssh/web_key"),
                PathBuf::from("/nonexistent-home/.ssh/second_key"),
                PathBuf::from("/nonexistent-home/.ssh/common"),
            ]
        );
        assert_eq!(web.proxy_jump, None);
    }

    #[test]
    fn parses_equals_tabs_and_proxy_jump() {
        let hosts = hosts_in(CONFIG, &env());
        let db = &hosts[1];
        assert_eq!(db.host_name, "10.0.0.5");
        assert_eq!(db.user, "admin");
        assert_eq!(db.port, 2022);
        assert_eq!(db.proxy_jump.as_deref(), Some("bastion"));
        assert_eq!(hosts[2].alias, "backup");
        assert_eq!(hosts[2].host_name, "10.0.0.5");
    }

    #[test]
    fn host_without_settings_falls_back_to_wildcards_and_match_is_ignored() {
        let plain = &hosts_in(CONFIG, &env())[3];
        assert_eq!(plain.host_name, "plain");
        assert_eq!(plain.user, "fallback");
        assert_eq!(plain.port, 2022);
    }

    #[test]
    fn negated_patterns_exclude_a_block() {
        let secret = resolve_in("secret.internal", CONFIG, &env());
        assert_eq!(secret.user, "fallback");
        let other = resolve_in("app.internal", CONFIG, &env());
        assert_eq!(other.user, "internal");
        assert_eq!(other.identity_files.len(), 2);
    }

    #[test]
    fn target_forms() {
        let e = env();
        let plain = resolve_in("example.org", "", &e);
        assert_eq!(plain.host_name, "example.org");
        assert_eq!(plain.user, "localuser");
        assert_eq!(plain.port, 22);
        assert_eq!(plain.alias, "example.org");

        let full = resolve_in("bob@example.org:2222", "", &e);
        assert_eq!(full.user, "bob");
        assert_eq!(full.host_name, "example.org");
        assert_eq!(full.port, 2222);

        let v6 = resolve_in("bob@[::1]:2200", "", &e);
        assert_eq!((v6.host_name.as_str(), v6.port), ("::1", 2200));
        let bare_v6 = resolve_in("::1", "", &e);
        assert_eq!((bare_v6.host_name.as_str(), bare_v6.port), ("::1", 22));
    }

    #[test]
    fn explicit_target_parts_beat_the_file() {
        let resolved = resolve_in("root@web:2300", CONFIG, &env());
        assert_eq!(resolved.host_name, "web.example.com");
        assert_eq!(resolved.user, "root");
        assert_eq!(resolved.port, 2300);
    }

    #[test]
    fn alias_user_and_host_name_substitution() {
        let text = "Host box\n  HostName %h.lan\n";
        let resolved = resolve_in("box", text, &env());
        assert_eq!(resolved.host_name, "box.lan");
    }

    #[test]
    fn proxy_jump_none_clears_it() {
        let text = "Host a\n  ProxyJump none\nHost *\n  ProxyJump hop\n";
        assert_eq!(resolve_in("a", text, &env()).proxy_jump, None);
        assert_eq!(
            resolve_in("b", text, &env()).proxy_jump.as_deref(),
            Some("hop")
        );
    }

    #[test]
    fn wildcard_matching() {
        assert!(wildcard_match("*", "anything"));
        assert!(wildcard_match("*.example.com", "a.b.example.com"));
        assert!(wildcard_match("web-??", "web-01"));
        assert!(!wildcard_match("web-??", "web-1"));
        assert!(wildcard_match("A*", "alpha"));
        assert!(!wildcard_match("a*b", "abc"));
        assert!(wildcard_match("a*b*", "axxbyy"));
    }

    #[test]
    fn missing_file_lists_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert!(ssh_config_hosts(&dir.path().join("absent")).is_empty());
    }

    #[test]
    fn reads_the_file_it_is_given() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        std::fs::write(
            &path,
            "Host one\n  HostName 127.0.0.1\n  Port 2201\nHost *\n  IdentityFile ~/k\n",
        )
        .unwrap();
        let hosts = ssh_config_hosts(&path);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].port, 2201);
        let resolved = resolve("one", Some(&path));
        assert_eq!(resolved.host_name, "127.0.0.1");
    }
}
