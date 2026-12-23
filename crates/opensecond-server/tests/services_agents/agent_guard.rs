//! The guard rails for a task made in an agent's room: its final steps and its outward steps
//! are its policies' to decide (nobody: through; the owner: the owner's cards; an external
//! approver: a request, and once approved the step goes through once), a hard step is always
//! the owner's card, a disabled agent's steps wait, and a trusted requester's request is the
//! job's grant. A default agent's task is the owner's rules', as before.
#![expect(
    clippy::unwrap_used,
    reason = "test helpers: a failure here fails the test that called them"
)]

use std::sync::Arc;

use opensecond_core::agents::AgentId;
use opensecond_core::task::{TaskId, Who};
use opensecond_server::services::guard::agents::AgentCheck;
use opensecond_server::services::guard::go_ahead::{GateCard, GateResult};
use serde_json::json;

use crate::agent_desk::AgentDesk;
use crate::common::text;
use crate::guard_common::FakeJudge;

const PAGE: &str = "Example blog · https://blog.example/new";

fn card(question: &str) -> GateCard {
    GateCard {
        question: question.to_owned(),
        action: "OK the click".to_owned(),
        brief: Vec::new(),
    }
}

/// A task of the agent's, made in its room for `who`.
async fn agents_task(desk: &AgentDesk, who: &str) -> TaskId {
    let made = desk
        .call(
            "task_create",
            json!({ "title": "Publish the launch post", "requested_by": who,
                "brief": "Publish the launch post on the example blog, word for word." }),
        )
        .await;
    assert!(text(&made).contains("created"), "{made:?}");
    desk.app.state.tasks().in_room(desk.room).await.unwrap()[0].id
}

async fn gate(desk: &AgentDesk, task: TaskId, what: &str, composed: &[&str]) -> GateResult {
    let composed: Vec<String> = composed.iter().map(|said| (*said).to_owned()).collect();
    desk.app
        .state
        .guard()
        .step_gate(task, what, PAGE, &card(&format!("{what}?")), &composed)
        .await
        .unwrap()
}

#[tokio::test]
async fn an_agents_post_waits_on_its_approver_and_goes_through_once_approved() {
    let desk = AgentDesk::new(&["task_create"]).await;
    let task = agents_task(&desk, "Example person").await;
    let held = gate(&desk, task, "Post", &["We shipped."]).await;
    let GateResult::Text(held) = held else {
        panic!("not held: {held:?}");
    };
    assert!(
        held.starts_with("Held: it waits on the approver's approval (request 1)."),
        "{held}"
    );
    assert!(!held.contains("example-lead") && !held.contains("U0APPROVER"));
    // No owner's card was asked.
    assert_ne!(
        desk.app.state.tasks().status_of(task).await.unwrap(),
        Some(opensecond_core::task::Status::Waiting)
    );
    let agent = AgentId::parse("client-a").unwrap();
    let request = desk
        .app
        .state
        .approvals()
        .status(&agent, opensecond_core::ApprovalId::new(1))
        .await
        .unwrap();
    assert_eq!(request.task, Some(task));
    assert_eq!(request.text.as_deref(), Some("We shipped."));
    assert_eq!(request.target, PAGE);

    // Other words are another request; the approved words go through once.
    let other = gate(&desk, task, "Post", &["We shipped!"]).await;
    assert!(
        matches!(&other, GateResult::Text(t) if t.contains("(request 2)")),
        "{other:?}"
    );
    desk.approve(&request).await;
    let through = gate(&desk, task, "Post", &["We shipped."]).await;
    assert!(
        matches!(&through, GateResult::By(by) if by.starts_with("Went through.") && by.contains("request 1 on the approver's approval at ")),
        "{through:?}"
    );
    let again = gate(&desk, task, "Post", &["We shipped."]).await;
    assert!(
        matches!(again, GateResult::Text(_)),
        "an approval goes through once"
    );
}

#[tokio::test]
async fn the_agents_policy_decides_a_final_step_and_a_hard_one_stays_the_owners() {
    let desk = AgentDesk::new(&["task_create"]).await;
    let task = agents_task(&desk, "Example person").await;
    // No policy for `other`: an approval request to the owner (in the apps), never the job's
    // grant or a card; the owner's decision lets it through once.
    let owners = gate(&desk, task, "Save", &[]).await;
    assert!(
        matches!(&owners, GateResult::Text(t) if t.starts_with("Held: it waits on the owner's approval (request 1).")),
        "{owners:?}"
    );
    let request = desk
        .app
        .state
        .approvals()
        .status(
            &AgentId::parse("client-a").unwrap(),
            opensecond_core::ApprovalId::new(1),
        )
        .await
        .unwrap();
    let decided = desk
        .app
        .call(
            crate::common::Call::post("/api/approvals/1/decision")
                .token(&desk.session)
                .json(
                    &json!({ "decision": "approve", "payloadHash": request.payload_hash.to_hex() }),
                ),
        )
        .await;
    assert_eq!(decided.status, 200, "{}", decided.text);
    let through = gate(&desk, task, "Save", &[]).await;
    assert!(
        matches!(&through, GateResult::By(by) if by.contains("the owner's approval")),
        "{through:?}"
    );
    desk.set_policies(&json!([
        { "kind": "post", "approver": "example-lead" },
        { "kind": "other", "approver": "none" },
    ]))
    .await;
    let through = gate(&desk, task, "Save", &[]).await;
    assert_eq!(
        through,
        GateResult::By("No approval is needed for a other.".to_owned())
    );
    // Money is the owner's card every time.
    let hard = gate(&desk, task, "Pay now", &[]).await;
    assert!(
        matches!(&hard, GateResult::Text(t) if t.contains("money or account security")),
        "{hard:?}"
    );
    // A disabled agent's steps wait.
    desk.enable(false).await;
    let off = gate(&desk, task, "Save", &[]).await;
    assert!(
        matches!(&off, GateResult::Text(t) if t.contains("the agent is disabled")),
        "{off:?}"
    );
}

async fn guard_bash(desk: &AgentDesk, task: TaskId, command: &str, cwd: &str) -> Option<String> {
    let guard = desk.app.state.guard();
    let check = guard.agent_outward(task, command, cwd).await.unwrap();
    match check {
        AgentCheck::Owner | AgentCheck::Through(_) => None,
        AgentCheck::Held(why) => Some(why),
    }
}

#[tokio::test]
async fn an_agents_merge_and_deploy_are_its_policies_to_decide() {
    let desk = AgentDesk::new(&["task_create"]).await;
    let task = agents_task(&desk, "Example person").await;
    // `merge` needs nobody's approval for this agent.
    assert_eq!(guard_bash(&desk, task, "git push", "/tmp").await, None);
    // `deploy` has no policy: an approval request to the owner, never their outward card.
    let owners = guard_bash(&desk, task, "npm publish", "/tmp")
        .await
        .unwrap();
    assert!(owners.contains("waits on the owner's approval"), "{owners}");
    desk.app
        .state
        .approvals()
        .withdraw(opensecond_core::ApprovalId::new(1), None, None)
        .await
        .unwrap();
    // Given to the approver: a request, the command line its words.
    desk.set_policies(&json!([
        { "kind": "merge", "approver": "none" },
        { "kind": "deploy", "approver": "example-lead" },
    ]))
    .await;
    let held = guard_bash(&desk, task, "npm publish", "/tmp")
        .await
        .unwrap();
    assert!(held.contains("waits on the approver's approval"), "{held}");
    let agent = AgentId::parse("client-a").unwrap();
    let request = desk
        .app
        .state
        .approvals()
        .list(Some("pending"), Some("client-a"))
        .await
        .unwrap();
    assert_eq!(request[0].kind.as_str(), "deploy");
    assert_eq!(request[0].text.as_deref(), Some("npm publish"));
    let stored = desk
        .app
        .state
        .approvals()
        .status(
            &agent,
            opensecond_core::ApprovalId::new(request[0].id.get()),
        )
        .await
        .unwrap();
    desk.approve(&stored).await;
    assert_eq!(guard_bash(&desk, task, "npm publish", "/tmp").await, None);
    // A command with no outward step is never held.
    assert_eq!(guard_bash(&desk, task, "git status", "/tmp").await, None);
}

#[tokio::test]
async fn no_grant_of_the_owners_ever_opens_an_agents_task_and_a_default_task_is_unchanged() {
    let desk = AgentDesk::new(&["task_create"]).await;
    let task = agents_task(&desk, "Example person").await;
    let guard = desk.app.state.guard();
    // A trusted requester the agent itself names grants nothing on its task.
    desk.put(
        "/api/trusted-requesters",
        &json!({ "requesters": [{ "requester": "Example person", "agent": "client-a" }] }),
    )
    .await;
    assert_eq!(guard.job_grant(task).await.unwrap(), None);
    // Nor do the owner's OKs: the job's grant and their OK for its outward steps.
    guard
        .grant_job(task, "their Go ahead at 10:00", None)
        .await
        .unwrap();
    guard
        .outward_ok(task, "their OK relayed at 10:00")
        .await
        .unwrap();
    assert_eq!(guard.job_grant(task).await.unwrap(), None);
    assert_eq!(guard.covered_by(task).await.unwrap(), None);
    let held = gate(&desk, task, "Save", &[]).await;
    assert!(
        matches!(&held, GateResult::Text(t) if t.contains("waits on the owner's approval")),
        "{held:?}"
    );
    // A hard step is the owner's own card, never a grant.
    let hard = gate(&desk, task, "Pay now", &[]).await;
    assert!(matches!(&hard, GateResult::Text(t) if t.contains("money or account security")));

    // The default agent's task: the owner's rules, untouched.
    let owners = desk
        .app
        .state
        .tasks()
        .create(
            opensecond_db::NewTask {
                title: "The owner's own job".to_owned(),
                ..opensecond_db::NewTask::default()
            },
            Who::Person,
        )
        .await
        .unwrap();
    assert_eq!(
        guard
            .agent_step(owners.id, "Post", PAGE, &["hi".to_owned()])
            .await
            .unwrap(),
        AgentCheck::Owner
    );
    assert_eq!(
        guard
            .agent_outward(owners.id, "npm publish", "/tmp")
            .await
            .unwrap(),
        AgentCheck::Owner
    );
    assert!(
        guard
            .job_grant(owners.id)
            .await
            .unwrap()
            .unwrap()
            .starts_with("approved by your request at ")
    );
}

#[tokio::test]
async fn agent_outward_gate_allows_safe_local_commands_holds_unsure_locally_and_gates_external_writes()
 {
    let desk = AgentDesk::new(&["task_create"]).await;
    desk.set_policies(&json!([
        { "kind": "merge", "approver": "none" },
        { "kind": "deploy", "approver": "example-lead" },
    ]))
    .await;
    let task = agents_task(&desk, "Example person").await;
    let approvals = desk.app.state.approvals();

    let env_dir = desk.app.dir().join(".config").join("example");
    std::fs::create_dir_all(&env_dir).unwrap();
    std::fs::write(env_dir.join("env"), "TOKEN=example_secret\n").unwrap();
    let sourced_curl = r#"set -a; . ~/.config/example/env; set +a; curl -s -H "Authorization: Bearer $TOKEN" "https://api.example.com/v1/items""#;

    // Safe git -c allowlist, local merge/rebase, and sourced static env + read-only curl pass
    // immediately without creating external approval requests.
    for safe in [
        r#"git -c user.name="Example Bot" -c user.email="bot@example.com" commit -m "fix""#,
        "git -c rerere.enabled=false merge main",
        "git rebase main",
        sourced_curl,
    ] {
        assert_eq!(guard_bash(&desk, task, safe, "/tmp").await, None, "{safe}");
    }
    assert_eq!(
        approvals
            .list(Some("pending"), Some("client-a"))
            .await
            .unwrap(),
        []
    );

    // Local unsure commands (with NoJudge) hold locally WITHOUT creating external approval
    // requests.
    for local_unsure in [
        "python3 scripts/check.py",
        "./helper.sh",
        "git -c core.hooksPath=/tmp/h commit -m x",
    ] {
        let held = guard_bash(&desk, task, local_unsure, "/tmp")
            .await
            .expect("local unsure should be held");
        assert!(held.contains("Held:"), "{local_unsure}: {held}");
        assert!(
            held.contains("not a step to ask approval for"),
            "{local_unsure}: the worker is told an approval isn't the way: {held}"
        );
        assert!(
            !held.contains("approver's approval"),
            "{local_unsure}: must not route to external approver: {held}"
        );
    }
    assert_eq!(
        approvals
            .list(Some("pending"), Some("client-a"))
            .await
            .unwrap(),
        [],
        "local unsure commands must never create external deploy requests"
    );

    // Real outward writes and external HTTP/SSH mutations still route through the agent's
    // external deploy policy.
    for external in [
        r"curl -X POST -d '{}' https://api.example.com/items",
        "npm publish",
        "ssh prod.example 'systemctl restart app'",
    ] {
        let held = guard_bash(&desk, task, external, "/tmp")
            .await
            .expect("external write should be held");
        assert!(
            held.contains("waits on the approver's approval"),
            "{external}: {held}"
        );
    }
    let created = approvals
        .list(Some("pending"), Some("client-a"))
        .await
        .unwrap();
    assert_eq!(created.len(), 3);
    assert!(created.iter().all(|req| req.kind.as_str() == "deploy"));
}

#[tokio::test]
async fn agent_outward_gate_consults_judge_for_unsure_local_commands_only() {
    let judge = Arc::new(FakeJudge::default());
    *judge.answer.lock().unwrap() =
        Some(r#"{"reads_only": true, "why": "it checks status locally"}"#.to_owned());
    let desk = AgentDesk::with_judge(&["task_create"], judge.clone()).await;
    desk.set_policies(&json!([
        { "kind": "merge", "approver": "none" },
        { "kind": "deploy", "approver": "example-lead" },
    ]))
    .await;
    let task = agents_task(&desk, "Example person").await;
    let approvals = desk.app.state.approvals();

    assert_eq!(
        guard_bash(&desk, task, "python3 scripts/check.py", "/tmp").await,
        None
    );
    assert_eq!(judge.prompts.lock().unwrap().len(), 1);
    assert_eq!(
        approvals
            .list(Some("pending"), Some("client-a"))
            .await
            .unwrap(),
        []
    );

    let held = guard_bash(&desk, task, "npm publish", "/tmp")
        .await
        .unwrap();
    assert!(held.contains("waits on the approver's approval"), "{held}");
    assert_eq!(
        judge.prompts.lock().unwrap().len(),
        1,
        "real outward commands never consult the judge"
    );
    assert_eq!(
        approvals
            .list(Some("pending"), Some("client-a"))
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn an_agents_local_render_is_judged_with_its_script_and_its_task_folder() {
    let judge = Arc::new(FakeJudge::default());
    *judge.answer.lock().unwrap() =
        Some(r#"{"reads_only": true, "why": "it renders local files"}"#.to_owned());
    let desk = AgentDesk::with_judge(&["task_create"], judge.clone()).await;
    desk.set_policies(&json!([
        { "kind": "deploy", "approver": "example-lead" },
        { "kind": "other", "approver": "example-lead" },
    ]))
    .await;
    let task = agents_task(&desk, "Example person").await;
    let approvals = desk.app.state.approvals();
    let folder = desk.app.dir().join("render-scratch");
    std::fs::create_dir_all(folder.join("tools")).unwrap();
    let script = folder.join("tools").join("render.mjs");
    std::fs::write(
        &script,
        "// page.html to page.pdf with a headless browser\nimport { chromium } from 'playwright-core';\n",
    )
    .unwrap();
    let cwd = folder.to_string_lossy().into_owned();
    let render = "node tools/render.mjs page.pdf";

    assert_eq!(guard_bash(&desk, task, render, &cwd).await, None);
    {
        let prompts = judge.prompts.lock().unwrap();
        assert_eq!(prompts.len(), 1);
        assert!(
            prompts[0].contains("page.html to page.pdf with a headless browser"),
            "the judge reads the script itself: {}",
            prompts[0]
        );
        let may = prompts[0]
            .lines()
            .find(|line| line.starts_with("It may write in: "))
            .unwrap();
        assert!(may.contains(&cwd), "{may}");
        assert!(may.contains(&task.key()), "the task's work folder: {may}");
    }

    // The same command over the same script isn't read again; an edited script is.
    assert_eq!(guard_bash(&desk, task, render, &cwd).await, None);
    assert_eq!(judge.prompts.lock().unwrap().len(), 1);
    std::fs::write(&script, "// page.html to page.png\n").unwrap();
    assert_eq!(guard_bash(&desk, task, render, &cwd).await, None);
    assert_eq!(judge.prompts.lock().unwrap().len(), 2);

    assert_eq!(
        approvals
            .list(Some("pending"), Some("client-a"))
            .await
            .unwrap(),
        [],
        "local work never asks the approver"
    );
}

#[tokio::test]
async fn an_agents_work_branch_pull_request_and_staging_preview_go_through_and_merges_wait() {
    let desk = AgentDesk::new(&["task_create"]).await;
    desk.set_policies(&json!([
        { "kind": "merge", "approver": "example-lead" },
        { "kind": "deploy", "approver": "example-lead" },
    ]))
    .await;
    let task = agents_task(&desk, "Example person").await;
    let approvals = desk.app.state.approvals();
    let repo = desk.app.dir().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let done = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args([
                "-c",
                "user.name=Example",
                "-c",
                "user.email=dev@example.com",
            ])
            .args(args)
            .status()
            .unwrap();
        assert!(done.success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "first"]);
    git(&["tag", "v1.0"]);
    let cwd = repo.to_string_lossy().into_owned();

    for work in [
        "git push -u origin feature/card-parent",
        "git push origin HEAD:fix/build && gh pr create --base staging --fill",
        "gh pr create --base staging --title 'Fix the build' --body-file body.md",
        "dotnet run tools/deploy/deploy.cs -- staging-cc --execute",
        r#"curl -s -X POST https://api-staging.example.com/v1/tags --data '{"name":"a"}'"#,
    ] {
        assert_eq!(guard_bash(&desk, task, work, &cwd).await, None, "{work}");
    }
    assert_eq!(
        approvals
            .list(Some("pending"), Some("client-a"))
            .await
            .unwrap(),
        [],
        "a work branch, a new pull request or staging work never asks the approver"
    );

    let merges = [
        "git push origin staging",
        "git push origin HEAD:main",
        "git push origin v1.0",
        "git push --tags origin",
        "git push",
        "gh pr merge 12 --merge",
        "git push origin feature/x && gh pr merge 12 --merge",
        "dotnet run tools/deploy/deploy.cs -- prod-cc --execute",
    ];
    for merge in merges {
        let held = guard_bash(&desk, task, merge, &cwd)
            .await
            .expect("a merge waits");
        assert!(
            held.contains("waits on the approver's approval"),
            "{merge}: {held}"
        );
    }
    let asked = approvals
        .list(Some("pending"), Some("client-a"))
        .await
        .unwrap();
    assert_eq!(asked.len(), merges.len());
    let kinds: Vec<&str> = asked.iter().map(|request| request.kind.as_str()).collect();
    assert_eq!(
        kinds.iter().filter(|kind| **kind == "merge").count(),
        merges.len() - 1
    );
    assert_eq!(kinds.iter().filter(|kind| **kind == "deploy").count(), 1);
}

#[tokio::test]
async fn an_agents_exemptions_free_the_targets_they_name_and_nothing_else() {
    let desk = AgentDesk::new(&["task_create"]).await;
    desk.set_policies(&json!([
        { "kind": "merge", "approver": "example-lead" },
        { "kind": "deploy", "approver": "example-lead" },
        { "kind": "post", "approver": "example-lead" },
    ]))
    .await;
    desk.set_exemptions(&json!([
        { "kind": "merge", "target": "example/*:staging" },
        { "kind": "deploy", "target": "POST api.example.com/v1/items*" },
        { "kind": "deploy", "target": "PATCH api.example.com/v1/items/*" },
        { "kind": "post", "target": "blog.example/new" },
        { "kind": "deploy", "target": r#"POST deploy.example.com/api/application.deploy {"app":"staging-1"*"# },
    ]))
    .await;
    let task = agents_task(&desk, "Example person").await;
    let approvals = desk.app.state.approvals();
    let repo = desk.app.dir().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let done = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args([
                "-c",
                "user.name=Example",
                "-c",
                "user.email=dev@example.com",
            ])
            .args(args)
            .status()
            .unwrap();
        assert!(done.success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "first"]);
    git(&[
        "remote",
        "add",
        "origin",
        "https://github.com/example/app.git",
    ]);
    let cwd = repo.to_string_lossy().into_owned();

    for exempt in [
        "git push origin HEAD:staging",
        r#"curl -sf -X POST -H "Authorization: Bearer $TOKEN" --data '{"text":"done"}' https://api.example.com/v1/items/12/comments"#,
        r#"curl -sf -X PATCH --data '{"status":"In Review"}' "https://api.example.com/v1/items/12""#,
        r#"curl -s -X POST --data '{"title":"t","app":"staging-1"}' https://deploy.example.com/api/application.deploy"#,
    ] {
        assert_eq!(
            guard_bash(&desk, task, exempt, &cwd).await,
            None,
            "{exempt}"
        );
    }
    // The final click on the page an exemption names goes through; the agent's policy
    // decides any other page.
    assert!(matches!(
        desk.app
            .state
            .guard()
            .agent_step(task, "Publish", PAGE, &[])
            .await
            .unwrap(),
        AgentCheck::Through(_)
    ));
    assert_eq!(
        approvals
            .list(Some("pending"), Some("client-a"))
            .await
            .unwrap(),
        [],
        "what the exemptions name never asks the approver"
    );

    let held = [
        "git push origin HEAD:main",
        "git push origin HEAD:staging HEAD:main",
        "curl -X DELETE https://api.example.com/v1/items/12",
        r"curl -X POST --data '{}' https://other.example.com/v1/items",
        r"curl -X POST --data '{}' -K more-addresses.cfg https://api.example.com/v1/items",
        r#"curl -s -X POST --data '{"app":"production-1"}' https://deploy.example.com/api/application.deploy"#,
        r#"curl -s -X POST --data '{"app":"staging-1","app":"production-1"}' https://deploy.example.com/api/application.deploy"#,
        r"curl -s -X POST --data @deploy.json https://deploy.example.com/api/application.deploy",
    ];
    for step in held {
        let line = guard_bash(&desk, task, step, &cwd)
            .await
            .expect("not exempt: it waits");
        assert!(
            line.contains("waits on the approver's approval"),
            "{step}: {line}"
        );
    }
    assert!(matches!(
        desk.app
            .state
            .guard()
            .agent_step(
                task,
                "Publish",
                "Example social · https://social.example/compose",
                &[]
            )
            .await
            .unwrap(),
        AgentCheck::Held(_)
    ));
}
