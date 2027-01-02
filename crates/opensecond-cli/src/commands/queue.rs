//! `opensecond queue`: thin CLI over the opt-in `jobq` distributed job queue extension
//! (`/api/plugins/jobq/*`).

use std::thread;
use std::time::Duration;

use opensecond_client::Error as ClientError;
use serde_json::{Value, json};

use crate::args::{
    QueueCancelArgs, QueueCommand, QueueLanesArgs, QueueLogArgs, QueueMachinesArgs,
    QueueStatusArgs, QueueSubmitArgs,
};
use crate::exit::{CliError, Exit};
use crate::hut::Hut;
use crate::output::{Out, Tone, columns};

/// Executes `opensecond queue <subcommand>`.
pub(crate) fn run(hut: &dyn Hut, command: &QueueCommand, out: &mut Out) -> Result<Exit, CliError> {
    match command {
        QueueCommand::Submit(args) => submit(hut, args, out),
        QueueCommand::Status(args) => status(hut, args, out),
        QueueCommand::Log(args) => log(hut, args, out),
        QueueCommand::Cancel(args) => cancel(hut, args, out),
        QueueCommand::Machines(args) => machines(hut, args, out),
        QueueCommand::Lanes(args) => lanes(hut, args, out),
    }
}

fn map_err(hut: &dyn Hut, err: &ClientError) -> CliError {
    if matches!(err, ClientError::Status { status: 404, .. }) {
        return CliError::new(
            Exit::NotFound,
            "The distributed job queue (`jobq`) extension is disabled on this server.",
        )
        .with_fix(
            "Enable `jobq` live in Settings -> Extensions (or `PATCH /api/plugins/builtin/jobq`).",
        );
    }
    CliError::from_client(err, &hut.address())
}

fn submit(hut: &dyn Hut, args: &QueueSubmitArgs, out: &mut Out) -> Result<Exit, CliError> {
    let command = args.command.join(" ");
    if command.trim().is_empty() {
        return Err(CliError::new(
            Exit::Usage,
            "Pass a command after `--` (e.g., `opensecond queue submit --cores 4 --minutes 5 -- cargo test`).",
        ));
    }

    let body = json!({
        "lane": args.lane,
        "priority": args.priority,
        "kind": args.kind,
        "mode": args.mode,
        "repo": args.repo,
        "commitSha": args.commit,
        "workspacePath": args.workspace,
        "command": command,
        "needs": args.needs,
        "prefers": args.prefers,
        "cores": args.cores,
        "minutes": args.minutes,
        "maxMinutes": args.max_minutes,
        "gpuPages": args.gpu_pages,
        "exclusive": args.exclusive,
        "pinMachine": args.pin,
        "afterJobId": args.after,
        "afterEndJobId": args.after_end,
        "sameMachineAs": args.same,
        "replaceKey": args.replace_key,
        "keepGlobs": args.keep,
    });

    let mut job = hut
        .plugin_post_json("/api/plugins/jobq/jobs", &body)
        .map_err(|e| map_err(hut, &e))?;

    let job_id = job
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();

    if args.wait && !job_id.is_empty() {
        let path = format!("/api/plugins/jobq/jobs/{job_id}");
        loop {
            let state = job.get("state").and_then(Value::as_str).unwrap_or_default();
            if matches!(state, "done" | "failed" | "cancelled" | "lost") {
                break;
            }
            thread::sleep(Duration::from_millis(750));
            job = hut
                .plugin_get_json(&path, "")
                .map_err(|e| map_err(hut, &e))?;
        }
    }

    if out.json() {
        out.value(&job)?;
    } else {
        let state = job.get("state").and_then(Value::as_str).unwrap_or("queued");
        let machine = job
            .get("machine")
            .and_then(Value::as_str)
            .unwrap_or("pending");
        let title = job.get("title").and_then(Value::as_str).unwrap_or(&command);
        out.line(&format!("{job_id}  [{state}]  {machine}  {title}"))?;
        if let Some(why) = job.get("whyNotNow").and_then(Value::as_str) {
            out.line(&format!("  waiting: {why}"))?;
        }
    }

    if args.wait {
        let exit = job.get("exitCode").and_then(Value::as_i64);
        let state = job.get("state").and_then(Value::as_str).unwrap_or_default();
        if state != "done" || exit.is_some_and(|c| c != 0) {
            return Ok(Exit::Failed);
        }
    }
    Ok(Exit::Ok)
}

fn status(hut: &dyn Hut, args: &QueueStatusArgs, out: &mut Out) -> Result<Exit, CliError> {
    if let Some(ref id) = args.id {
        let job = hut
            .plugin_get_json(&format!("/api/plugins/jobq/jobs/{id}"), "")
            .map_err(|e| map_err(hut, &e))?;
        if out.json() {
            out.value(&job)?;
            return Ok(Exit::Ok);
        }
        let state = job.get("state").and_then(Value::as_str).unwrap_or("?");
        let lane = job.get("lane").and_then(Value::as_str).unwrap_or("-");
        let machine = job.get("machine").and_then(Value::as_str).unwrap_or("-");
        let title = job.get("title").and_then(Value::as_str).unwrap_or("-");
        out.line(&format!(
            "{id}  [{state}]  lane={lane}  machine={machine}  {title}"
        ))?;
        if let Some(why) = job.get("whyNotNow").and_then(Value::as_str) {
            out.line(&format!("  why not now: {why}"))?;
        }
        if let Some(blockers) = job.get("whyNotElsewhere").and_then(Value::as_array) {
            for b in blockers {
                let m = b.get("machine").and_then(Value::as_str).unwrap_or("?");
                let reason = b.get("reason").and_then(Value::as_str).unwrap_or("?");
                out.line(&format!("  - {m}: {reason}"))?;
            }
        }
        return Ok(Exit::Ok);
    }

    let state = hut
        .plugin_get_json("/api/plugins/jobq/state", "")
        .map_err(|e| map_err(hut, &e))?;
    if out.json() {
        out.value(&state)?;
        return Ok(Exit::Ok);
    }

    let summary = state.get("summary");
    let running = summary
        .and_then(|s| s.get("running"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let waiting = summary
        .and_then(|s| s.get("waiting"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let on = summary
        .and_then(|s| s.get("machinesOn"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let total = summary
        .and_then(|s| s.get("machinesTotal"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    out.line(&format!(
        "{running} running · {waiting} waiting · {on}/{total} machines on"
    ))?;

    let mut rows = vec![
        ["ID", "STATE", "LANE", "MACHINE", "TITLE"]
            .map(|h| out.paint(Tone::Dim, h))
            .to_vec(),
    ];
    for list_key in ["running", "waiting"] {
        if let Some(items) = state.get(list_key).and_then(Value::as_array) {
            for item in items {
                rows.push(vec![
                    item.get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("-")
                        .to_owned(),
                    item.get("state")
                        .and_then(Value::as_str)
                        .unwrap_or("-")
                        .to_owned(),
                    item.get("lane")
                        .and_then(Value::as_str)
                        .unwrap_or("-")
                        .to_owned(),
                    item.get("machine")
                        .and_then(Value::as_str)
                        .unwrap_or("-")
                        .to_owned(),
                    item.get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("-")
                        .to_owned(),
                ]);
            }
        }
    }
    if rows.len() > 1 {
        for line in columns(&rows) {
            out.line(&line)?;
        }
    }
    Ok(Exit::Ok)
}

fn log(hut: &dyn Hut, args: &QueueLogArgs, out: &mut Out) -> Result<Exit, CliError> {
    let path = format!("/api/plugins/jobq/jobs/{}/log", args.id);
    let mut printed_len = 0usize;
    loop {
        let text = hut
            .plugin_get_text(&path, "")
            .map_err(|e| map_err(hut, &e))?;
        if out.json() {
            out.value(&json!({ "jobId": args.id, "log": text }))?;
            return Ok(Exit::Ok);
        }
        if text.len() > printed_len {
            let mut start = printed_len;
            while start < text.len() && !text.is_char_boundary(start) {
                start += 1;
            }
            out.stream(&text[start..])?;
            printed_len = text.len();
        }
        if !args.follow {
            break;
        }
        let job = hut
            .plugin_get_json(&format!("/api/plugins/jobq/jobs/{}", args.id), "")
            .map_err(|e| map_err(hut, &e))?;
        let state = job.get("state").and_then(Value::as_str).unwrap_or_default();
        if matches!(state, "done" | "failed" | "cancelled" | "lost") {
            break;
        }
        thread::sleep(Duration::from_millis(750));
    }
    Ok(Exit::Ok)
}

fn cancel(hut: &dyn Hut, args: &QueueCancelArgs, out: &mut Out) -> Result<Exit, CliError> {
    let res = hut
        .plugin_post_json(
            &format!("/api/plugins/jobq/jobs/{}/cancel", args.id),
            &json!({}),
        )
        .map_err(|e| map_err(hut, &e))?;
    if out.json() {
        out.value(&res)?;
    } else {
        out.line(&format!("Cancelled {}", args.id))?;
    }
    Ok(Exit::Ok)
}

fn machines(hut: &dyn Hut, args: &QueueMachinesArgs, out: &mut Out) -> Result<Exit, CliError> {
    if let Some(ref name) = args.on {
        let res = hut
            .plugin_patch_json(
                &format!("/api/plugins/jobq/machines/{name}"),
                &json!({ "enabled": true }),
            )
            .map_err(|e| map_err(hut, &e))?;
        if out.json() {
            out.value(&res)?;
        } else {
            out.line(&format!("Switched {name} ON"))?;
        }
        return Ok(Exit::Ok);
    }
    if let Some(ref name) = args.off {
        let res = hut
            .plugin_patch_json(
                &format!("/api/plugins/jobq/machines/{name}"),
                &json!({ "enabled": false }),
            )
            .map_err(|e| map_err(hut, &e))?;
        if out.json() {
            out.value(&res)?;
        } else {
            out.line(&format!("Switched {name} OFF"))?;
        }
        return Ok(Exit::Ok);
    }

    let state = hut
        .plugin_get_json("/api/plugins/jobq/state", "")
        .map_err(|e| map_err(hut, &e))?;
    let list = state.get("machines").cloned().unwrap_or_else(|| json!([]));
    if out.json() {
        out.value(&list)?;
        return Ok(Exit::Ok);
    }
    let Some(items) = list.as_array() else {
        out.line("No paired machines.")?;
        return Ok(Exit::Ok);
    };
    if items.is_empty() {
        out.line("No paired machines.")?;
        return Ok(Exit::Ok);
    }
    let mut rows = vec![
        ["MACHINE", "SWITCH", "ONLINE", "CORES", "PACE", "CAPS"]
            .map(|h| out.paint(Tone::Dim, h))
            .to_vec(),
    ];
    for m in items {
        let name = m.get("machine").and_then(Value::as_str).unwrap_or("?");
        let enabled = m.get("enabled").and_then(Value::as_bool).unwrap_or(false);
        let online = m.get("online").and_then(Value::as_bool).unwrap_or(false);
        let held = m.get("coresHeld").and_then(Value::as_u64).unwrap_or(0);
        let budget = m.get("coreBudget").and_then(Value::as_u64).unwrap_or(0);
        let pace = m.get("pace").and_then(Value::as_f64).unwrap_or(1.0);
        let caps = m
            .get("capabilities")
            .and_then(Value::as_array)
            .map_or_default(|arr| {
                arr.iter()
                    .filter(|c| c.get("ok").and_then(Value::as_bool).unwrap_or(false))
                    .filter_map(|c| c.get("name").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join(",")
            });
        rows.push(vec![
            name.to_owned(),
            if enabled { "on" } else { "off" }.to_owned(),
            if online { "online" } else { "offline" }.to_owned(),
            format!("{held}/{budget}"),
            format!("{pace:.2}x"),
            caps,
        ]);
    }
    for line in columns(&rows) {
        out.line(&line)?;
    }
    Ok(Exit::Ok)
}

fn lanes(hut: &dyn Hut, args: &QueueLanesArgs, out: &mut Out) -> Result<Exit, CliError> {
    if let Some(ref lane) = args.pause {
        let res = hut
            .plugin_patch_json(
                &format!("/api/plugins/jobq/lanes/{lane}"),
                &json!({ "paused": true }),
            )
            .map_err(|e| map_err(hut, &e))?;
        if out.json() {
            out.value(&res)?;
        } else {
            out.line(&format!("Paused lane {lane}"))?;
        }
        return Ok(Exit::Ok);
    }
    if let Some(ref lane) = args.resume {
        let res = hut
            .plugin_patch_json(
                &format!("/api/plugins/jobq/lanes/{lane}"),
                &json!({ "paused": false }),
            )
            .map_err(|e| map_err(hut, &e))?;
        if out.json() {
            out.value(&res)?;
        } else {
            out.line(&format!("Resumed lane {lane}"))?;
        }
        return Ok(Exit::Ok);
    }

    let state = hut
        .plugin_get_json("/api/plugins/jobq/state", "")
        .map_err(|e| map_err(hut, &e))?;
    let list = state.get("lanes").cloned().unwrap_or_else(|| json!([]));
    if out.json() {
        out.value(&list)?;
        return Ok(Exit::Ok);
    }
    let Some(items) = list.as_array() else {
        out.line("No lanes yet.")?;
        return Ok(Exit::Ok);
    };
    if items.is_empty() {
        out.line("No lanes yet.")?;
        return Ok(Exit::Ok);
    }
    let mut rows = vec![
        ["LANE", "STATE", "RUNNING", "WAITING"]
            .map(|h| out.paint(Tone::Dim, h))
            .to_vec(),
    ];
    for l in items {
        let name = l.get("lane").and_then(Value::as_str).unwrap_or("?");
        let paused = l.get("paused").and_then(Value::as_bool).unwrap_or(false);
        let running = l.get("running").and_then(Value::as_u64).unwrap_or(0);
        let waiting = l.get("waiting").and_then(Value::as_u64).unwrap_or(0);
        rows.push(vec![
            name.to_owned(),
            if paused { "paused" } else { "active" }.to_owned(),
            running.to_string(),
            waiting.to_string(),
        ]);
    }
    for line in columns(&rows) {
        out.line(&line)?;
    }
    Ok(Exit::Ok)
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;
    use crate::args::{Cli, Command};
    use crate::commands::fake::FakeHut;

    #[test]
    fn queue_cli_parses_all_subcommands_and_flags() {
        let parsed = Cli::try_parse_from([
            "opensecond",
            "queue",
            "submit",
            "--lane",
            "ci",
            "--priority",
            "high",
            "--kind",
            "spec",
            "--cores",
            "4",
            "--minutes",
            "10",
            "--max-minutes",
            "30",
            "--needs",
            "browser",
            "--prefers",
            "gpu",
            "--gpu-pages",
            "2",
            "--exclusive",
            "--after",
            "jq-1",
            "--same",
            "jq-1",
            "--replace-key",
            "pr-42",
            "--mode",
            "workspace",
            "--keep",
            "playwright-report/**",
            "--",
            "pnpm",
            "test",
        ])
        .unwrap();
        let Command::Queue(QueueCommand::Submit(submit)) = parsed.command else {
            panic!("expected QueueCommand::Submit");
        };
        assert_eq!(submit.lane.as_deref(), Some("ci"));
        assert_eq!(submit.cores, 4);
        assert_eq!(submit.minutes, 10);
        assert_eq!(submit.max_minutes, Some(30));
        assert_eq!(submit.needs, vec!["browser"]);
        assert_eq!(submit.prefers, vec!["gpu"]);
        assert_eq!(submit.gpu_pages, Some(2));
        assert!(submit.exclusive);
        assert_eq!(submit.command, vec!["pnpm", "test"]);
    }

    #[test]
    fn queue_commands_render_and_map_404_when_extension_disabled() {
        let fake = FakeHut::signed_in();
        let (mut out, stdout, _) = crate::output::tests::captured(false);
        let exit = run(
            &fake,
            &QueueCommand::Status(QueueStatusArgs { id: None }),
            &mut out,
        )
        .unwrap();
        assert_eq!(exit, Exit::Ok);
        let text = stdout.text();
        assert!(text.contains("0 running · 0 waiting"), "got: {text}");

        let err = map_err(
            &fake,
            &ClientError::Status {
                status: 404,
                message: Some("not found".to_owned()),
            },
        );
        assert_eq!(err.exit(), Exit::NotFound);
        assert!(err.message().contains("jobq"));
    }
}
