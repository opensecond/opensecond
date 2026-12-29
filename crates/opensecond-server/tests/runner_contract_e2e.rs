//! The real server and the runner together: the runner pairs with a code and no address of
//! its own, dials out, and the server reaches it over that connection only, through its own
//! routes (a new session, its transcript and live stream) and its regular look.

// Kept under `#[cfg(test)]` (always true for integration tests) so clippy treats helpers as
// test code, where the workspace allows unwrap and panic.
#[cfg(test)]
mod runner_contract_e2e {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;

    use futures_util::StreamExt as _;
    use opensecond_core::DeviceDetails;
    use opensecond_db::{Database, DatabaseUrl};
    use opensecond_runner::config::Config;
    use opensecond_runner::engine::claude::piped;
    use opensecond_runner::engine::{
        Agent, AgentOutput, Engine, EngineError, Launch, SessionStart,
    };
    use opensecond_runner::runner::{Options, Runner};
    use opensecond_server::app::{AppState, Dependencies};
    use opensecond_server::config::AuthMode;
    use opensecond_server::services::pairing::CodeMaker;
    use serde_json::{Value, json};
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
    use tokio::sync::mpsc;

    /// Stand-in agent speaking Claude Code's stream-json for the end-to-end pairing flow.
    #[derive(Debug, Default)]
    struct Scripted;

    impl Engine for Scripted {
        fn start(
            &self,
            launch: &Launch,
        ) -> Result<(Agent, mpsc::UnboundedReceiver<AgentOutput>), EngineError> {
            let (runner_in, agent_in) = tokio::io::duplex(1 << 20);
            let (mut agent_out, runner_out) = tokio::io::duplex(1 << 20);
            let session = match &launch.session {
                SessionStart::New(id) | SessionStart::Resume(id) => id.clone(),
                SessionStart::Fresh => "00000000-0000-4000-8000-000000000000".to_owned(),
            };
            tokio::spawn(async move {
                let mut lines = BufReader::new(agent_in).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let m: Value = serde_json::from_str(&line).unwrap();
                    let mut say = Vec::new();
                    match m["type"].as_str() {
                        Some("control_request") => {
                            let id = m["request_id"].clone();
                            let answer = match m["request"]["subtype"].as_str() {
                                Some("initialize") => {
                                    json!({ "account": { "email": "one@example.com", "subscriptionType": "max" } })
                                }
                                Some("get_usage") => {
                                    json!({ "rate_limits": { "five_hour": { "utilization": 12.0, "resets_at": "2099-01-01T00:00:00Z" } } })
                                }
                                _ => json!({}),
                            };
                            say.push(json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": answer } }));
                        }
                        Some("user") => {
                            say.push(
                                json!({ "type": "system", "subtype": "init", "session_id": session }),
                            );
                            say.extend(answer());
                        }
                        _ => {}
                    }
                    for s in say {
                        let mut b = s.to_string().into_bytes();
                        b.push(b'\n');
                        if agent_out.write_all(&b).await.is_err() {
                            return;
                        }
                    }
                }
            });
            Ok(piped(runner_in, runner_out))
        }
    }

    fn answer() -> Vec<Value> {
        let ev = |e: Value| json!({ "type": "stream_event", "event": e });
        vec![
            ev(json!({ "type": "content_block_start", "content_block": { "type": "thinking" } })),
            ev(
                json!({ "type": "content_block_delta", "delta": { "type": "thinking_delta", "thinking": "Looking at it" } }),
            ),
            json!({ "type": "assistant", "message": { "content": [
                { "type": "thinking", "thinking": "Looking at it." },
                { "type": "tool_use", "id": "call-1", "name": "Bash", "input": { "command": "cargo test" } },
            ] } }),
            json!({ "type": "user", "message": { "content": [ { "type": "tool_result", "tool_use_id": "call-1", "content": "test result: ok" } ] } }),
            ev(json!({ "type": "content_block_start", "content_block": { "type": "text" } })),
            ev(
                json!({ "type": "content_block_delta", "delta": { "type": "text_delta", "text": "All " } }),
            ),
            ev(
                json!({ "type": "content_block_delta", "delta": { "type": "text_delta", "text": "green." } }),
            ),
            ev(json!({ "type": "message_delta", "usage": { "output_tokens": 9 } })),
            json!({ "type": "assistant", "message": { "content": [ { "type": "text", "text": "All green.\nSTATUS: done" } ] } }),
            json!({ "type": "result", "subtype": "success", "is_error": false, "result": "All green.\nSTATUS: done",
                    "usage": { "input_tokens": 10, "output_tokens": 9 }, "total_cost_usd": 0.01 }),
        ]
    }

    /// A real server's address and a pairing code it made.
    struct Pairing {
        server: String,
        code: String,
    }

    struct Hut {
        _dir: tempfile::TempDir,
        work: PathBuf,
        runner: Option<Runner>,
    }

    impl Hut {
        async fn close(mut self) {
            if let Some(r) = self.runner.take() {
                r.close().await;
            }
        }
    }

    /// A runner that pairs with a real server (as `laptop`, with no address of its own) and
    /// reports there.
    async fn hut_with_pairing(pairing: Pairing) -> Hut {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let accounts: Vec<Value> = ["a", "b"]
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let folder = dir.path().join(format!("agent-{id}"));
                std::fs::create_dir_all(&folder).unwrap();
                std::fs::write(folder.join(".credentials.json"), "{}").unwrap();
                json!({ "id": id, "name": format!("Account {id}"), "configDir": folder, "order": i + 1 })
            })
            .collect();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(
            home.join("accounts.json"),
            serde_json::to_string(&accounts).unwrap(),
        )
        .unwrap();
        std::fs::write(
            home.join("config.json"),
            json!({ "name": "build", "server": pairing.server, "port": 0, "listen": ["127.0.0.1"], "machineEvery": 1000,
                    "worktreesDir": dir.path().join("worktrees") })
            .to_string(),
        )
        .unwrap();
        let h = home.display().to_string();
        let user = dir.path().display().to_string();
        let env = move |k: &str| match k {
            "OPENSECOND_RUNNER_HOME" => Some(h.clone()),
            "HOME" => Some(user.clone()),
            _ => None,
        };
        let mut config = Config::load(&env, "build").unwrap();
        let ask = opensecond_runner::pair::PairAsk {
            server: pairing.server,
            code: pairing.code,
            name: Some("laptop".to_owned()),
            place: Some("Laptop".to_owned()),
            advertise: None,
        };
        let paired = opensecond_runner::pair::pair(
            &config,
            &ask,
            &opensecond_runner::client::client().unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(paired.url, None, "no address of its own: it dials out");
        config = Config::load(&env, "build").unwrap();
        let engine = Arc::new(Scripted);
        let options = Options {
            engine: Some(engine),
            credential_files: true,
            no_probe: true,
            no_samples: false,
            tmp: Some(dir.path().join("tmp")),
            ..Options::default()
        };
        let runner = Box::pin(Runner::start(config, options)).await.unwrap();
        Hut {
            _dir: dir,
            work,
            runner: Some(runner),
        }
    }

    /// The real server over a fresh database on a free port: its state, its address and the
    /// folder its database is in.
    async fn server() -> (AppState, String, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        // From the path, so a Windows drive and backslashes make a URL the driver takes.
        let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let state = AppState::new(&db, Dependencies::default(), AuthMode::Enforce);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        let router = opensecond_server::app::router(state.clone(), Duration::from_secs(30));
        tokio::spawn(async move { axum::serve(listener, router).await });
        (state, at, dir)
    }

    #[tokio::test(flavor = "multi_thread")]
    #[expect(
        clippy::too_many_lines,
        reason = "one runner from its pairing to a session read live through the server"
    )]
    async fn a_runner_with_no_address_is_reached_over_its_own_connection() {
        let (state, at, _db) = server().await;
        let code = state
            .runner_pairing()
            .new_code(CodeMaker::CommandLine)
            .await
            .unwrap()
            .code
            .to_string();
        let h = hut_with_pairing(Pairing {
            server: at.clone(),
            code,
        })
        .await;
        for _ in 0..500 {
            if state.runner_links().is_connected("laptop") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(state.runner_links().is_connected("laptop"), "it dialed out");
        assert_eq!(state.runners().api().address("laptop"), None);

        let device = state
            .auth()
            .open_session(&DeviceDetails::new(
                Some("Laptop"),
                Some("Example 1"),
                Some("install-1"),
            ))
            .await
            .unwrap();
        let bearer = format!("Bearer {}", device.tokens.access.as_str());
        let http = opensecond_runner::client::client().unwrap();
        let call = |method: reqwest::Method, path: &str| {
            http.request(method, format!("{at}{path}"))
                .header("authorization", &bearer)
        };

        // Its regular look: health, providers, and pools, over the connection.
        state.runners().tick().await;
        let look = state.runners().looks().remove("laptop").unwrap();
        assert_eq!(look.error, None, "it answered over its connection");
        let providers: Value = call(reqwest::Method::GET, "/api/providers")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(providers.to_string().contains("Account a"), "{providers}");
        let pools = call(reqwest::Method::GET, "/api/pools")
            .send()
            .await
            .unwrap();
        assert_eq!(pools.status(), 200);

        // A new session of the person's own, through the server's route.
        let opened = call(reqwest::Method::POST, "/api/runner/sessions")
            .json(&json!({ "machine": "laptop", "cwd": h.work, "text": "Run the tests", "title": "Tidy" }))
            .send()
            .await
            .unwrap();
        assert_eq!(opened.status(), 200);
        let opened: Value = opened.json().await.unwrap();
        let id = opened["id"].as_str().unwrap().to_owned();

        // Its transcript and its live stream, read through the server.
        let mut transcript = Value::Null;
        for _ in 0..200 {
            transcript = call(
                reqwest::Method::GET,
                &format!("/api/runner/sessions/{id}/transcript"),
            )
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
            if transcript["session"]["status"] == "completed" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(transcript["session"]["status"], "completed", "{transcript}");
        assert_eq!(transcript["session"]["place"], "Laptop");
        assert!(
            transcript.to_string().contains("All green."),
            "{transcript}"
        );
        let live = call(
            reqwest::Method::GET,
            &format!("/api/runner/sessions/{id}/live?after=0"),
        )
        .send()
        .await
        .unwrap();
        assert_eq!(live.status(), 200);
        let mut live = live.bytes_stream();
        let first = tokio::time::timeout(Duration::from_secs(10), live.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(first.starts_with(b"data: {"), "{first:?}");
        let watchers = &h.runner.as_ref().unwrap().sessions.watchers;
        assert!(watchers.has(&id));
        drop(live);
        for _ in 0..200 {
            if !watchers.has(&id) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            !watchers.has(&id),
            "closing the app's stream ends the runner's"
        );
        h.close().await;
    }
}
