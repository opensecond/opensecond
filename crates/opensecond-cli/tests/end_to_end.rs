//! The `opensecond` binary against a real `opensecond-server` on a throwaway database: pairing with
//! the server's own pairing link, every read-only command, a question answered by a scripted
//! agent (asked, piped and in the chat), and signing out.
//!
//! These tests need a built server, named by `OPENSECOND_SERVER_BIN`, so they are ignored by
//! default; CI builds the server and runs them:
//!
//! ```sh
//! cargo build -p opensecond-server
//! OPENSECOND_SERVER_BIN=target/debug/opensecond-server \
//!   cargo nextest run -p opensecond-cli --run-ignored only
//! ```
#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test helpers: a failure here fails the test that called them"
)]

use std::io::Write as _;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

/// What the scripted agent answers every message with.
const PONG: &str = "pong from the test agent";

/// A scripted agent CLI: it speaks the agent's stream-json, answering every user message with
/// [`PONG`].
const AGENT: &str = r#"#!/bin/sh
echo '{"type":"system","subtype":"init","session_id":"e2e-session"}'
while IFS= read -r line; do
  case "$line" in
    *'"type":"user"'*)
      echo '{"type":"assistant","message":{"content":[{"type":"text","text":"pong from the test agent"}]}}'
      echo '{"type":"result","subtype":"success","is_error":false,"result":"pong from the test agent"}'
      ;;
  esac
done
"#;

/// A server on a throwaway database, stopped when dropped.
struct Server {
    child: Child,
    url: String,
    dir: tempfile::TempDir,
    bin: PathBuf,
}

impl Server {
    fn start() -> Self {
        let bin = PathBuf::from(
            std::env::var_os("OPENSECOND_SERVER_BIN")
                .expect("OPENSECOND_SERVER_BIN names a built opensecond-server"),
        );
        let dir = tempfile::tempdir().unwrap();
        let agent = dir.path().join("agent.sh");
        std::fs::write(&agent, AGENT).unwrap();
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let listen = format!("127.0.0.1:{port}");
        let child = Command::new(&bin)
            .arg("serve")
            .args(["--listen", &listen])
            .args(["--database-url", &database(dir.path())])
            .args([
                "--secrets-dir",
                &dir.path().join("secrets").to_string_lossy(),
            ])
            .args(["--agent-command", &agent.to_string_lossy()])
            .env("OPENSECOND_LOG", "warn")
            .current_dir(dir.path())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let server = Self {
            child,
            url: format!("http://{listen}"),
            dir,
            bin,
        };
        server.wait_until_up();
        server
    }

    /// Waits until the server answers its health check (its port opens before it is ready).
    fn wait_until_up(&self) {
        use std::io::Read as _;
        let started = Instant::now();
        let address = self.url.trim_start_matches("http://").to_owned();
        while started.elapsed() < Duration::from_secs(120) {
            if let Ok(mut stream) = std::net::TcpStream::connect(&address) {
                let mut answer = String::new();
                let asked = stream
                    .write_all(b"GET /health HTTP/1.0\r\nHost: localhost\r\n\r\n")
                    .and_then(|()| stream.read_to_string(&mut answer));
                if asked.is_ok()
                    && (answer.starts_with("HTTP/1.0 200") || answer.starts_with("HTTP/1.1 200"))
                {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("the server didn't answer its health check");
    }

    /// `opensecond-server pair --json`: a one-time code and its pairing link.
    fn pairing(&self) -> Value {
        let output = Command::new(&self.bin)
            .arg("pair")
            .arg("--json")
            .args(["--database-url", &database(self.dir.path())])
            .args(["--listen", self.url.trim_start_matches("http://")])
            .current_dir(self.dir.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "pair: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    /// Enables a built-in extension live on `self` using the signed-in CLI's access token.
    fn enable_builtin_plugin(&self, cli: &Cli, plugin_id: &str) {
        use std::io::Read as _;
        let session_path = std::fs::read_dir(cli.config.path().join("sessions"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let session: Value =
            serde_json::from_slice(&std::fs::read(&session_path).unwrap()).unwrap();
        let token = session["access"]
            .as_str()
            .or_else(|| session["tokens"]["access"].as_str())
            .expect("saved session carries an access token");
        let body = r#"{"enabled":true}"#;
        let address = self.url.trim_start_matches("http://");
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        let request = format!(
            "PATCH /api/plugins/builtin/{plugin_id} HTTP/1.0\r\n\
             Host: localhost\r\n\
             Authorization: Bearer {token}\r\n\
             Content-Type: application/json\r\n\
             Content-Length: {}\r\n\
             \r\n\
             {body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert!(
            answer.starts_with("HTTP/1.0 200") || answer.starts_with("HTTP/1.1 200"),
            "PATCH /api/plugins/builtin/{plugin_id} failed: {answer}"
        );
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // Killing a child that already exited fails, which is fine.
        self.child.kill().unwrap_or_default();
        self.child.wait().ok();
    }
}

fn database(dir: &Path) -> String {
    format!("sqlite://{}", dir.join("opensecond.db").display())
}

/// The CLI, with its own folder and no keychain, no colour, no server from the environment.
struct Cli {
    config: tempfile::TempDir,
}

impl Cli {
    fn new() -> Self {
        Self {
            config: tempfile::tempdir().unwrap(),
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_opensecond"));
        command
            .args(args)
            .env("OPENSECOND_CONFIG_DIR", self.config.path())
            .env("OPENSECOND_CREDENTIALS", "file")
            .env("NO_COLOR", "1")
            .env_remove("OPENSECOND_SERVER")
            .env_remove("DBUS_SESSION_BUS_ADDRESS");
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).stdin(Stdio::null()).output().unwrap()
    }

    fn run_with_stdin(&self, args: &[&str], stdin: &str) -> Output {
        let mut child = self
            .command(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    /// Runs a command with `--json`, wanting exit code `code`: its JSON.
    fn json(&self, args: &[&str], code: i32) -> Value {
        let mut args = args.to_vec();
        args.push("--json");
        let output = self.run(&args);
        assert_eq!(
            output.status.code(),
            Some(code),
            "opensecond {args:?}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
            panic!(
                "opensecond {args:?} printed no JSON ({error}): {}",
                String::from_utf8_lossy(&output.stdout)
            )
        })
    }
}

fn text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
#[ignore = "needs a built opensecond-server in OPENSECOND_SERVER_BIN"]
fn pairs_reads_asks_chats_and_signs_out() {
    let server = Server::start();
    let cli = Cli::new();

    // Before pairing: the server answers, this computer isn't signed in.
    let status = cli.json(&["status", "--server", &server.url], 3);
    assert_eq!(status["reachable"], true);
    assert_eq!(status["signedIn"], false);
    assert_eq!(cli.json(&["rooms"], 3)["error"]["kind"], "signIn");

    // Pair with the server's own link: the machine it names must answer. A hut listening on
    // loopback puts no route in its link, so the server is given.
    let pairing = server.pairing();
    let link = pairing["link"].as_str().expect("a pairing link");
    let paired = cli.json(&["pair", link, "--server", &server.url], 0);
    assert_eq!(paired["server"], server.url.as_str());
    assert_eq!(paired["machine"], pairing["machine"]);
    assert_eq!(paired["credentials"], "file");

    // A used code doesn't work twice.
    let again = cli.run(&["pair", link, "--server", &server.url]);
    assert_eq!(again.status.code(), Some(1));

    let status = cli.json(&["status"], 0);
    assert_eq!(status["signedIn"], true);
    assert!(
        status["version"].as_str().is_some(),
        "the server says its version: {status}"
    );
    assert!(status["device"]["id"].as_i64().is_some());

    let doctor = cli.json(&["doctor"], 0);
    let verdict = |area: &str| {
        doctor["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|check| check["area"] == area)
            .map(|check| check["verdict"].clone())
    };
    assert_eq!(verdict("server"), Some("ok".into()));
    assert_eq!(verdict("sign-in"), Some("ok".into()));
    assert_eq!(verdict("clock"), Some("ok".into()));
    assert_eq!(verdict("tls"), Some("ok".into()));

    let rooms = cli.json(&["rooms"], 0);
    assert!(rooms.as_array().unwrap().iter().any(|room| room["id"] == 1));
    // Fresh installs start clean with Tasks off; enabling it live mounts /api/tasks immediately.
    assert_eq!(cli.json(&["tasks"], 5)["error"]["kind"], "notFound");
    server.enable_builtin_plugin(&cli, "tasks");
    assert!(cli.json(&["tasks"], 0).is_array());
    assert!(cli.json(&["tasks", "--closed"], 0).is_array());
    assert!(
        cli.json(&["tasks", "--all", "--status", "done"], 0)
            .is_array()
    );
    assert_eq!(cli.json(&["task", "T-999"], 5)["error"]["kind"], "notFound");
    assert!(cli.json(&["huts", "list"], 0).is_array());
    assert_eq!(
        cli.json(&["huts", "show", "nowhere"], 5)["error"]["kind"],
        "notFound"
    );
    let human = cli.run(&["status"]);
    assert!(
        text(&human).contains("signed in as Terminal"),
        "{}",
        text(&human)
    );
    assert!(!text(&human).contains('\x1b'), "no colour into a pipe");

    // Ask: the scripted agent answers.
    let asked = cli.json(&["ask", "ping"], 0);
    assert_eq!(asked["answer"], PONG);
    let piped = cli.run_with_stdin(&["ask", "what is this?"], "a line of a log\n");
    assert_eq!(
        piped.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&piped.stderr)
    );
    assert_eq!(text(&piped).trim(), PONG);
    let chat = cli.run_with_stdin(&["chat"], "hello\n/quit\n");
    assert_eq!(
        chat.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&chat.stderr)
    );
    assert!(text(&chat).contains(PONG), "{}", text(&chat));

    let version = cli.json(&["version"], 0);
    assert_eq!(version["server"], server.url.as_str());
    assert!(version["serverVersion"].as_str().is_some());
    let completions = cli.run(&["completions", "bash"]);
    assert!(text(&completions).contains("opensecond"));

    // Sign out: off the server's list, and the session gone here.
    let out = cli.json(&["logout"], 0);
    assert_eq!(out["revoked"], true);
    assert_eq!(
        cli.json(&["status", "--server", &server.url], 3)["signedIn"],
        false
    );
    let sessions = cli.config.path().join("sessions");
    assert_eq!(
        std::fs::read_dir(&sessions).unwrap().count(),
        0,
        "signed out, and a look at the server left nothing in {}",
        sessions.display()
    );
}

#[test]
#[ignore = "needs a built opensecond-server in OPENSECOND_SERVER_BIN"]
fn a_code_needs_its_server_and_a_wrong_one_is_refused() {
    let server = Server::start();
    let cli = Cli::new();
    let usage = cli.run(&["pair", "ABCD-EFGH"]);
    assert_eq!(usage.status.code(), Some(2));
    let refused = cli.json(&["pair", "ABCD-EFGH", "--server", &server.url], 1);
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("didn't work")
    );
    let code = server.pairing()["code"].as_str().unwrap().to_owned();
    let paired = cli.json(&["pair", &code, "--server", &server.url], 0);
    assert_eq!(paired["machine"], Value::Null);
    assert_eq!(cli.json(&["status"], 0)["signedIn"], true);
    let gone = cli.json(&["status", "--server", "http://127.0.0.1:9"], 4);
    assert_eq!(gone["reachable"], false);
}

#[test]
#[ignore = "needs a built opensecond-server in OPENSECOND_SERVER_BIN"]
fn a_new_hut_gets_a_code_and_an_unknown_one_cant_be_forgotten() {
    let server = Server::start();
    let cli = Cli::new();
    let code = server.pairing()["code"].as_str().unwrap().to_owned();
    cli.json(&["pair", &code, "--server", &server.url], 0);
    let added = cli.json(&["huts", "add", "--reach", "http://192.168.1.10:18990"], 0);
    assert!(added["code"].as_str().is_some_and(|code| !code.is_empty()));
    assert!(
        added["install"]["shell"]
            .as_str()
            .unwrap()
            .contains("--server http://192.168.1.10:18990")
    );
    assert_eq!(
        cli.json(&["huts", "forget", "nowhere"], 5)["error"]["kind"],
        "notFound"
    );
}
