//! A real SSH and SFTP server on the loopback interface, to try Vireo against by hand: connecting,
//! losing the connection, getting it back, searching over SFTP. It is not a test: it serves a
//! folder until it is told to stop, which is why it is ignored unless asked for.
//!
//! ```text
//! VIREO_QA_SERVER=<folder> VIREO_QA_PORT=2222 \
//!     cargo test -p vireo-remote --lib qa_server -- --ignored --nocapture
//! ```
//!
//! The folder gets `root/`, which is what the host's `/` is (with `home/tester` in it, the home of
//! the only account), and `keys/`, with the key to sign in with (`id_ed25519`) and the key of the
//! host. Both stay where they are between runs, so that a server that is started again is the
//! same machine to the client. Create a file `stop` in the folder, or end the process, to stop it.
//! `VIREO_QA_SHELL=1` lets the host run commands with this machine's `sh`. `VIREO_QA_PASSWORD`
//! lets the account sign in with that password as well, which a connection needs to have a secret
//! of its own to keep.

use std::path::{Path, PathBuf};
use std::time::Duration;

use russh::keys::ssh_key::PrivateKey;

use crate::testing::{ServerOptions, TestServer, generate_key, write_key};

/// The key kept as `name` in `folder`, made and written there the first time.
fn kept_key(folder: &Path, name: &str) -> PrivateKey {
    let path = folder.join(name);
    if let Ok(text) = std::fs::read_to_string(&path) {
        return russh::keys::decode_secret_key(&text, None).expect("a key of ours");
    }
    let key = generate_key();
    write_key(folder, name, &key, None);
    key
}

#[test]
#[ignore = "serves a host for trying Vireo by hand until it is stopped"]
fn serve_a_host_until_stopped() {
    let Some(folder) = std::env::var_os("VIREO_QA_SERVER").map(PathBuf::from) else {
        eprintln!("Set VIREO_QA_SERVER to the folder that holds the host's files and keys.");
        return;
    };
    let port = std::env::var("VIREO_QA_PORT")
        .ok()
        .and_then(|port| port.parse().ok())
        .unwrap_or(0);
    let keys = folder.join("keys");
    std::fs::create_dir_all(&keys).expect("a folder for the keys");
    let client_key = kept_key(&keys, "id_ed25519");
    let host_key = kept_key(&keys, "host_ed25519");
    let server = TestServer::start(ServerOptions {
        client_keys: vec![client_key.public_key().clone()],
        host_keys: vec![host_key],
        run_shell: std::env::var_os("VIREO_QA_SHELL").is_some(),
        password: std::env::var("VIREO_QA_PASSWORD").ok(),
        sandbox: Some(folder.join("root")),
        port,
        ..ServerOptions::default()
    });
    println!("listening on 127.0.0.1:{}", server.port);
    println!(
        "sign in as tester with {}",
        keys.join("id_ed25519").display()
    );
    let stop = folder.join("stop");
    while !stop.exists() {
        std::thread::sleep(Duration::from_millis(200));
    }
}
