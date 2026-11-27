//! The hosts of an OpenSSH config, each resolved as `ssh` would, and nothing secret: the file
//! has none.

use std::path::Path;

use super::{Found, candidate};
use crate::config::{self, HostConfig, Proxy};
use crate::connections::model::Connection;

/// The hosts of the config file at `path`; none when it is not there.
pub fn ssh_config(path: &Path) -> Found {
    from_hosts(&config::ssh_config_hosts(path))
}

fn from_hosts(hosts: &[HostConfig]) -> Found {
    let mut found = Found::default();
    for host in hosts {
        let connection = Connection::from_host(host);
        // A command that reaches the host cannot be kept, which the notes of the connection say.
        let note = matches!(host.proxy, Some(Proxy::Command(_)))
            .then(|| "Reached through a ProxyCommand, which is not kept.".to_owned());
        let made = candidate(connection, note);
        found.add(&host.alias, made);
    }
    found
}

/// The hosts of a config written as `text`.
#[cfg(test)]
pub(super) fn from_text(text: &str, env: &config::Environment) -> Found {
    from_hosts(&config::hosts_in(text, env))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connections::model::Auth;

    fn env() -> config::Environment {
        config::Environment {
            home: Some("/home/ana".into()),
            user: "ana".into(),
        }
    }

    const CONFIG: &str = "\
Host devbox
  HostName 10.0.0.5
  Port 2222
  User dev
  IdentityFile /keys/dev

Host inner
  HostName inner.example.com
  ProxyJump ops@gate.example.com

Host tunnelled
  HostName far.example.com
  ProxyCommand nc -X 5 -x proxy:1080 %h %p

Host web-*
  User www

Host *
  User ana
  ServerAliveInterval 30
";

    #[test]
    fn each_concrete_host_is_a_candidate_and_patterns_are_not() {
        let found = from_text(CONFIG, &env());
        let names: Vec<_> = found
            .candidates
            .iter()
            .map(|candidate| candidate.connection.name.as_str())
            .collect();
        assert_eq!(names, ["devbox", "inner", "tunnelled"]);
        assert_eq!(found.skipped.len(), 0);
    }

    #[test]
    fn a_host_keeps_its_address_its_user_its_key_and_its_jump_hosts() {
        let found = from_text(CONFIG, &env());
        let dev = &found.candidates[0].connection;
        assert_eq!(dev.address(), "dev@10.0.0.5:2222");
        assert_eq!(
            dev.auth,
            Auth::KeyFile {
                path: "/keys/dev".into()
            }
        );
        let inner = &found.candidates[1].connection;
        assert_eq!(inner.user, "ana");
        assert_eq!(inner.jump_hosts, ["ops@gate.example.com"]);
    }

    #[test]
    fn a_proxy_command_is_noted_because_it_cannot_come_along() {
        let found = from_text(CONFIG, &env());
        assert!(found.candidates[0].note.is_none());
        assert!(
            found.candidates[2]
                .note
                .as_deref()
                .is_some_and(|note| note.contains("ProxyCommand"))
        );
    }

    #[test]
    fn a_file_that_is_not_there_has_no_hosts() {
        let found = ssh_config(Path::new("no-such-ssh-config-file"));
        assert!(found.candidates.is_empty() && found.skipped.is_empty());
    }
}
