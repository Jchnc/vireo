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
    /// How to reach the host other than directly: through jump hosts or a
    /// local command.
    pub proxy: Option<Proxy>,
}

/// The detour a connection takes to reach a host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Proxy {
    /// `ProxyJump`: the hosts to hop through, outermost first. Each is
    /// resolved against the same configuration, so aliases, ports and keys
    /// of the hops are honoured.
    Jump(Vec<HostConfig>),
    /// `ProxyCommand`: a local command whose standard input and output carry
    /// the connection. `%h`, `%p` and `%r` are already substituted.
    Command(String),
}

impl HostConfig {
    /// The hosts to authenticate on, in order, ending with this one. Only
    /// the first can reach its host by a command; every later one is reached
    /// through its predecessor. A hop's own jump hosts come before it, as
    /// `ssh -J` would run them.
    pub fn route(&self) -> Vec<&HostConfig> {
        let mut route = Vec::new();
        self.push_route(&mut route);
        route
    }

    fn push_route<'a>(&'a self, route: &mut Vec<&'a HostConfig>) {
        if let Some(Proxy::Jump(hops)) = &self.proxy {
            for (index, hop) in hops.iter().enumerate() {
                if index == 0 {
                    hop.push_route(route);
                } else {
                    route.push(hop);
                }
            }
        }
        route.push(self);
    }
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

    pub(crate) fn default_identities(&self) -> Vec<PathBuf> {
        let dir = self.ssh_dir();
        ["id_ed25519", "id_ecdsa", "id_rsa"]
            .into_iter()
            .map(|name| dir.join(name))
            .filter(|path| path.is_file())
            .collect()
    }
}

pub(crate) fn current_user() -> String {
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
    let (env, text) = load(config_path);
    resolve_in(target, &text, &env)
}

/// Like [`resolve`] for one saved jump host: the whole text is the host, so
/// a user name with a space in it (Windows has them) stays in one piece, and
/// no `-J` is looked for in it.
pub(crate) fn resolve_hop(hop: &str, config_path: Option<&Path>) -> HostConfig {
    let (env, text) = load(config_path);
    resolve_hop_in(hop, &text, &env)
}

fn load(config_path: Option<&Path>) -> (Environment, String) {
    let env = Environment::current();
    let path = config_path.map_or_else(|| env.ssh_dir().join("config"), Path::to_path_buf);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    (env, text)
}

pub(crate) fn resolve_hop_in(hop: &str, text: &str, env: &Environment) -> HostConfig {
    let hop = unquote(hop.trim());
    build(
        hop,
        &Target::parse(hop),
        &parse(text),
        env,
        &mut vec![hop.to_owned()],
    )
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
            &mut vec![name.to_owned()],
        ));
    }
    hosts
}

pub(crate) fn resolve_in(target: &str, text: &str, env: &Environment) -> HostConfig {
    let (target, jump) = split_jump_flag(target);
    let blocks = parse(text);
    let mut host = build(
        &target,
        &Target::parse(&target),
        &blocks,
        env,
        &mut vec![target.clone()],
    );
    if let Some(jump) = jump {
        // Typed jump hosts beat the file, like `ssh -J`.
        host.proxy = jump_proxy(&jump, &blocks, env, &mut vec![target]);
    }
    host
}

/// Splits a typed `target -J jump,hosts` into its parts. `-J` may come
/// before or after the target, as on the `ssh` command line.
///
/// A user name may contain spaces: without a `-J` the whole text is the
/// target, and with one the words that are not part of it are, so only the
/// jump list needs quotes (`-J "Ana Lopez@gate"`).
fn split_jump_flag(text: &str) -> (String, Option<String>) {
    let text = text.trim();
    let mut words = shell_words(text).into_iter();
    let (mut target, mut jump) = (Vec::new(), None);
    let mut flagged = false;
    while let Some(word) = words.next() {
        if word == "-J" {
            flagged = true;
            jump = words.next();
        } else if let Some(spec) = word.strip_prefix("-J") {
            flagged = true;
            jump = Some(spec.to_owned());
        } else {
            target.push(word);
        }
    }
    if !flagged || target.is_empty() {
        return (unquote(text).to_owned(), None);
    }
    (target.join(" "), jump.filter(|jump| !jump.is_empty()))
}

/// Splits `text` at white space, keeping what is inside double quotes
/// together and dropping the quotes.
fn shell_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let (mut quoted, mut started) = (false, false);
    for c in text.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            c => {
                word.push(c);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words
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

/// `visiting` holds the aliases being resolved, which stops a jump host
/// that names its own client from recursing forever.
fn build(
    alias: &str,
    target: &Target,
    blocks: &[Block],
    env: &Environment,
    visiting: &mut Vec<String>,
) -> HostConfig {
    let mut host_name = None;
    let mut port = None;
    let mut user = None;
    let mut identities: Vec<String> = Vec::new();
    let mut proxy: Option<String> = None;
    let mut proxy_command: Option<String> = None;
    let mut proxy_order = Vec::new();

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
            "proxyjump" if proxy.is_none() => {
                proxy = Some(option.value.clone());
                proxy_order.push(false);
            }
            "proxycommand" if proxy_command.is_none() => {
                proxy_command = Some(option.value.clone());
                proxy_order.push(true);
            }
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

    let port = target.port.or(port).unwrap_or(22);
    // OpenSSH uses whichever of the two the file names first.
    let proxy = match (proxy, proxy_command, proxy_order.first()) {
        (_, Some(command), Some(true)) => command_proxy(&command, &host_name, port, &user),
        (Some(jump), _, _) => jump_proxy(&jump, blocks, env, visiting),
        _ => None,
    };

    HostConfig {
        alias: alias.to_owned(),
        host_name,
        port,
        user,
        identity_files,
        proxy,
    }
}

/// How many jump hosts deep a configuration is followed.
const MAX_JUMP_DEPTH: usize = 8;

/// Resolves a comma separated `ProxyJump` list; `none` and a list that only
/// leads back to a host being resolved yield no proxy.
fn jump_proxy(
    list: &str,
    blocks: &[Block],
    env: &Environment,
    visiting: &mut Vec<String>,
) -> Option<Proxy> {
    if list.eq_ignore_ascii_case("none") || visiting.len() >= MAX_JUMP_DEPTH {
        return None;
    }
    let mut hops = Vec::new();
    for hop in list
        .split(',')
        .map(|hop| unquote(hop.trim()))
        .filter(|hop| !hop.is_empty())
    {
        if visiting.iter().any(|seen| seen == hop) {
            continue;
        }
        visiting.push(hop.to_owned());
        hops.push(build(hop, &Target::parse(hop), blocks, env, visiting));
        visiting.pop();
    }
    (!hops.is_empty()).then_some(Proxy::Jump(hops))
}

fn command_proxy(command: &str, host: &str, port: u16, user: &str) -> Option<Proxy> {
    if command.eq_ignore_ascii_case("none") {
        return None;
    }
    let port = port.to_string();
    let command = expand_tokens(command, &[('h', host), ('p', &port), ('r', user)]);
    Some(Proxy::Command(command))
}

/// Replaces `%x` tokens by the value listed for `x`; `%%` is a percent sign
/// and unknown tokens are kept as written. A value with white space in it,
/// such as a Windows user name, is put in quotes unless the command already
/// has it in some, so it stays one word for the shell.
fn expand_tokens(text: &str, tokens: &[(char, &str)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        if c == '"' {
            quoted = !quoted;
        }
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('%') | None => out.push('%'),
            Some(token) => {
                if let Some((_, value)) = tokens.iter().find(|(name, _)| *name == token) {
                    if !quoted && value.contains(char::is_whitespace) {
                        out.push('"');
                        out.push_str(value);
                        out.push('"');
                    } else {
                        out.push_str(value);
                    }
                } else {
                    out.push('%');
                    out.push(token);
                }
            }
        }
    }
    out
}

pub(crate) fn expand_identity(path: &str, host: &str, user: &str, env: &Environment) -> PathBuf {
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
        assert_eq!(web.proxy, None);
    }

    #[test]
    fn parses_equals_tabs_and_proxy_jump() {
        let hosts = hosts_in(CONFIG, &env());
        let db = &hosts[1];
        assert_eq!(db.host_name, "10.0.0.5");
        assert_eq!(db.user, "admin");
        assert_eq!(db.port, 2022);
        let Some(Proxy::Jump(hops)) = &db.proxy else {
            panic!("db jumps through bastion");
        };
        assert_eq!(hops.len(), 1);
        assert_eq!(hops[0].alias, "bastion");
        assert_eq!(hops[0].host_name, "bastion");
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
        let text = "Host a
  ProxyJump none
Host *
  ProxyJump hop
";
        assert_eq!(resolve_in("a", text, &env()).proxy, None);
        let b = resolve_in("b", text, &env());
        assert_eq!(b.route().len(), 2);
    }

    const CHAIN: &str = r"
Host edge
    HostName edge.example.com
    User jump
    Port 2222
    IdentityFile ~/.ssh/edge_key
Host mid
    HostName 10.0.0.2
    ProxyJump edge
Host inner
    HostName 10.0.1.9
    ProxyJump mid,carol@10.0.0.3:2200
";

    fn route_names(host: &HostConfig) -> Vec<String> {
        host.route().iter().map(|hop| hop.alias.clone()).collect()
    }

    #[test]
    fn jump_chains_resolve_every_hop_from_the_file() {
        let inner = resolve_in("inner", CHAIN, &env());
        // `mid` reaches the world through `edge`, so `edge` comes first.
        assert_eq!(
            route_names(&inner),
            ["edge", "mid", "carol@10.0.0.3:2200", "inner"]
        );
        let route = inner.route();
        assert_eq!(route[0].host_name, "edge.example.com");
        assert_eq!((route[0].user.as_str(), route[0].port), ("jump", 2222));
        assert_eq!(
            route[0].identity_files,
            [PathBuf::from("/nonexistent-home/.ssh/edge_key")]
        );
        assert_eq!(route[2].user, "carol");
        assert_eq!(route[2].port, 2200);
        assert_eq!(route[2].host_name, "10.0.0.3");
    }

    #[test]
    fn a_host_without_proxy_routes_to_itself() {
        let edge = resolve_in("edge", CHAIN, &env());
        assert_eq!(route_names(&edge), ["edge"]);
    }

    #[test]
    fn jump_cycles_are_cut() {
        let text = "Host a
  ProxyJump b
Host b
  ProxyJump a
";
        let a = resolve_in("a", text, &env());
        assert_eq!(route_names(&a), ["b", "a"]);
        let selfish = "Host s
  ProxyJump s
";
        assert_eq!(route_names(&resolve_in("s", selfish, &env())), ["s"]);
    }

    #[test]
    fn typed_jump_flag_beats_the_file() {
        let typed = resolve_in("inner -J me@gate:2022", CHAIN, &env());
        assert_eq!(typed.alias, "inner");
        assert_eq!(route_names(&typed), ["me@gate:2022", "inner"]);
        let gate = typed.route()[0];
        assert_eq!((gate.user.as_str(), gate.port), ("me", 2022));

        let before = resolve_in("-J edge,mid box", "", &env());
        assert_eq!(before.alias, "box");
        assert_eq!(route_names(&before), ["edge", "mid", "box"]);

        let glued = resolve_in("box -Jedge", "", &env());
        assert_eq!(route_names(&glued), ["edge", "box"]);

        let none = resolve_in("mid -J none", CHAIN, &env());
        assert_eq!(none.proxy, None);
    }

    #[test]
    fn a_user_name_with_a_space_is_one_target() {
        let spaced = resolve_in("Ana Lopez@box:2200", "", &env());
        assert_eq!(
            (spaced.user.as_str(), spaced.host_name.as_str(), spaced.port),
            ("Ana Lopez", "box", 2200)
        );
        let quoted = resolve_in("\"Ana Lopez@box\" -J \"Bo Li@gate,hop\"", "", &env());
        assert_eq!(quoted.user, "Ana Lopez");
        assert_eq!(route_names(&quoted), ["Bo Li@gate", "hop", "Ana Lopez@box"]);
        assert_eq!(quoted.route()[0].user, "Bo Li");
        let loose = resolve_in("Ana Lopez@box -J gate", "", &env());
        assert_eq!(loose.user, "Ana Lopez");
        assert_eq!(route_names(&loose), ["gate", "Ana Lopez@box"]);
    }

    #[test]
    fn a_saved_hop_is_never_taken_for_a_command_line() {
        let hop = resolve_hop_in("Bo Li@gate:2022", "", &env());
        assert_eq!(hop.alias, "Bo Li@gate:2022");
        assert_eq!((hop.user.as_str(), hop.port), ("Bo Li", 2022));
        let quoted = resolve_hop_in("\"Bo Li@gate\"", "", &env());
        assert_eq!(
            (quoted.user.as_str(), quoted.host_name.as_str()),
            ("Bo Li", "gate")
        );
        // A hop that merely looks like a flag is a host name, not an option.
        assert_eq!(resolve_hop_in("-Jx", "", &env()).host_name, "-Jx");
    }

    #[test]
    fn a_proxy_command_gets_a_spaced_user_as_one_word() {
        let text = "Host far
  User Ana Lopez
  ProxyCommand ssh -W %h:%p %r@gate
Host quoted
  User Ana Lopez
  ProxyCommand ssh -W %h:%p \"%r@gate\"
";
        assert_eq!(
            resolve_in("far", text, &env()).proxy,
            Some(Proxy::Command(
                "ssh -W far:22 \"Ana Lopez\"@gate".to_owned()
            ))
        );
        assert_eq!(
            resolve_in("quoted", text, &env()).proxy,
            Some(Proxy::Command(
                "ssh -W quoted:22 \"Ana Lopez@gate\"".to_owned()
            ))
        );
    }

    #[test]
    fn proxy_command_substitutes_tokens() {
        let text = "Host far
  HostName far.example.com
  Port 2200
  User ops
                      ProxyCommand nc-wrap %h %p %r 100%%
";
        let far = resolve_in("far", text, &env());
        assert_eq!(
            far.proxy,
            Some(Proxy::Command(
                "nc-wrap far.example.com 2200 ops 100%".to_owned()
            ))
        );
        assert_eq!(route_names(&far), ["far"]);
    }

    #[test]
    fn the_first_proxy_option_in_the_file_wins() {
        let jump_first = "Host x
  ProxyJump hop
  ProxyCommand cmd
";
        assert!(matches!(
            resolve_in("x", jump_first, &env()).proxy,
            Some(Proxy::Jump(_))
        ));
        let command_first = "Host x
  ProxyCommand cmd
  ProxyJump hop
";
        assert!(matches!(
            resolve_in("x", command_first, &env()).proxy,
            Some(Proxy::Command(_))
        ));
        let none = "Host x
  ProxyCommand none
";
        assert_eq!(resolve_in("x", none, &env()).proxy, None);
    }

    #[test]
    fn token_expansion() {
        assert_eq!(expand_tokens("a%hb%%c%z%", &[('h', "H")]), "aHb%c%z%");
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
