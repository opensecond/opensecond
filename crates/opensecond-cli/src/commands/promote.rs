//! `opensecond promote`: transfer codes, joining/promoting a primary workspace, and
//! following streaming migration progress.

use std::time::SystemTime;

use opensecond_api::workspace::{
    MigrationPhase, StartMigrationRequest, TransferCodeRequest, WorkspaceMigrationEvent,
    WorkspaceMigrationJob,
};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::said;
use crate::args::{JoinPrimaryArgs, PromoteCodeArgs, PromoteCommand, PromoteStatusArgs};
use crate::exit::{CliError, Exit};
use crate::hut::Hut;
use crate::output::{Out, Tone};
use crate::when;

/// Runs `opensecond promote …`.
pub(crate) fn run(
    hut: &dyn Hut,
    command: &PromoteCommand,
    out: &mut Out,
) -> Result<Exit, CliError> {
    match command {
        PromoteCommand::Code(args) => mint_code(hut, args, out),
        PromoteCommand::Join(args) => join_primary(hut, args, out),
        PromoteCommand::Status(args) => job_status(hut, args, out),
    }
}

/// Runs `--join-primary` from `opensecond migrate` or `opensecond promote join`.
pub(crate) fn join_primary(
    hut: &dyn Hut,
    args: &JoinPrimaryArgs,
    out: &mut Out,
) -> Result<Exit, CliError> {
    let (source_url, code) = split_join_spec(&args.code, args.primary_url.as_deref())?;
    let relay_domain = args
        .relay_domain
        .as_deref()
        .map(|raw| {
            raw.parse()
                .map_err(|err| CliError::usage(format!("invalid --relay-domain: {err}")))
        })
        .transpose()?;

    let request = StartMigrationRequest {
        code,
        source_url,
        promote_primary: !args.no_promote,
        restore_machine_key: args.restore_machine_key,
        directory_url: args.directory_url.clone(),
        relay_domain,
        account_token: args.account_token.clone(),
    };
    let job = hut.start_workspace_migration(&request).map_err(said(hut))?;
    if args.no_follow {
        return emit_job_snapshot(&job, out);
    }
    follow_and_render(hut, &job, out)
}

fn mint_code(hut: &dyn Hut, args: &PromoteCodeArgs, out: &mut Out) -> Result<Exit, CliError> {
    let request = TransferCodeRequest {
        ttl_seconds: args.ttl,
        include_machine_key: Some(args.include_machine_key),
        source_url: args.source_url.clone(),
    };
    let reply = hut
        .create_workspace_transfer_code(&request)
        .map_err(said(hut))?;
    if out.json() {
        out.value(&reply)?;
        return Ok(Exit::Ok);
    }
    let expires = OffsetDateTime::parse(&reply.expires_at, &Rfc3339).map_or_else(
        |_| reply.expires_at.clone(),
        |ts| when::relative(SystemTime::from(ts), SystemTime::now()),
    );
    out.line(&format!(
        "Transfer code {}  {}",
        out.paint(Tone::Bold, &reply.code),
        out.paint(Tone::Dim, &format!("(single-use, expires {expires})"))
    ))?;
    out.line(&format!("Source URL: {}", reply.source_url))?;
    out.line(&format!("Fingerprint: {}", reply.fingerprint))?;
    out.line("")?;
    out.line("On the target server, bootstrap cleanly with:")?;
    out.line(&format!(
        "  opensecond-server serve --join-primary {} --primary-url {}",
        reply.code, reply.source_url
    ))?;
    out.line("Or migrate via an already-running target server:")?;
    out.line(&format!(
        "  opensecond migrate --join-primary {} --primary-url {}",
        reply.code, reply.source_url
    ))?;
    Ok(Exit::Ok)
}

fn job_status(hut: &dyn Hut, args: &PromoteStatusArgs, out: &mut Out) -> Result<Exit, CliError> {
    let job = hut.workspace_migration(&args.id).map_err(said(hut))?;
    if !args.follow || job.phase.is_terminal() {
        return emit_job_snapshot(&job, out);
    }
    follow_and_render(hut, &job, out)
}

fn follow_and_render(
    hut: &dyn Hut,
    initial: &WorkspaceMigrationJob,
    out: &mut Out,
) -> Result<Exit, CliError> {
    if !out.json() {
        out.line(&format!(
            "Migration {} from {}",
            out.paint(Tone::Bold, &initial.id),
            initial.source_url
        ))?;
    }
    let mut events = Vec::new();
    let mut write_failed: Option<CliError> = None;
    let last = hut
        .follow_workspace_migration(&initial.id, &mut |ev: WorkspaceMigrationEvent| {
            if write_failed.is_some() {
                return;
            }
            if out.json() {
                if let Err(err) = out.value(&ev) {
                    write_failed = Some(err);
                }
            } else if let Err(err) = render_event(&ev, out) {
                write_failed = Some(err);
            }
            events.push(ev);
        })
        .map_err(said(hut))?;
    if let Some(err) = write_failed {
        return Err(err);
    }
    let final_event = last.or_else(|| events.pop());
    if let Some(ev) = final_event
        && matches!(
            ev.phase,
            MigrationPhase::Failed | MigrationPhase::RolledBack
        )
    {
        return Err(CliError::failed(
            ev.error
                .unwrap_or_else(|| format!("migration ended in {}", ev.phase)),
        ));
    }
    Ok(Exit::Ok)
}

fn emit_job_snapshot(job: &WorkspaceMigrationJob, out: &mut Out) -> Result<Exit, CliError> {
    if out.json() {
        out.value(job)?;
    } else {
        let label = format!("[{}]", job.phase);
        out.line(&format!(
            "{} {} — {}",
            out.paint(phase_tone(job.phase), &label),
            job.id,
            job.message
        ))?;
        if let Some(err) = &job.error {
            out.line(&format!("Error: {err}"))?;
        }
    }
    if matches!(
        job.phase,
        MigrationPhase::Failed | MigrationPhase::RolledBack
    ) {
        return Err(CliError::failed(
            job.error
                .clone()
                .unwrap_or_else(|| format!("migration ended in {}", job.phase)),
        ));
    }
    Ok(Exit::Ok)
}

fn render_event(ev: &WorkspaceMigrationEvent, out: &mut Out) -> Result<(), CliError> {
    let progress = ev.total_bytes.map_or_else(
        || format!("{} B", ev.bytes_transferred),
        |total| format!("{} / {} B", ev.bytes_transferred, total),
    );
    let label = format!("[{}]", ev.phase);
    out.line(&format!(
        "  {} ({progress}) {}",
        out.paint(phase_tone(ev.phase), &label),
        ev.message
    ))
}

const fn phase_tone(phase: MigrationPhase) -> Tone {
    match phase {
        MigrationPhase::Completed => Tone::Good,
        MigrationPhase::Failed | MigrationPhase::RolledBack => Tone::Bad,
        MigrationPhase::Promoting | MigrationPhase::DemotingSource => Tone::Warn,
        MigrationPhase::Preparing
        | MigrationPhase::Exporting
        | MigrationPhase::Transferring
        | MigrationPhase::Verifying
        | MigrationPhase::Restoring => Tone::Dim,
    }
}

pub(crate) fn split_join_spec(
    raw: &str,
    fallback_url: Option<&str>,
) -> Result<(String, String), CliError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CliError::usage("transfer code cannot be empty"));
    }
    let (url, code) = if let Some((left, right)) = trimmed.split_once('#') {
        let code = right.trim();
        let left_url = left.trim().trim_end_matches('/');
        let resolved_url = if left_url.is_empty() {
            fallback_url
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    CliError::usage("provide --primary-url alongside a bare transfer code")
                })?
                .trim_end_matches('/')
                .to_owned()
        } else {
            left_url.to_owned()
        };
        (resolved_url, code.to_owned())
    } else {
        let resolved_url = fallback_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| CliError::usage("provide --primary-url alongside a bare transfer code"))?
            .trim_end_matches('/')
            .to_owned();
        (resolved_url, trimmed.to_owned())
    };
    if !code.starts_with("oswt_") || code.len() <= 8 {
        return Err(CliError::usage(
            "expected a workspace transfer code starting with `oswt_`",
        ));
    }
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(CliError::usage(
            "primary URL must start with http:// or https://",
        ));
    }
    Ok((url, code))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::fake::FakeHut;
    use crate::output::tests::captured;

    #[test]
    fn promote_code_renders_json_and_human_instructions() {
        let fake = FakeHut::signed_in();
        let (mut out, stdout, _) = captured(false);
        let code_args = PromoteCodeArgs {
            ttl: Some(900),
            include_machine_key: true,
            source_url: Some("https://src.example.com".to_owned()),
        };
        let exit = run(&fake, &PromoteCommand::Code(code_args), &mut out).unwrap();
        assert_eq!(exit, Exit::Ok);
        let text = stdout.text();
        assert!(text.contains("--join-primary"), "{text}");
        assert!(text.contains("https://src.example.com"), "{text}");
    }

    #[test]
    fn promote_join_follows_sse_phases_through_completed() {
        let fake = FakeHut::signed_in();
        let (mut out, stdout, _) = captured(true);
        let join = JoinPrimaryArgs {
            code: "https://src.example.com#oswt_fake_token_payload_12345".to_owned(),
            primary_url: None,
            directory_url: Some("https://relay.example.com".to_owned()),
            relay_domain: Some("relay.example.com".to_owned()),
            account_token: None,
            no_promote: false,
            restore_machine_key: false,
            no_follow: false,
        };
        let exit = run(&fake, &PromoteCommand::Join(join), &mut out).unwrap();
        assert_eq!(exit, Exit::Ok);
        let lines = stdout.text();
        assert!(lines.contains("preparing"), "{lines}");
        assert!(lines.contains("promoting"), "{lines}");
        assert!(lines.contains("completed"), "{lines}");
        assert_eq!(fake.inner().started_migrations.len(), 1);
    }

    #[test]
    fn split_join_spec_requires_http_url_and_prefix() {
        assert!(split_join_spec("oswt_1234567890", None).is_err());
        assert!(split_join_spec("badcode", Some("https://a.example.com")).is_err());
        let (url, code) =
            split_join_spec("https://primary.example.com/#oswt_1234567890", None).unwrap();
        assert_eq!(url, "https://primary.example.com");
        assert_eq!(code, "oswt_1234567890");
    }
}
