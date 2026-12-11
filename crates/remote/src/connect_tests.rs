//! Connection, host key, authentication and command tests against the
//! in-process server.

#![allow(clippy::assert_is_empty)]

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use futures::executor::block_on;
use russh::MethodKind;
use russh::keys::known_hosts::learn_known_hosts_path;
use russh::keys::ssh_key::{Algorithm, EcdsaCurve, HashAlg, PrivateKey};

use crate::testing::{
    HOME, KeyLogin, ScriptedPrompts, ServerOptions, TestServer, connect, generate_key, options,
    write_key,
};
use crate::{CREDENTIAL_SERVICE, CredentialStore, MemoryStore, Proxy, RemoteError};

fn password_server(methods: Option<Vec<MethodKind>>, keyboard_interactive: bool) -> TestServer {
    TestServer::start(ServerOptions {
        password: Some("s3cret".to_owned()),
        keyboard_interactive,
        methods,
        ..ServerOptions::default()
    })
}

#[test]
fn unknown_host_is_confirmed_recorded_and_not_asked_again() {
    let key = generate_key();
    let server = TestServer::start(ServerOptions {
        client_keys: vec![key.public_key().clone()],
        ..ServerOptions::default()
    });
    let directory = tempfile::tempdir().unwrap();
    let key_path = write_key(directory.path(), "id_ed25519", &key, None);
    // The directory does not exist yet; connecting must create it.
    let mut options = options(directory.path(), Arc::new(MemoryStore::new()));
    options.known_hosts = directory.path().join(".ssh").join("known_hosts");
    let host = server.host("box", vec![key_path]);

    let prompts = ScriptedPrompts::trusting();
    connect(host.clone(), &prompts, options.clone()).unwrap();

    let calls = prompts.host_key_calls();
    assert_eq!(calls.len(), 1);
    assert!(!calls[0].changed);
    assert_eq!(calls[0].host, "127.0.0.1");
    assert_eq!(calls[0].port, server.port);
    assert_eq!(calls[0].algorithm, "ssh-ed25519");
    assert_eq!(
        calls[0].fingerprint,
        server.host_key.fingerprint(HashAlg::Sha256).to_string()
    );
    let recorded = std::fs::read_to_string(&options.known_hosts).unwrap();
    let prefix = format!("[127.0.0.1]:{} ssh-ed25519 ", server.port);
    assert!(recorded.lines().any(|line| line.starts_with(&prefix)));

    let second = ScriptedPrompts::new();
    connect(host, &second, options).unwrap();
    assert!(second.host_key_calls().is_empty());
}

#[test]
fn declined_host_key_stops_before_authentication() {
    let key = generate_key();
    let server = TestServer::start(ServerOptions {
        client_keys: vec![key.public_key().clone()],
        ..ServerOptions::default()
    });
    let directory = tempfile::tempdir().unwrap();
    let key_path = write_key(directory.path(), "id_ed25519", &key, None);
    let options = options(directory.path(), Arc::new(MemoryStore::new()));

    let prompts = ScriptedPrompts::new();
    let result = connect(
        server.host("box", vec![key_path]),
        &prompts,
        options.clone(),
    );

    assert!(matches!(result, Err(RemoteError::HostKeyRejected)));
    assert!(!options.known_hosts.exists());
    assert_eq!(server.state.auth_attempts.load(Ordering::SeqCst), 0);
}

#[test]
fn changed_host_key_is_never_accepted_or_overwritten() {
    let key = generate_key();
    let server = TestServer::start(ServerOptions {
        client_keys: vec![key.public_key().clone()],
        ..ServerOptions::default()
    });
    let directory = tempfile::tempdir().unwrap();
    let key_path = write_key(directory.path(), "id_ed25519", &key, None);
    let options = options(directory.path(), Arc::new(MemoryStore::new()));
    let impostor = generate_key();
    learn_known_hosts_path(
        "127.0.0.1",
        server.port,
        impostor.public_key(),
        &options.known_hosts,
    )
    .unwrap();
    let before = std::fs::read_to_string(&options.known_hosts).unwrap();

    // Even a prompt that says "trust it" cannot get through.
    let prompts = ScriptedPrompts::trusting();
    let result = connect(
        server.host("box", vec![key_path]),
        &prompts,
        options.clone(),
    );

    match result {
        Err(RemoteError::HostKeyChanged { fingerprint }) => {
            assert_eq!(
                fingerprint,
                server.host_key.fingerprint(HashAlg::Sha256).to_string()
            );
        }
        other => panic!("expected HostKeyChanged, got {other:?}"),
    }
    let calls = prompts.host_key_calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].changed);
    assert_eq!(
        std::fs::read_to_string(&options.known_hosts).unwrap(),
        before
    );
    assert_eq!(server.state.auth_attempts.load(Ordering::SeqCst), 0);
}

#[test]
fn a_key_of_another_type_than_the_recorded_one_is_a_changed_key() {
    let key = generate_key();
    // The server only has an Ed25519 key, but the host is known by an ECDSA one.
    let server = TestServer::start(ServerOptions {
        client_keys: vec![key.public_key().clone()],
        ..ServerOptions::default()
    });
    let directory = tempfile::tempdir().unwrap();
    let key_path = write_key(directory.path(), "id_ed25519", &key, None);
    let options = options(directory.path(), Arc::new(MemoryStore::new()));
    let recorded = PrivateKey::random(
        &mut russh::keys::key::safe_rng(),
        Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP256,
        },
    )
    .unwrap();
    learn_known_hosts_path(
        "127.0.0.1",
        server.port,
        recorded.public_key(),
        &options.known_hosts,
    )
    .unwrap();
    let before = std::fs::read_to_string(&options.known_hosts).unwrap();

    let prompts = ScriptedPrompts::trusting();
    let result = connect(
        server.host("box", vec![key_path]),
        &prompts,
        options.clone(),
    );

    assert!(matches!(result, Err(RemoteError::HostKeyChanged { .. })));
    let calls = prompts.host_key_calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].changed);
    assert_eq!(
        std::fs::read_to_string(&options.known_hosts).unwrap(),
        before
    );
    assert_eq!(server.state.auth_attempts.load(Ordering::SeqCst), 0);
}

#[test]
fn recorded_host_key_algorithm_is_negotiated_first() {
    let ed25519 = generate_key();
    let ecdsa = PrivateKey::random(
        &mut russh::keys::key::safe_rng(),
        Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP256,
        },
    )
    .unwrap();
    let client = generate_key();
    let server = TestServer::start(ServerOptions {
        client_keys: vec![client.public_key().clone()],
        // Left to itself the client would pick the first, Ed25519.
        host_keys: vec![ed25519, ecdsa.clone()],
        ..ServerOptions::default()
    });
    let directory = tempfile::tempdir().unwrap();
    let key_path = write_key(directory.path(), "id_ed25519", &client, None);
    let options = options(directory.path(), Arc::new(MemoryStore::new()));
    learn_known_hosts_path(
        "127.0.0.1",
        server.port,
        ecdsa.public_key(),
        &options.known_hosts,
    )
    .unwrap();

    let prompts = ScriptedPrompts::new();
    connect(server.host("box", vec![key_path]), &prompts, options).unwrap();

    assert_eq!(prompts.host_key_calls(), []);
}

#[test]
fn unencrypted_key_logs_in_without_prompts() {
    let login = KeyLogin::new();
    let prompts = ScriptedPrompts::new();
    let session = connect(login.host.clone(), &prompts, login.options.clone()).unwrap();

    assert!(session.is_connected());
    assert_eq!(prompts.passphrase_calls() + prompts.password_calls(), 0);
    assert!(prompts.host_key_calls().is_empty());
    assert_eq!(login.server.state.auth_attempts.load(Ordering::SeqCst), 1);
}

#[test]
fn encrypted_key_asks_for_the_passphrase_until_it_fits() {
    let key = generate_key();
    let server = TestServer::start(ServerOptions {
        client_keys: vec![key.public_key().clone()],
        ..ServerOptions::default()
    });
    let directory = tempfile::tempdir().unwrap();
    let key_path = write_key(directory.path(), "id_ed25519", &key, Some("hunter2"));
    let options = options(directory.path(), Arc::new(MemoryStore::new()));
    server.trust(&options.known_hosts);

    let prompts = ScriptedPrompts::new();
    prompts.expect_passphrases(&[Some("nope"), Some("hunter2")]);
    connect(server.host("box", vec![key_path]), &prompts, options).unwrap();

    assert_eq!(prompts.passphrase_calls(), 2);
}

#[test]
fn passphrase_prompts_stop_after_three_wrong_answers() {
    let key = generate_key();
    let server = TestServer::start(ServerOptions {
        client_keys: vec![key.public_key().clone()],
        methods: Some(vec![MethodKind::PublicKey]),
        ..ServerOptions::default()
    });
    let directory = tempfile::tempdir().unwrap();
    let key_path = write_key(directory.path(), "id_ed25519", &key, Some("hunter2"));
    let options = options(directory.path(), Arc::new(MemoryStore::new()));
    server.trust(&options.known_hosts);

    let prompts = ScriptedPrompts::new();
    prompts.expect_passphrases(&[Some("a"), Some("b"), Some("c"), Some("hunter2")]);
    let result = connect(server.host("box", vec![key_path]), &prompts, options);

    assert!(matches!(result, Err(RemoteError::AuthFailed { .. })));
    assert_eq!(prompts.passphrase_calls(), 3);
}

#[test]
fn dismissed_passphrase_prompt_cancels() {
    let key = generate_key();
    let server = TestServer::start(ServerOptions {
        client_keys: vec![key.public_key().clone()],
        ..ServerOptions::default()
    });
    let directory = tempfile::tempdir().unwrap();
    let key_path = write_key(directory.path(), "id_ed25519", &key, Some("hunter2"));
    let options = options(directory.path(), Arc::new(MemoryStore::new()));
    server.trust(&options.known_hosts);

    let prompts = ScriptedPrompts::new();
    prompts.expect_passphrases(&[None]);
    let result = connect(server.host("box", vec![key_path]), &prompts, options);

    assert!(matches!(result, Err(RemoteError::Cancelled)));
}

#[test]
fn unreadable_and_unknown_key_files_are_skipped() {
    let login = KeyLogin::new();
    let directory = tempfile::tempdir().unwrap();
    let garbage = directory.path().join("garbage");
    std::fs::write(&garbage, "not a key").unwrap();
    let mut host = login.host.clone();
    host.identity_files.insert(0, garbage);
    host.identity_files
        .insert(0, directory.path().join("missing"));

    let prompts = ScriptedPrompts::new();
    connect(host, &prompts, login.options.clone()).unwrap();
    assert_eq!(prompts.passphrase_calls(), 0);
}

#[test]
fn password_is_prompted_then_saved_and_reused() {
    let server = password_server(None, false);
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::new());
    let options = options(directory.path(), store.clone());
    server.trust(&options.known_hosts);
    let host = server.host("box", vec![]);

    let first = ScriptedPrompts::new();
    first.expect_passwords(&[Some(("s3cret", true))]);
    connect(host.clone(), &first, options.clone()).unwrap();
    assert_eq!(first.password_calls(), 1);
    assert_eq!(
        store
            .get(CREDENTIAL_SERVICE, &server.account())
            .as_deref()
            .map(String::as_str),
        Some("s3cret")
    );

    let second = ScriptedPrompts::new();
    connect(host, &second, options).unwrap();
    assert_eq!(second.password_calls(), 0);
}

#[test]
fn password_is_not_saved_unless_asked() {
    let server = password_server(None, false);
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::new());
    let options = options(directory.path(), store.clone());
    server.trust(&options.known_hosts);

    let prompts = ScriptedPrompts::new();
    prompts.expect_passwords(&[Some(("s3cret", false))]);
    connect(server.host("box", vec![]), &prompts, options).unwrap();

    assert_eq!(store.get(CREDENTIAL_SERVICE, &server.account()), None);
}

#[test]
fn stale_saved_password_is_deleted_and_the_prompt_shown() {
    let server = password_server(None, false);
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::new());
    store
        .set(CREDENTIAL_SERVICE, &server.account(), "stale")
        .unwrap();
    let options = options(directory.path(), store.clone());
    server.trust(&options.known_hosts);

    let prompts = ScriptedPrompts::new();
    prompts.expect_passwords(&[Some(("s3cret", false))]);
    connect(server.host("box", vec![]), &prompts, options).unwrap();

    assert_eq!(prompts.password_calls(), 1);
    assert_eq!(server.state.password_attempts.load(Ordering::SeqCst), 2);
    assert_eq!(store.get(CREDENTIAL_SERVICE, &server.account()), None);
}

#[test]
fn wrong_password_is_retried_then_gives_up() {
    let server = password_server(None, false);
    let directory = tempfile::tempdir().unwrap();
    let options = options(directory.path(), Arc::new(MemoryStore::new()));
    server.trust(&options.known_hosts);

    let retry = ScriptedPrompts::new();
    retry.expect_passwords(&[Some(("wrong", false)), Some(("s3cret", false))]);
    connect(server.host("box", vec![]), &retry, options.clone()).unwrap();
    assert_eq!(retry.password_calls(), 2);

    let hopeless = ScriptedPrompts::new();
    hopeless.expect_passwords(&[
        Some(("a", false)),
        Some(("b", false)),
        Some(("c", false)),
        Some(("s3cret", false)),
    ]);
    let result = connect(server.host("box", vec![]), &hopeless, options);
    match result {
        Err(RemoteError::AuthFailed { methods_tried }) => {
            assert_eq!(methods_tried, ["password"]);
        }
        other => panic!("expected AuthFailed, got {other:?}"),
    }
    assert_eq!(hopeless.password_calls(), 3);
}

#[test]
fn dismissed_password_prompt_cancels() {
    let server = password_server(None, false);
    let directory = tempfile::tempdir().unwrap();
    let options = options(directory.path(), Arc::new(MemoryStore::new()));
    server.trust(&options.known_hosts);

    let result = connect(server.host("box", vec![]), &ScriptedPrompts::new(), options);

    assert!(matches!(result, Err(RemoteError::Cancelled)));
}

#[test]
fn keyboard_interactive_password_prompt_is_answered_as_a_password() {
    let server = password_server(Some(vec![MethodKind::KeyboardInteractive]), true);
    let directory = tempfile::tempdir().unwrap();
    let options = options(directory.path(), Arc::new(MemoryStore::new()));
    server.trust(&options.known_hosts);

    let prompts = ScriptedPrompts::new();
    prompts.expect_passwords(&[Some(("s3cret", false))]);
    connect(server.host("box", vec![]), &prompts, options.clone()).unwrap();
    assert_eq!(prompts.password_calls(), 1);

    let wrong = ScriptedPrompts::new();
    wrong.expect_passwords(&[
        Some(("bad", false)),
        Some(("bad", false)),
        Some(("bad", false)),
    ]);
    let result = connect(server.host("box", vec![]), &wrong, options);
    match result {
        Err(RemoteError::AuthFailed { methods_tried }) => {
            assert_eq!(methods_tried, ["keyboard-interactive"]);
        }
        other => panic!("expected AuthFailed, got {other:?}"),
    }
}

#[test]
fn silent_server_times_out() {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let directory = tempfile::tempdir().unwrap();
    let mut options = options(directory.path(), Arc::new(MemoryStore::new()));
    options.timeout = Duration::from_millis(300);
    let mut host = TestServer::start(ServerOptions::default()).host("box", vec![]);
    host.port = port;

    let result = connect(host, &ScriptedPrompts::trusting(), options);

    assert!(matches!(result, Err(RemoteError::Timeout)));
    drop(listener);
}

#[test]
fn closed_port_is_a_connect_error() {
    let port = {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.local_addr().unwrap().port()
    };
    let directory = tempfile::tempdir().unwrap();
    let options = options(directory.path(), Arc::new(MemoryStore::new()));
    let mut host = TestServer::start(ServerOptions::default()).host("box", vec![]);
    host.port = port;

    let result = connect(host, &ScriptedPrompts::trusting(), options);

    assert!(matches!(result, Err(RemoteError::Connect(_))));
}

/// A `ProxyCommand` that relays its standard streams to `port` on this
/// machine, or `None` where no runtime to write one with is installed.
fn write_relay(directory: &std::path::Path, port: u16) -> Option<String> {
    let works = std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !works {
        return None;
    }
    let script = directory.join("relay.js");
    std::fs::write(
        &script,
        format!(
            "const s=require('net').connect({port},'127.0.0.1');             process.stdin.pipe(s);s.pipe(process.stdout);s.on('close',()=>process.exit());"
        ),
    )
    .unwrap();
    Some(format!("node \"{}\"", script.display()))
}

#[test]
fn jump_host_forwards_the_connection_to_the_target() {
    let target = KeyLogin::new();
    // The jump host accepts the same key, and trusts nothing else.
    let jump_server = TestServer::start(ServerOptions {
        client_keys: vec![target.client_key.clone()],
        ..ServerOptions::default()
    });
    jump_server.trust(&target.options.known_hosts);
    let mut host = target.host.clone();
    host.proxy = Some(Proxy::Jump(vec![
        jump_server.host("jump", target.host.identity_files.clone()),
    ]));

    let session = connect(host, &ScriptedPrompts::new(), target.options.clone()).unwrap();

    assert_eq!(block_on(session.exec("echo hop")).unwrap().stdout, b"hop\n");
    let forwarded = jump_server.state.forwarded.lock().unwrap().clone();
    assert_eq!(forwarded, [format!("127.0.0.1:{}", target.server.port)]);
}

#[test]
fn jump_chains_log_in_to_every_hop_and_stay_open() {
    let target = KeyLogin::new();
    let key = target.client_key.clone();
    let first = TestServer::start(ServerOptions {
        client_keys: vec![key.clone()],
        ..ServerOptions::default()
    });
    let second = TestServer::start(ServerOptions {
        client_keys: vec![key],
        ..ServerOptions::default()
    });
    first.trust(&target.options.known_hosts);
    second.trust(&target.options.known_hosts);
    let identities = target.host.identity_files.clone();
    let mut host = target.host.clone();
    host.proxy = Some(Proxy::Jump(vec![
        first.host("first", identities.clone()),
        second.host("second", identities),
    ]));

    let session = connect(host, &ScriptedPrompts::new(), target.options.clone()).unwrap();

    assert!(session.is_connected());
    assert_eq!(block_on(session.exec("echo far")).unwrap().stdout, b"far\n");
    assert_eq!(
        first.state.forwarded.lock().unwrap().clone(),
        [format!("127.0.0.1:{}", second.port)]
    );
    assert_eq!(
        second.state.forwarded.lock().unwrap().clone(),
        [format!("127.0.0.1:{}", target.server.port)]
    );
}

#[test]
fn a_jump_host_that_refuses_login_stops_the_connection() {
    let target = KeyLogin::new();
    let strict = TestServer::start(ServerOptions::default());
    strict.trust(&target.options.known_hosts);
    let mut host = target.host.clone();
    host.proxy = Some(Proxy::Jump(vec![
        strict.host("strict", target.host.identity_files.clone()),
    ]));

    let result = connect(host, &ScriptedPrompts::new(), target.options.clone());

    assert!(result.is_err());
    assert!(target.server.state.forwarded.lock().unwrap().is_empty());
}

#[test]
fn proxy_command_carries_the_connection() {
    let login = KeyLogin::new();
    // A tiny relay: the command's standard streams are the server's socket.
    let relay = write_relay(login.directory.path(), login.server.port);
    let Some(command) = relay else {
        eprintln!("skipped: no scripting runtime to relay with");
        return;
    };
    let mut host = login.host.clone();
    host.proxy = Some(Proxy::Command(command));

    let session = connect(host, &ScriptedPrompts::new(), login.options.clone()).unwrap();

    assert_eq!(
        block_on(session.exec("echo via-proxy")).unwrap().stdout,
        b"via-proxy\n"
    );
}

#[test]
fn a_proxy_command_is_not_filled_in_with_names_a_shell_would_act_on() {
    let login = KeyLogin::new();
    for user in ["$(touch pwned)", "a&calc&", "-oProxyCommand=x"] {
        let mut host = login.host.clone();
        host.user = user.to_owned();
        host.proxy = Some(Proxy::Command("exit 1".to_owned()));
        let result = connect(host, &ScriptedPrompts::new(), login.options.clone());
        let Err(RemoteError::Ssh(message)) = result else {
            panic!("expected a refusal for {user:?}");
        };
        assert!(message.contains("proxy command is not run"), "{message}");
    }
}

#[test]
fn disconnect_closes_the_session() {
    let login = KeyLogin::new();
    let session = login.connect();
    let clone = session.clone();
    assert!(clone.is_connected());

    session.disconnect();

    assert!(!clone.is_connected());
    assert!(matches!(
        block_on(clone.exec("echo hi")),
        Err(RemoteError::Disconnected)
    ));
}

#[test]
fn losing_the_connection_is_announced_without_polling() {
    let session = KeyLogin::new().connect();
    let lost = session.lost();
    let runtime = crate::runtime::runtime().expect("the runtime starts");
    // Waiting for it holds nothing of the connection, which stays up meanwhile.
    let waiting = runtime
        .block_on(async { tokio::time::timeout(Duration::from_millis(200), session.lost()).await });
    assert!(waiting.is_err());

    session.disconnect();

    runtime
        .block_on(async { tokio::time::timeout(Duration::from_secs(5), lost).await })
        .expect("announced when the connection ended");
}

#[test]
fn a_new_connection_takes_the_place_of_a_lost_one_for_everything_using_the_session() {
    use vireo_fs::Fs;

    let login = KeyLogin::new();
    let session = login.connect();
    let files = crate::RemoteFs::new(session.clone());
    let file = files.to_local(&format!("{HOME}/notes.txt"));
    block_on(files.write(&file, b"before".to_vec())).unwrap();

    // The link breaks: nothing works over it, and the handle says so.
    session.disconnect();
    assert!(!files.session().is_connected());
    assert!(block_on(files.read(&file)).is_err());

    let fresh = login.connect();
    session.reattach(&fresh);
    drop(fresh);

    // The file system made before the loss reaches the host again, with no new one made.
    assert!(files.session().is_connected());
    assert!(!session.is_hung_up());
    assert_eq!(block_on(files.read(&file)).unwrap(), b"before");
    block_on(files.write(&file, b"after".to_vec())).unwrap();
    assert_eq!(block_on(files.read(&file)).unwrap(), b"after");
    assert_eq!(session.host().alias, "testbox");
    let output = block_on(session.exec("echo back")).unwrap();
    assert_eq!(
        output.stdout,
        b"back
"
    );
}

#[test]
fn replacing_a_connection_ends_the_old_one_but_not_the_session() {
    let login = KeyLogin::new();
    let session = login.connect();
    let old = session.lost();
    let watching = session.clone();

    session.reattach(&login.connect());

    let runtime = crate::runtime::runtime().expect("the runtime starts");
    runtime
        .block_on(async { tokio::time::timeout(Duration::from_secs(5), old).await })
        .expect("what waited for the old connection is told it ended");
    // Told apart from a loss: the session is up, and was not hung up.
    assert!(watching.is_connected());
    assert!(!watching.is_hung_up());
    assert!(watching.is_same(&session));
    // Waiting again is for the connection now in use, which is up.
    let waiting = runtime.block_on(async {
        tokio::time::timeout(Duration::from_millis(200), watching.lost()).await
    });
    assert!(waiting.is_err());
}

#[test]
fn a_session_the_person_hung_up_says_so() {
    let session = KeyLogin::new().connect();
    assert!(!session.is_hung_up());
    session.disconnect();
    assert!(session.is_hung_up());
}

#[test]
fn home_dir_asks_the_server() {
    let login = KeyLogin::new();
    assert_eq!(block_on(login.connect().home_dir()).unwrap(), HOME);
}

#[test]
fn exec_collects_output_and_status() {
    let session = KeyLogin::new().connect();

    let echoed = block_on(session.exec("echo héllo wörld")).unwrap();
    assert_eq!(echoed.status, Some(0));
    assert_eq!(echoed.stdout, "héllo wörld\n".as_bytes());
    assert!(echoed.stderr.is_empty());

    let failed = block_on(session.exec("fail")).unwrap();
    assert_eq!(failed.status, Some(7));
    assert_eq!(failed.stderr, b"boom\n");
    assert!(failed.stdout.is_empty());
}

#[test]
fn exec_stops_at_the_output_cap() {
    let session = KeyLogin::new().connect();

    let result = block_on(session.exec_limited("flood", 1000));
    assert!(matches!(
        result,
        Err(RemoteError::OutputTooLarge { limit: 1000 })
    ));

    let all = block_on(session.exec_limited("flood", 8 * 16 * 1024)).unwrap();
    assert_eq!(all.stdout.len(), 8 * 16 * 1024);
    assert_eq!(crate::MAX_EXEC_OUTPUT, 32 * 1024 * 1024);
}

#[test]
fn streamed_commands_report_output_while_they_run() {
    use crate::{ExecEvent, Wait};
    let session = KeyLogin::new().connect();
    let stream = session.exec_stream("trickle");

    // The first line is there while the command still has two to go.
    let first = stream.next(Duration::from_secs(5));
    assert_eq!(first, Ok(ExecEvent::Stdout(b"one\n".to_vec())));
    let mut text = String::new();
    let mut status = None;
    loop {
        match stream.next(Duration::from_secs(5)) {
            Ok(ExecEvent::Stdout(data)) => text.push_str(&String::from_utf8_lossy(&data)),
            Ok(ExecEvent::Exit(code)) => status = code,
            Ok(ExecEvent::Stderr(_)) => {}
            Err(wait) => {
                assert_eq!(wait, Wait::Finished);
                break;
            }
        }
    }
    assert_eq!(text, "two\nthree\n");
    assert_eq!(status, Some(0));
}

#[test]
fn streamed_commands_can_be_collected_and_report_failures() {
    let session = KeyLogin::new().connect();
    let failed = session
        .exec_stream("fail")
        .collect(Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        (failed.status, failed.stderr_text().as_str()),
        (Some(7), "boom")
    );

    session.disconnect();
    let refused = session
        .exec_stream("echo x")
        .collect(Duration::from_secs(5))
        .unwrap();
    assert_eq!(refused.status, None);
    assert!(refused.stderr_text().contains("disconnected"));
}

#[test]
fn commands_run_concurrently_on_one_session() {
    let session = KeyLogin::new().connect();
    let outputs = block_on(futures::future::join_all(
        (0..6).map(|n| session.exec(&format!("echo {n}"))),
    ));
    for (n, output) in outputs.into_iter().enumerate() {
        assert_eq!(output.unwrap().stdout, format!("{n}\n").as_bytes());
    }
}
