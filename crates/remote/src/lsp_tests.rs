//! Language servers on the host, run through the in-process SSH server,
//! which starts real `sh` processes. The server is a small shell script
//! that stands in for rust-analyzer; what is real is the process on the
//! other side of an SSH channel, its streams, the paths it is told and the
//! way the connection ends. A real language server is not run.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use futures::executor::block_on;
use ropey::Rope;
use vireo_editor_core::Point;
use vireo_lsp::{LanguageServer, LspError, ServerConfig, ServerEvent, path_from_uri};

use crate::testing::{KeyLogin, LocalShell, ServerOptions};
use crate::{RemoteFs, RemoteLauncher};

/// What an event of the server may take before the test gives up on it: far more than it needs,
/// since every wait is for the event itself and the end of the wait is the event.
const WAIT: Duration = Duration::from_secs(60);

/// A language server that answers the few messages the tests send, and
/// writes every message it receives to `lsp.log` in its folder, so the tests
/// can see which paths reached it. Messages are framed as
/// `Content-Length: <n>\r\n\r\n<body>`; the body is looked at with shell
/// patterns, which is enough for what the client sends. A body is read with `dd`, one byte at a
/// time, because that takes exactly what it is asked for from a pipe: the `head -c` of macOS
/// reads whole buffers and swallows the messages that follow the one it was asked for, which
/// the client sends one after the other once the server has answered `initialize`. The `dd` is
/// the only process the script starts for a message: starting one costs tens of milliseconds
/// with the `sh` of Windows, and many times that on a busy machine, which is where the time of
/// the tests went when the script started several for each line it read.
const FAKE_SERVER: &str = r#"
log=lsp.log

send() {
  printf 'Content-Length: %s\r\n\r\n%s' "${#1}" "$1"
}

field() {
  rest=${1#*\"$2\":\"}
  value=${rest%%\"*}
}

handle() {
  body=$1
  printf '%s\n' "$body" >> "$log"
  field "$body" method
  method=$value
  id=${body#*\"id\":}
  id=${id%%[,\}]*}
  case "$method" in
    initialize)
      send '{"jsonrpc":"2.0","id":'"$id"',"result":{"capabilities":{"textDocumentSync":1,"definitionProvider":true}}}'
      ;;
    shutdown)
      send '{"jsonrpc":"2.0","id":'"$id"',"result":null}'
      ;;
    exit)
      exit 0
      ;;
    textDocument/definition)
      send '{"jsonrpc":"2.0","id":'"$id"',"result":[{"uri":"file:///home/tester/proj/src/lib.rs","range":{"start":{"line":2,"character":4},"end":{"line":2,"character":9}}}]}'
      ;;
    textDocument/didOpen)
      field "$body" uri
      uri=$value
      send '{"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":{"uri":"'"$uri"'","diagnostics":[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}},"severity":2,"message":"from the host"}]}}'
      ;;
    *)
      case "$body" in
        *'"id":'*) send '{"jsonrpc":"2.0","id":'"$id"',"result":null}' ;;
      esac
      ;;
  esac
}

cr=$(printf '\r')
length=0
while IFS= read -r line; do
  line=${line%"$cr"}
  case "$line" in
    Content-Length:*) length=${line#Content-Length: } ;;
    '') handle "$(dd bs=1 count="$length" 2>/dev/null)" ;;
  esac
done
"#;

struct Host {
    login: KeyLogin,
    fs: RemoteFs,
    launcher: RemoteLauncher,
}

impl Host {
    fn new() -> Option<Self> {
        if !LocalShell::available() || which::which("dd").is_err() {
            eprintln!("skipped: needs sh and dd");
            return None;
        }
        let login = KeyLogin::with(ServerOptions {
            run_shell: true,
            ..ServerOptions::default()
        });
        let script = login.server.on_disk("/home/tester/proj/fake-lsp.sh");
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::write(&script, FAKE_SERVER.replace("\r\n", "\n")).unwrap();
        let session = login.connect();
        Some(Self {
            fs: RemoteFs::new(session.clone()),
            launcher: RemoteLauncher::new(session),
            login,
        })
    }

    fn root(&self) -> PathBuf {
        self.fs.to_local("/home/tester/proj")
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.login.server.on_disk("/home/tester/proj/lsp.log"))
            .unwrap_or_default()
    }

    fn start(
        &self,
        config: &ServerConfig,
    ) -> Result<(LanguageServer, mpsc::Receiver<ServerEvent>), LspError> {
        let (sender, events) = mpsc::channel();
        let server =
            LanguageServer::start_with(&self.launcher, config, &self.root(), move |event| {
                let _ = sender.send(event);
            })?;
        Ok((server, events))
    }
}

fn fake_server() -> ServerConfig {
    ServerConfig {
        name: "fake".to_owned(),
        command: PathBuf::from("sh"),
        // Relative to the folder the server is started in, which is the
        // project's folder on the host.
        args: vec!["fake-lsp.sh".to_owned()],
        language_ids: vec!["rust".to_owned()],
    }
}

fn next_event(events: &mpsc::Receiver<ServerEvent>) -> ServerEvent {
    events.recv_timeout(WAIT).expect("an event of the server")
}

#[test]
fn a_server_on_the_host_is_told_the_hosts_paths_and_answers_with_ours() {
    let Some(host) = Host::new() else { return };
    let (server, events) = host.start(&fake_server()).expect("it starts");
    let main = host.fs.to_local("/home/tester/proj/src/main.rs");
    let rope = Rope::from_str("fn main() {}\n");

    server.did_open(&main, "rust", 1, &rope).expect("open");
    let ServerEvent::Diagnostics {
        uri, diagnostics, ..
    } = next_event(&events)
    else {
        panic!("diagnostics first");
    };
    // The server published them for the path it knows; they arrive for ours.
    assert_eq!(path_from_uri(&uri), Some(main.clone()));
    assert_eq!(diagnostics[0].message, "from the host");

    let found = block_on(server.definition(&main, &rope, Point { row: 0, column: 0 }))
        .expect("a definition");
    assert_eq!(
        path_from_uri(&found[0].uri),
        Some(host.fs.to_local("/home/tester/proj/src/lib.rs"))
    );
    assert_eq!(
        host.fs
            .to_remote(&path_from_uri(&found[0].uri).unwrap())
            .unwrap(),
        "/home/tester/proj/src/lib.rs"
    );

    server.shutdown();
    let log = host.log();
    // Everything the server saw named the host's own paths and nothing
    // of Vireo's virtual roots.
    assert!(
        log.contains(r#""rootUri":"file:///home/tester/proj""#),
        "{log}"
    );
    assert!(
        log.contains(r#""uri":"file:///home/tester/proj/src/main.rs""#),
        "{log}"
    );
    assert!(!log.contains("vireo-ssh"), "{log}");
    // It cannot watch a process that is not on its machine.
    assert!(log.contains(r#""processId":null"#), "{log}");
}

#[test]
fn a_missing_server_is_reported_with_what_the_shell_said() {
    let Some(host) = Host::new() else { return };
    let config = ServerConfig {
        command: PathBuf::from("vireo-definitely-not-installed"),
        args: Vec::new(),
        ..fake_server()
    };
    let (server, events) = host.start(&config).expect("the command line starts");
    let ServerEvent::Exited { status, stderr } = next_event(&events) else {
        panic!("it never started");
    };
    assert_eq!(status, Some(127));
    assert!(
        stderr.is_some_and(|text| text.contains("not found")),
        "the shell says why"
    );
    let answer = block_on(server.definition(
        Path::new(&host.fs.to_local("/home/tester/proj/a.rs")),
        &Rope::new(),
        Point { row: 0, column: 0 },
    ));
    assert!(answer.is_err());
}

#[test]
fn losing_the_connection_ends_the_server_and_fails_what_waits_for_it() {
    let Some(host) = Host::new() else { return };
    let (server, events) = host.start(&fake_server()).expect("it starts");
    let main = host.fs.to_local("/home/tester/proj/src/main.rs");
    server
        .did_open(&main, "rust", 1, &Rope::new())
        .expect("open");
    assert!(matches!(
        next_event(&events),
        ServerEvent::Diagnostics { .. }
    ));

    host.launcher_session().disconnect();

    let exited = loop {
        if let ServerEvent::Exited { status, .. } = next_event(&events) {
            break status;
        }
    };
    assert_eq!(exited, None, "no exit code came before the link went down");
    let answer = block_on(server.definition(&main, &Rope::new(), Point { row: 0, column: 0 }));
    assert_eq!(answer.unwrap_err(), LspError::ServerExited);
}

#[test]
fn programs_are_looked_up_on_the_hosts_path() {
    let Some(host) = Host::new() else { return };
    let found = block_on(
        host.launcher_session()
            .find_programs(&["sh", "vireo-definitely-not-installed"]),
    )
    .expect("the lookup runs");
    assert!(found["sh"].starts_with('/'), "{found:?}");
    assert!(!found.contains_key("vireo-definitely-not-installed"));
}

impl Host {
    fn launcher_session(&self) -> crate::Session {
        self.fs.session().clone()
    }
}
