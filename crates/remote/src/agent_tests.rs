//! Login through an SSH agent, served by russh's own agent implementation on
//! a socket (Unix) or named pipe (Windows) in a temporary location.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use futures::executor::block_on;
use russh::MethodKind;
use russh::keys::PrivateKey;
use russh::keys::agent::client::AgentClient;
use russh::keys::agent::server::{Agent, serve};

use crate::testing::{ScriptedPrompts, ServerOptions, TestServer, connect, generate_key, options};
use crate::{AgentConfig, MemoryStore, RemoteError, runtime};

#[derive(Clone)]
struct AllowAll;

impl Agent for AllowAll {}

/// Starts an agent and loads `key` into it; returns how to reach it.
fn start_agent(key: Option<&PrivateKey>) -> AgentConfig {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let id = format!(
        "vireo-test-agent-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    );
    let rt = runtime::runtime().unwrap();

    #[cfg(unix)]
    let (config, listener) = {
        let path = std::env::temp_dir().join(format!("{id}.sock"));
        let _enter = rt.enter();
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        (AgentConfig::Socket(path), listener)
    };
    #[cfg(unix)]
    let accepted = futures::stream::unfold(listener, |listener| async move {
        let connection = listener.accept().await.map(|(stream, _)| stream);
        Some((connection, listener))
    });

    #[cfg(windows)]
    let (config, first) = {
        use tokio::net::windows::named_pipe::ServerOptions;
        let name = format!(r"\\.\pipe\{id}");
        let _enter = rt.enter();
        let first = ServerOptions::new()
            .first_pipe_instance(true)
            .create(&name)
            .unwrap();
        (AgentConfig::Socket(name.into()), first)
    };
    #[cfg(windows)]
    let accepted = {
        use tokio::net::windows::named_pipe::ServerOptions;
        let name = format!(r"\\.\pipe\{id}");
        futures::stream::unfold(Some(first), move |pending| {
            let name = name.clone();
            async move {
                let pipe = match pending {
                    Some(pipe) => pipe,
                    None => ServerOptions::new().create(&name).ok()?,
                };
                pipe.connect().await.ok()?;
                Some((Ok::<_, std::io::Error>(pipe), None))
            }
        })
    };

    rt.spawn(async move {
        let _ = serve(Box::pin(accepted), AllowAll).await;
    });

    if let Some(key) = key {
        let key = key.clone();
        let AgentConfig::Socket(path) = config.clone() else {
            unreachable!("the test agent is always a socket");
        };
        block_on(runtime::spawn(async move {
            #[cfg(unix)]
            let mut client = AgentClient::connect_uds(path).await.unwrap();
            #[cfg(windows)]
            let mut client = AgentClient::connect_named_pipe(path).await.unwrap();
            client.add_identity(&key, &[]).await.unwrap();
        }))
        .unwrap();
    }
    config
}

fn server_for(key: &PrivateKey, methods: Option<Vec<MethodKind>>) -> TestServer {
    TestServer::start(ServerOptions {
        client_keys: vec![key.public_key().clone()],
        methods,
        ..ServerOptions::default()
    })
}

#[test]
fn agent_key_logs_in_without_any_key_file() {
    let key = generate_key();
    let server = server_for(&key, None);
    let directory = tempfile::tempdir().unwrap();
    let mut options = options(directory.path(), Arc::new(MemoryStore::new()));
    options.agent = start_agent(Some(&key));
    server.trust(&options.known_hosts);

    let prompts = ScriptedPrompts::new();
    let session = connect(server.host("box", vec![]), &prompts, options).unwrap();

    assert!(session.is_connected());
    assert_eq!(prompts.passphrase_calls() + prompts.password_calls(), 0);
    assert_eq!(server.state.auth_attempts.load(Ordering::SeqCst), 1);
}

#[test]
fn agent_without_the_right_key_fails_cleanly() {
    let accepted = generate_key();
    let server = server_for(&accepted, Some(vec![MethodKind::PublicKey]));
    let directory = tempfile::tempdir().unwrap();
    let mut options = options(directory.path(), Arc::new(MemoryStore::new()));
    options.agent = start_agent(Some(&generate_key()));
    server.trust(&options.known_hosts);

    let result = connect(server.host("box", vec![]), &ScriptedPrompts::new(), options);

    match result {
        Err(RemoteError::AuthFailed { methods_tried }) => assert_eq!(methods_tried, ["agent"]),
        other => panic!("expected AuthFailed, got {other:?}"),
    }
}

#[test]
fn an_agent_key_the_server_already_refused_is_not_tried_as_a_file() {
    let key = generate_key();
    let server = server_for(&generate_key(), Some(vec![MethodKind::PublicKey]));
    let directory = tempfile::tempdir().unwrap();
    let key_path = crate::testing::write_key(directory.path(), "id", &key, Some("pw"));
    let mut options = options(directory.path(), Arc::new(MemoryStore::new()));
    options.agent = start_agent(Some(&key));
    server.trust(&options.known_hosts);

    let prompts = ScriptedPrompts::new();
    let result = connect(server.host("box", vec![key_path]), &prompts, options);

    assert!(matches!(result, Err(RemoteError::AuthFailed { .. })));
    // The agent already offered this key, so its passphrase is never asked.
    assert_eq!(prompts.passphrase_calls(), 0);
}

#[test]
fn unreachable_agent_is_ignored() {
    let login = crate::testing::KeyLogin::new();
    let mut options = login.options.clone();
    options.agent = AgentConfig::Socket(login.directory.path().join("no-such-agent"));

    let session = connect(login.host.clone(), &ScriptedPrompts::new(), options).unwrap();

    assert!(session.is_connected());
}
