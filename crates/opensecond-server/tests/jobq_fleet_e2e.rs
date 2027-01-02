//! Full-stack end-to-end verification of `jobq` across a real `opensecond-server` and TWO real
//! paired `opensecond-runner` daemons (all in isolated `TempDir`s, never touching any live DB):
//!
//! 1. Fresh `MinimalFreshInstall`: `jobq` disabled -> `GET /api/plugins/jobq/state` returns 404
//!    and zero `plugin_jobq_*` tables exist in SQLite.
//! 2. Live-enable via `PATCH /api/plugins/builtin/jobq { "enabled": true }` (zero restart) ->
//!    `200 OK`, `plugin_jobq_*` tables created, routes & MCP tools active immediately.
//! 3. Two real paired `opensecond-runner` instances (`runner-a` and `runner-b`) dial out and
//!    register capabilities; both start OFF until switched ON.
//! 4. Capability routing & `missing_capability` explainability (`neverCaps` on `runner-b`).
//! 5. Vault secret resolution & streaming Aho-Corasick redaction (`[secret]` in log, never raw).
//! 6. Mid-run runner kill & restart survival on the same boot + `afterJobId` & `sameMachineAs`
//!    chained follower execution.
//! 7. External MCP `tools/list` + `tools/call` (`jobq_machines`, `jobq_submit`, `jobq_status`,
//!    `jobq_log`, `jobq_cancel`) over `/mcp/external`.

#[cfg(test)]
mod jobq_fleet_e2e {
    use std::path::PathBuf;
    use std::time::Duration;

    use opensecond_core::DeviceDetails;
    use opensecond_db::{Database, DatabaseUrl};
    use opensecond_runner::config::Config;
    use opensecond_runner::runner::{Options, Runner};
    use opensecond_server::app::{AppState, Dependencies};
    use opensecond_server::config::AuthMode;
    use opensecond_server::plugins::{PluginDefaultPolicy, builtin_plugins};
    use opensecond_server::services::pairing::CodeMaker;
    use serde_json::{Value, json};
    use tempfile::TempDir;

    struct PairedRunner {
        dir: TempDir,
        home: PathBuf,
        work: PathBuf,
        runner: Option<Runner>,
    }

    impl PairedRunner {
        async fn start_paired(server: &str, code: &str, name: &str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path().join("home");
            let work = dir.path().join("work");
            std::fs::create_dir_all(&home).unwrap();
            std::fs::create_dir_all(&work).unwrap();
            std::fs::write(
                home.join("config.json"),
                json!({
                    "name": name,
                    "server": server,
                    "port": 0,
                    "listen": ["127.0.0.1"],
                    "machineEvery": 1000,
                    "worktreesDir": dir.path().join("worktrees"),
                })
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
            let config = Config::load(&env, name).unwrap();
            let ask = opensecond_runner::pair::PairAsk {
                server: server.to_owned(),
                code: code.to_owned(),
                name: Some(name.to_owned()),
                place: Some(name.to_owned()),
                advertise: None,
            };
            opensecond_runner::pair::pair(
                &config,
                &ask,
                &opensecond_runner::client::client().unwrap(),
            )
            .await
            .unwrap();

            let config = Config::load(&env, name).unwrap();
            let options = Options {
                no_probe: false,
                no_samples: false,
                tmp: Some(dir.path().join("tmp")),
                ..Options::default()
            };
            let runner = Box::pin(Runner::start(config, options)).await.unwrap();
            Self {
                dir,
                home,
                work,
                runner: Some(runner),
            }
        }

        async fn restart(&mut self, name: &str) {
            if let Some(old) = self.runner.take() {
                old.close().await;
            }
            let h = self.home.display().to_string();
            let user = self.dir.path().display().to_string();
            let env = move |k: &str| match k {
                "OPENSECOND_RUNNER_HOME" => Some(h.clone()),
                "HOME" => Some(user.clone()),
                _ => None,
            };
            let config = Config::load(&env, name).unwrap();
            let options = Options {
                no_probe: false,
                no_samples: false,
                tmp: Some(self.dir.path().join("tmp")),
                ..Options::default()
            };
            let runner = Box::pin(Runner::start(config, options)).await.unwrap();
            self.runner = Some(runner);
        }

        async fn close(mut self) {
            if let Some(r) = self.runner.take() {
                r.close().await;
            }
        }
    }

    async fn wait_job_state(
        http: &reqwest::Client,
        base: &str,
        bearer: &str,
        job_id: &str,
        want: &[&str],
        timeout: Duration,
    ) -> Value {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let resp = http
                .get(format!("{base}/api/plugins/jobq/jobs/{job_id}"))
                .header("authorization", bearer)
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 200);
            let body: Value = resp.json().await.unwrap();
            let st = body["state"].as_str().unwrap_or("");
            if want.contains(&st) {
                return body;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for job {job_id} to reach {want:?}; last body={body}"
            );
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[expect(
        clippy::too_many_lines,
        reason = "full multi-runner end-to-end verification scenario"
    )]
    async fn real_two_runner_live_toggle_masking_restart_survival_and_mcp_e2e() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("opensecond.db");
        let url = DatabaseUrl::from_path(&db_path).unwrap();
        let db = Database::connect(&url).await.unwrap();

        let deps = Dependencies {
            secrets_dir: dir.path().join("secrets"),
            home: Some(dir.path().join("home")),
            plugins: builtin_plugins(),
            plugin_default_policy: PluginDefaultPolicy::MinimalFreshInstall,
            ..Dependencies::default()
        };

        let state = AppState::new(&db, deps, AuthMode::Enforce);
        state.plugins().boot().await.unwrap();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let router = opensecond_server::app::router(state.clone(), Duration::from_secs(30));
        tokio::spawn(async move { axum::serve(listener, router).await });

        let session = state
            .auth()
            .open_session(&DeviceDetails::new(
                Some("jobq-e2e"),
                Some("Test"),
                Some("jobq-e2e-1"),
            ))
            .await
            .unwrap();
        let bearer = format!("Bearer {}", session.tokens.access.as_str());
        let http = opensecond_runner::client::client().unwrap();

        // 1. Empty Core: `jobq` starts disabled under MinimalFreshInstall -> 404 & 0 tables.
        let r_off = http
            .get(format!("{base}/api/plugins/jobq/state"))
            .header("authorization", &bearer)
            .send()
            .await
            .unwrap();
        assert_eq!(r_off.status(), 404, "jobq must return 404 when disabled");

        let store = db.plugin_store("jobq").unwrap();
        assert!(
            store
                .query("SELECT id FROM plugin_jobq_jobs LIMIT 1", Vec::new())
                .await
                .is_err(),
            "plugin_jobq_jobs table must NOT exist when jobq is disabled"
        );

        // 2. Live-enable `jobq` with zero server restart!
        let r_on = http
            .patch(format!("{base}/api/plugins/builtin/jobq"))
            .header("authorization", &bearer)
            .json(&json!({ "enabled": true }))
            .send()
            .await
            .unwrap();
        let on_status = r_on.status();
        let on_body = r_on.text().await.unwrap();
        assert_eq!(on_status, 200, "live-enable jobq must succeed: {on_body}");

        let r_state = http
            .get(format!("{base}/api/plugins/jobq/state"))
            .header("authorization", &bearer)
            .send()
            .await
            .unwrap();
        assert_eq!(
            r_state.status(),
            200,
            "jobq state must return 200 after live enable"
        );

        assert!(
            store
                .query("SELECT id FROM plugin_jobq_jobs LIMIT 1", Vec::new())
                .await
                .is_ok(),
            "plugin_jobq_jobs table must exist immediately after live enable"
        );

        // 3. Pair & start TWO real `opensecond-runner` instances (`runner-a` and `runner-b`).
        let code_a = state
            .runner_pairing()
            .new_code(CodeMaker::CommandLine)
            .await
            .unwrap()
            .code
            .to_string();
        let code_b = state
            .runner_pairing()
            .new_code(CodeMaker::CommandLine)
            .await
            .unwrap()
            .code
            .to_string();

        let mut runner_a = PairedRunner::start_paired(&base, &code_a, "runner-a").await;
        let runner_b = PairedRunner::start_paired(&base, &code_b, "runner-b").await;

        // Wait until both runners are online and reporting capabilities in `GET /api/plugins/jobq/state`.
        let test_cap: String;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        loop {
            let st: Value = http
                .get(format!("{base}/api/plugins/jobq/state?fresh=true"))
                .header("authorization", &bearer)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            let machines = st["machines"].as_array().cloned().unwrap_or_default();
            let a = machines.iter().find(|m| m["machine"] == "runner-a");
            let b = machines.iter().find(|m| m["machine"] == "runner-b");
            if let (Some(ma), Some(mb)) = (a, b)
                && ma["online"].as_bool() == Some(true)
                && mb["online"].as_bool() == Some(true)
            {
                assert_eq!(ma["enabled"], false, "newly discovered machine starts OFF");
                assert_eq!(mb["enabled"], false, "newly discovered machine starts OFF");
                if let Some(caps) = ma["capabilities"].as_array()
                    && let Some(first_ok) = caps
                        .iter()
                        .filter_map(Value::as_str)
                        .find(|n| !n.starts_with("os:") && !n.starts_with("arch:"))
                {
                    test_cap = first_ok.to_owned();
                    break;
                }
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "runners did not come online with capabilities; state={st}"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }

        // Switch both machines ON; deny `test_cap` on `runner-b` via `neverCaps`!
        let patch_first = http
            .patch(format!("{base}/api/plugins/jobq/machines/runner-a"))
            .header("authorization", &bearer)
            .json(&json!({ "enabled": true, "coreBudget": 4, "loadMax": 128.0 }))
            .send()
            .await
            .unwrap();
        assert_eq!(patch_first.status(), 200);
        let patch_second = http
            .patch(format!("{base}/api/plugins/jobq/machines/runner-b"))
            .header("authorization", &bearer)
            .json(&json!({
                "enabled": true,
                "coreBudget": 2,
                "loadMax": 128.0,
                "neverCaps": [test_cap],
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(patch_second.status(), 200);

        // 4. Capability routing: job needing `test_cap` runs on `runner-a` and NOT `runner-b`.
        let job1: Value = http
            .post(format!("{base}/api/plugins/jobq/jobs"))
            .header("authorization", &bearer)
            .json(&json!({
                "lane": "ci",
                "mode": "workspace",
                "workspacePath": runner_a.work.display().to_string(),
                "command": "echo CAP_ROUTED_OK",
                "needs": [test_cap],
                "cores": 1,
                "minutes": 1,
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let job1_id = job1["id"].as_str().unwrap().to_owned();
        let done1 = wait_job_state(
            &http,
            &base,
            &bearer,
            &job1_id,
            &["done"],
            Duration::from_secs(20),
        )
        .await;
        assert_eq!(done1["machine"], "runner-a");
        assert_eq!(done1["exitCode"], 0);

        // Verify `missing_capability` diagnostic when requesting an absent capability (`xcode-impossible`).
        let job_unrunnable: Value = http
            .post(format!("{base}/api/plugins/jobq/jobs"))
            .header("authorization", &bearer)
            .json(&json!({
                "lane": "ci",
                "mode": "workspace",
                "workspacePath": runner_a.work.display().to_string(),
                "command": "echo never",
                "needs": ["nonexistent-cap-xyz"],
                "cores": 1,
                "minutes": 1,
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let blockers = job_unrunnable["whyNotElsewhere"].as_array().unwrap();
        assert!(
            blockers.iter().any(|b| b["code"] == "missing_capability"),
            "expected missing_capability blocker, got {blockers:?}"
        );
        let unrunnable_id = job_unrunnable["id"].as_str().unwrap();
        http.post(format!(
            "{base}/api/plugins/jobq/jobs/{unrunnable_id}/cancel"
        ))
        .header("authorization", &bearer)
        .send()
        .await
        .unwrap();

        // 5. Vault secret injection & streaming Aho-Corasick log redaction (`[secret]`).
        let secret_val = "JOBQ_E2E_VAULT_SECRET_TOKEN_429911";
        opensecond_plugin_sdk::secrets::Secrets::new(dir.path().join("secrets"))
            .write("e2e-secret", secret_val)
            .await
            .unwrap();
        let job_sec: Value = http
            .post(format!("{base}/api/plugins/jobq/jobs"))
            .header("authorization", &bearer)
            .json(&json!({
                "lane": "sec",
                "mode": "workspace",
                "workspacePath": runner_a.work.display().to_string(),
                "command": "printf 'before %s after\\n' \"$E2E_SECRET\"",
                "needs": ["vault:e2e-secret"],
                "secretRefs": ["vault:e2e-secret"],
                "cores": 1,
                "minutes": 1,
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let job_sec_id = job_sec["id"].as_str().unwrap().to_owned();
        let done_sec = wait_job_state(
            &http,
            &base,
            &bearer,
            &job_sec_id,
            &["done"],
            Duration::from_secs(20),
        )
        .await;
        assert_eq!(done_sec["exitCode"], 0);
        let sec_log = http
            .get(format!("{base}/api/plugins/jobq/jobs/{job_sec_id}/log"))
            .header("authorization", &bearer)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(
            sec_log.contains("before [secret] after"),
            "masked secret must appear as [secret], got: {sec_log:?}"
        );
        assert!(
            !sec_log.contains(secret_val),
            "raw secret must NEVER appear in log!"
        );

        // 6. Mid-run runner restart survival + `afterJobId` & `sameMachineAs` follower chain!
        let job_surv: Value = http
            .post(format!("{base}/api/plugins/jobq/jobs"))
            .header("authorization", &bearer)
            .json(&json!({
                "lane": "chain",
                "mode": "workspace",
                "workspacePath": runner_a.work.display().to_string(),
                "command": "sleep 3 && echo SURVIVED_RUNNER_RESTART_OK",
                "pinMachine": "runner-a",
                "cores": 1,
                "minutes": 1,
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let job_surv_id = job_surv["id"].as_str().unwrap().to_owned();

        let job_follow: Value = http
            .post(format!("{base}/api/plugins/jobq/jobs"))
            .header("authorization", &bearer)
            .json(&json!({
                "lane": "chain",
                "mode": "workspace",
                "workspacePath": runner_a.work.display().to_string(),
                "command": "echo CHAINED_FOLLOWER_OK",
                "afterJobId": job_surv_id,
                "sameMachineAs": job_surv_id,
                "cores": 1,
                "minutes": 1,
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let job_follow_id = job_follow["id"].as_str().unwrap().to_owned();

        wait_job_state(
            &http,
            &base,
            &bearer,
            &job_surv_id,
            &["running"],
            Duration::from_secs(15),
        )
        .await;
        // Restart `runner-a` right in the middle of the 3-second batch job!
        runner_a.restart("runner-a").await;

        let done_surv = wait_job_state(
            &http,
            &base,
            &bearer,
            &job_surv_id,
            &["done"],
            Duration::from_secs(25),
        )
        .await;
        assert_eq!(done_surv["exitCode"], 0);
        let surv_log = http
            .get(format!("{base}/api/plugins/jobq/jobs/{job_surv_id}/log"))
            .header("authorization", &bearer)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(
            surv_log.contains("SURVIVED_RUNNER_RESTART_OK"),
            "restart-surviving log must contain marker, got: {surv_log:?}"
        );

        let done_follow = wait_job_state(
            &http,
            &base,
            &bearer,
            &job_follow_id,
            &["done"],
            Duration::from_secs(20),
        )
        .await;
        assert_eq!(done_follow["machine"], "runner-a");
        assert_eq!(done_follow["exitCode"], 0);
        let follow_log = http
            .get(format!("{base}/api/plugins/jobq/jobs/{job_follow_id}/log"))
            .header("authorization", &bearer)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(follow_log.contains("CHAINED_FOLLOWER_OK"));

        // 7. External MCP verification via `/mcp/external` (`initialize`, `tools/list`, `tools/call`).
        let grant_resp_raw = http
            .post(format!("{base}/api/connections/inbound"))
            .header("authorization", &bearer)
            .json(&json!({
                "name": "jobq-e2e-mcp",
                "spaces": [1],
                "scopes": ["mcp:read", "mcp:tools"]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(grant_resp_raw.status(), reqwest::StatusCode::CREATED);
        let grant_resp: Value = grant_resp_raw.json().await.unwrap();
        let mcp_token = grant_resp["token"].as_str().unwrap().to_owned();
        let mcp_bearer = format!("Bearer {mcp_token}");

        let init_res: Value = http
            .post(format!("{base}/mcp/external"))
            .header("authorization", &mcp_bearer)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": "2025-06-18" }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(init_res["result"]["protocolVersion"], "2025-06-18");

        let list_res: Value = http
            .post(format!("{base}/mcp/external"))
            .header("authorization", &mcp_bearer)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/list",
                "params": {}
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let tool_names: Vec<&str> = list_res["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        for expected in [
            "jobq_submit",
            "jobq_status",
            "jobq_log",
            "jobq_cancel",
            "jobq_wait",
            "jobq_machines",
            "jobq_lanes",
        ] {
            assert!(
                tool_names.contains(&expected),
                "missing MCP tool {expected}; got {tool_names:?}"
            );
        }

        let machines_call: Value = http
            .post(format!("{base}/mcp/external"))
            .header("authorization", &mcp_bearer)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": { "name": "jobq_machines", "arguments": {} }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_ne!(
            machines_call["result"]["isError"], true,
            "{machines_call:?}"
        );
        let text = machines_call["result"]["content"][0]["text"]
            .as_str()
            .unwrap();
        assert!(text.contains("runner-a") && text.contains("runner-b"));

        // Submit + wait + log round-trip via MCP tools/call
        let submit_call: Value = http
            .post(format!("{base}/mcp/external"))
            .header("authorization", &mcp_bearer)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "jobq_submit",
                    "arguments": {
                        "command": "echo MCP_TOOL_ROUNDTRIP_OK",
                        "cores": 1,
                        "minutes": 2
                    }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_ne!(submit_call["result"]["isError"], true, "{submit_call:?}");
        let submit_text = submit_call["result"]["content"][0]["text"]
            .as_str()
            .unwrap();
        let submit_json: Value = serde_json::from_str(submit_text).unwrap();
        let mcp_job_id = submit_json["id"].as_str().unwrap().to_owned();

        let wait_call: Value = http
            .post(format!("{base}/mcp/external"))
            .header("authorization", &mcp_bearer)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "jobq_wait",
                    "arguments": { "jobId": mcp_job_id, "timeoutSeconds": 20 }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_ne!(wait_call["result"]["isError"], true, "{wait_call:?}");

        let log_call: Value = http
            .post(format!("{base}/mcp/external"))
            .header("authorization", &mcp_bearer)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {
                    "name": "jobq_log",
                    "arguments": { "jobId": mcp_job_id }
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_ne!(log_call["result"]["isError"], true, "{log_call:?}");
        let log_text = log_call["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            log_text.contains("MCP_TOOL_ROUNDTRIP_OK"),
            "expected MCP_TOOL_ROUNDTRIP_OK in log, got: {log_text:?}"
        );

        // Read-only grant (`mcp:read` only) sees read tools but not `jobq_submit`/`jobq_cancel`.
        let ro_grant: Value = http
            .post(format!("{base}/api/connections/inbound"))
            .header("authorization", &bearer)
            .json(&json!({
                "name": "jobq-e2e-mcp-ro",
                "spaces": [1],
                "scopes": ["mcp:read"]
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let ro_bearer = format!("Bearer {}", ro_grant["token"].as_str().unwrap());
        let ro_list: Value = http
            .post(format!("{base}/mcp/external"))
            .header("authorization", &ro_bearer)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/list",
                "params": {}
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let ro_names: Vec<&str> = ro_list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert!(ro_names.contains(&"jobq_machines"));
        assert!(!ro_names.contains(&"jobq_submit"));
        assert!(!ro_names.contains(&"jobq_cancel"));

        // 8. Exclusive drain + short filler verification on runner-a.
        let excl_holder: Value = http
            .post(format!("{base}/api/plugins/jobq/jobs"))
            .header("authorization", &bearer)
            .json(&json!({
                "command": "sleep 2 && echo HOLDER_DONE",
                "cores": 1,
                "minutes": 3,
                "pinMachine": "runner-a",
                "workspacePath": runner_a.work.display().to_string(),
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let holder_id = excl_holder["id"].as_str().unwrap().to_owned();
        wait_job_state(
            &http,
            &base,
            &bearer,
            &holder_id,
            &["running"],
            Duration::from_secs(10),
        )
        .await;

        let excl_job: Value = http
            .post(format!("{base}/api/plugins/jobq/jobs"))
            .header("authorization", &bearer)
            .json(&json!({
                "command": "echo EXCLUSIVE_RAN_OK",
                "cores": 2,
                "minutes": 2,
                "maxMinutes": 5,
                "exclusive": true,
                "pinMachine": "runner-a",
                "workspacePath": runner_a.work.display().to_string(),
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let excl_id = excl_job["id"].as_str().unwrap().to_owned();

        let filler_job: Value = http
            .post(format!("{base}/api/plugins/jobq/jobs"))
            .header("authorization", &bearer)
            .json(&json!({
                "command": "echo FILLER_RAN_OK",
                "cores": 1,
                "minutes": 1,
                "pinMachine": "runner-a",
                "workspacePath": runner_a.work.display().to_string(),
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let filler_id = filler_job["id"].as_str().unwrap().to_owned();

        let done_filler = wait_job_state(
            &http,
            &base,
            &bearer,
            &filler_id,
            &["done"],
            Duration::from_secs(20),
        )
        .await;
        assert_eq!(done_filler["exitCode"], 0);
        let done_holder = wait_job_state(
            &http,
            &base,
            &bearer,
            &holder_id,
            &["done"],
            Duration::from_secs(20),
        )
        .await;
        assert_eq!(done_holder["exitCode"], 0);

        // Give the coordinator a tick to dispatch `excl_job` (or explain `load_high` if this CI host
        // currently has real OS load1 > 1.5, per the exclusive idle guard).
        tokio::time::sleep(Duration::from_secs(2)).await;
        let excl_state: Value = http
            .get(format!("{base}/api/plugins/jobq/jobs/{excl_id}"))
            .header("authorization", &bearer)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(excl_state["exclusive"], true);
        assert_eq!(excl_state["coresReserved"], 4);
        assert_eq!(excl_state["coresSource"], "exclusive");
        if excl_state["state"] == "done" {
            assert_eq!(excl_state["exitCode"], 0);
            assert_eq!(excl_state["machine"], "runner-a");
        } else if excl_state["state"] == "running" {
            let done_excl = wait_job_state(
                &http,
                &base,
                &bearer,
                &excl_id,
                &["done"],
                Duration::from_secs(20),
            )
            .await;
            assert_eq!(done_excl["exitCode"], 0);
            assert_eq!(done_excl["machine"], "runner-a");
        } else {
            // Busy test host (real OS load1 > 1.5): verify the exclusive idle guard explained why.
            let blockers = excl_state["whyNotElsewhere"].as_array().unwrap();
            assert!(
                blockers.iter().any(|b| b["code"] == "load_high"),
                "expected exclusive job to either run or report load_high on busy host; got {excl_state}"
            );
            http.post(format!("{base}/api/plugins/jobq/jobs/{excl_id}/cancel"))
                .header("authorization", &bearer)
                .send()
                .await
                .unwrap();
        }

        // 9. Live toggle OFF: routes return 404 and `/mcp/external` hides all `jobq_*` tools.
        let r_disable = http
            .patch(format!("{base}/api/plugins/builtin/jobq"))
            .header("authorization", &bearer)
            .json(&json!({ "enabled": false }))
            .send()
            .await
            .unwrap();
        assert_eq!(r_disable.status(), 200);

        let r_after_off = http
            .get(format!("{base}/api/plugins/jobq/state"))
            .header("authorization", &bearer)
            .send()
            .await
            .unwrap();
        assert_eq!(
            r_after_off.status(),
            404,
            "jobq routes must immediately return 404 when toggled OFF"
        );

        let off_list: Value = http
            .post(format!("{base}/mcp/external"))
            .header("authorization", &mcp_bearer)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 8,
                "method": "tools/list",
                "params": {}
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let off_names: Vec<&str> = off_list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert!(
            off_names.iter().all(|name| !name.starts_with("jobq_")),
            "disabled jobq must expose 0 jobq_* MCP tools, got {off_names:?}"
        );

        runner_a.close().await;
        runner_b.close().await;
    }
}
