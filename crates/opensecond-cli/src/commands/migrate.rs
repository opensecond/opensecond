//! `opensecond migrate`: atomic, snapshot-backed, rollback-safe state migration from a prior
//! directory layout into OpenSecond's three-plane host directories.

use opensecond_install::adapters::os::OsHost;
use opensecond_install::{
    HostExecutor, MigrationOutcome, MigrationSpec, Platform, execute_migration, plan_migration,
};

use crate::args::{Global, JoinPrimaryArgs, MigrateArgs};
use crate::commands::version::VERSION;
use crate::connect::Connector;
use crate::exit::{CliError, Exit};
use crate::host_install::{
    AppSpecRequest, HostEnv, HostLayout, MigrationRequest, build_app_spec, build_migration_spec,
    describe_action, map_migrate_error, now_unix_secs, resolve_current_cli_content,
    resolve_host_path, resolve_optional_server_content,
};
use crate::output::{Out, Tone};

/// `opensecond migrate`.
pub(crate) fn run(
    connector: &Connector,
    global: &Global,
    args: &MigrateArgs,
    out: &mut Out,
) -> Result<Exit, CliError> {
    if let Some(code) = &args.join_primary {
        let join = JoinPrimaryArgs {
            code: code.clone(),
            primary_url: args.primary_url.clone(),
            directory_url: args.directory_url.clone(),
            relay_domain: args.relay_domain.clone(),
            account_token: args.account_token.clone(),
            no_promote: args.no_promote,
            restore_machine_key: args.restore_machine_key,
            no_follow: args.no_follow,
        };
        let hut = connector.signed_in(global)?;
        return super::promote::join_primary(&*hut, &join, out);
    }
    let from = args
        .from
        .as_deref()
        .ok_or_else(|| CliError::usage("pass `--from DIR` or `--join-primary CODE`"))?;
    let mut host = OsHost::new();
    let platform = Platform::current();
    let env = HostEnv::from_system();
    let layout = HostLayout::resolve(platform, &env, &args.layout.to_overrides())?;
    let cli_content = resolve_current_cli_content(&host)?;
    let server_content = resolve_optional_server_content(args.server_bin.as_deref(), &host)?;

    let to_spec = build_app_spec(&AppSpecRequest {
        version: VERSION.to_owned(),
        layout,
        cli_content,
        server_content,
        include_service: !args.no_service,
        native_messaging_origins: Vec::new(),
        native_messaging_firefox_ids: Vec::new(),
        native_messaging_browsers: Vec::new(),
        retire_units: args.retire_units.clone(),
    })?;

    let from_dir = resolve_host_path(from)?;
    let snapshot_dir = args
        .snapshot_dir
        .as_deref()
        .map(resolve_host_path)
        .transpose()?;

    let migration = build_migration_spec(
        &MigrationRequest {
            from_dir,
            from_app_id: args.from_app_id.clone(),
            migration_id: args.migration_id.clone(),
            snapshot_dir,
            to_spec,
        },
        &host,
    )?;

    run_with_host(&migration, &mut host, args.dry_run, now_unix_secs(), out)
}

/// Plans or executes an atomic migration against `host`.
pub(crate) fn run_with_host<H: HostExecutor>(
    spec: &MigrationSpec,
    host: &mut H,
    dry_run: bool,
    now_unix: u64,
    out: &mut Out,
) -> Result<Exit, CliError> {
    if dry_run {
        return emit_dry_run(spec, host, now_unix, out);
    }

    let outcome = execute_migration(spec, host, now_unix).map_err(|err| map_migrate_error(&err))?;
    emit_outcome(spec, &outcome, out)
}

fn emit_dry_run<H: HostExecutor>(
    spec: &MigrationSpec,
    host: &H,
    now_unix: u64,
    out: &mut Out,
) -> Result<Exit, CliError> {
    let plan = plan_migration(spec, host, now_unix).map_err(|err| map_migrate_error(&err))?;
    let forward = plan.all_forward_actions();
    let status = if plan.already_completed {
        "already_completed"
    } else {
        "planned"
    };
    if out.json() {
        out.value(&serde_json::json!({
            "dryRun": true,
            "status": status,
            "alreadyCompleted": plan.already_completed,
            "migrationId": spec.migration_id,
            "fromAppId": spec.from_app_id,
            "snapshotItems": plan.snapshot.items.len(),
            "actionsPlanned": forward.len(),
            "actionsApplied": 0,
            "rollbackActionsPlanned": plan.rollback_actions.len(),
            "markerPath": spec.marker_path,
            "snapshotDir": spec.snapshot_dir,
            "receiptPath": spec.to_spec.receipt_path,
            "actions": forward,
        }))?;
        return Ok(Exit::Ok);
    }
    if plan.already_completed {
        out.line(&format!(
            "{} Migration `{}` already completed ({}).",
            out.paint(Tone::Good, "ok"),
            spec.migration_id,
            spec.marker_path
        ))?;
        return Ok(Exit::Ok);
    }
    out.line(&format!(
        "Dry run: migration `{}` ({} forward action(s), {} rollback action(s)):",
        spec.migration_id,
        forward.len(),
        plan.rollback_actions.len()
    ))?;
    for action in &forward {
        out.line(&format!("  - {}", describe_action(action)))?;
    }
    Ok(Exit::Ok)
}

fn emit_outcome(
    spec: &MigrationSpec,
    outcome: &MigrationOutcome,
    out: &mut Out,
) -> Result<Exit, CliError> {
    match outcome {
        MigrationOutcome::AlreadyCompleted => {
            if out.json() {
                out.value(&serde_json::json!({
                    "dryRun": false,
                    "status": "already_completed",
                    "alreadyCompleted": true,
                    "actionsApplied": 0,
                    "migrationId": spec.migration_id,
                    "fromAppId": spec.from_app_id,
                    "markerPath": spec.marker_path,
                    "receiptPath": spec.to_spec.receipt_path,
                }))?;
            } else {
                out.line(&format!(
                    "{} Migration `{}` already completed ({}).",
                    out.paint(Tone::Good, "ok"),
                    spec.migration_id,
                    spec.marker_path
                ))?;
            }
            Ok(Exit::Ok)
        }
        MigrationOutcome::Completed {
            snapshot_items,
            actions_applied,
        } => {
            if out.json() {
                out.value(&serde_json::json!({
                    "dryRun": false,
                    "status": "completed",
                    "alreadyCompleted": false,
                    "snapshotItems": snapshot_items,
                    "actionsApplied": actions_applied,
                    "migrationId": spec.migration_id,
                    "fromAppId": spec.from_app_id,
                    "markerPath": spec.marker_path,
                    "snapshotDir": spec.snapshot_dir,
                    "receiptPath": spec.to_spec.receipt_path,
                }))?;
            } else {
                out.line(&format!(
                    "{} Migrated `{}` -> OpenSecond ({actions_applied} action(s), {snapshot_items} snapshot item(s)).",
                    out.paint(Tone::Good, "ok"),
                    spec.from_app_id
                ))?;
                out.line(&format!("Receipt: {}", spec.to_spec.receipt_path))?;
            }
            Ok(Exit::Ok)
        }
        MigrationOutcome::RolledBack {
            reason,
            actions_reverted,
        } => {
            if out.json() {
                out.value(&serde_json::json!({
                    "dryRun": false,
                    "status": "rolled_back",
                    "reason": reason,
                    "actionsReverted": actions_reverted,
                    "migrationId": spec.migration_id,
                    "fromAppId": spec.from_app_id,
                    "markerPath": spec.marker_path,
                    "snapshotDir": spec.snapshot_dir,
                }))?;
            } else {
                out.line(&format!(
                    "{} Migration `{}` rolled back after error: {reason} ({actions_reverted} action(s) reverted).",
                    out.paint(Tone::Bad, "FAIL"),
                    spec.migration_id
                ))?;
            }
            Ok(Exit::Failed)
        }
    }
}

#[cfg(test)]
mod tests {
    use opensecond_install::adapters::os::OsHost;
    use opensecond_install::{
        FakeHost, FileContent, FileMode, HostPath, HostView as _, ServiceStatus,
    };

    use super::*;
    use crate::host_install::{LayoutOverrides, build_app_spec, diagnose_host};
    use crate::output::tests::captured;

    fn target_spec(
        platform: Platform,
        root: &std::path::Path,
        include_service: bool,
    ) -> opensecond_install::AppSpec {
        let layout = HostLayout::resolve(
            platform,
            &HostEnv {
                home: Some(root.join("home")),
                ..HostEnv::default()
            },
            &LayoutOverrides {
                bin_dir: Some(root.join("bin")),
                data_dir: Some(root.join("data")),
                config_dir: Some(root.join("config")),
                state_dir: Some(root.join("state")),
                cache_dir: Some(root.join("cache")),
                unit_dir: Some(root.join("units")),
                shim_dir: Some(root.join("shims")),
                no_shim: true,
            },
        )
        .unwrap();
        build_app_spec(&AppSpecRequest {
            version: "0.1.0".to_owned(),
            layout,
            cli_content: FileContent::inline(b"#!/bin/sh\necho opensecond\n"),
            server_content: None,
            include_service,
            native_messaging_origins: Vec::new(),
            native_messaging_firefox_ids: Vec::new(),
            native_messaging_browsers: Vec::new(),
            retire_units: Vec::new(),
        })
        .unwrap()
    }

    #[test]
    fn os_host_migration_dry_run_complete_and_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let legacy_dir = dir.path().join("legacy-state");
        std::fs::create_dir_all(legacy_dir.join("data")).unwrap();
        std::fs::create_dir_all(legacy_dir.join("config")).unwrap();
        std::fs::write(legacy_dir.join("data/identity.key"), b"example-key").unwrap();
        std::fs::write(legacy_dir.join("config/app.json"), b"{\"v\":1}").unwrap();

        let to_spec = target_spec(Platform::current(), dir.path(), false);
        let mut host = OsHost::filesystem_only();
        let migration = build_migration_spec(
            &MigrationRequest {
                from_dir: HostPath::from_std_path(&legacy_dir).unwrap(),
                from_app_id: None,
                migration_id: None,
                snapshot_dir: None,
                to_spec: to_spec.clone(),
            },
            &host,
        )
        .unwrap();

        // Dry run plans without mutating the target state directory.
        let (mut dry_out, dry_stdout, _) = captured(true);
        let dry_exit =
            run_with_host(&migration, &mut host, true, 1_800_000_000, &mut dry_out).unwrap();
        assert_eq!(dry_exit, Exit::Ok);
        let dry_json: serde_json::Value = serde_json::from_str(&dry_stdout.text()).unwrap();
        assert_eq!(dry_json["dryRun"], true);
        assert_eq!(dry_json["status"], "planned");
        assert!(!host.exists(&to_spec.receipt_path));

        // Live migration copies data + config and leaves legacy data intact.
        let (mut run_out, run_stdout, _) = captured(true);
        let run_exit =
            run_with_host(&migration, &mut host, false, 1_800_000_000, &mut run_out).unwrap();
        assert_eq!(run_exit, Exit::Ok);
        let run_json: serde_json::Value = serde_json::from_str(&run_stdout.text()).unwrap();
        assert_eq!(run_json["status"], "completed");
        assert_eq!(
            host.read_file(&to_spec.state.data_dir.join("identity.key").unwrap())
                .unwrap()
                .as_deref(),
            Some(b"example-key".as_slice())
        );
        assert_eq!(
            host.read_file(&to_spec.state.config_dir.join("app.json").unwrap())
                .unwrap()
                .as_deref(),
            Some(b"{\"v\":1}".as_slice())
        );
        assert!(
            diagnose_host(&to_spec.receipt_path, &host)
                .unwrap()
                .is_clean()
        );

        // Repeat migration reports already_completed and performs zero writes.
        let (mut repeat_out, repeat_stdout, _) = captured(true);
        let repeat_exit =
            run_with_host(&migration, &mut host, false, 1_800_000_500, &mut repeat_out).unwrap();
        assert_eq!(repeat_exit, Exit::Ok);
        let repeat_json: serde_json::Value = serde_json::from_str(&repeat_stdout.text()).unwrap();
        assert_eq!(repeat_json["status"], "already_completed");
        assert_eq!(repeat_json["alreadyCompleted"], true);
        assert_eq!(repeat_json["actionsApplied"], 0);
    }

    #[test]
    fn fake_host_migration_returns_exit_failed_when_rolled_back() {
        let mut host = FakeHost::new();
        let legacy_dir = HostPath::new("/srv/user/.local/share/old-app").unwrap();
        let secret = legacy_dir.join("secret.key").unwrap();
        host.seed_file(secret.clone(), b"preserve-me", FileMode::Private);

        let to_spec = target_spec(Platform::Linux, std::path::Path::new("/srv/new-app"), true);
        let migration = build_migration_spec(
            &MigrationRequest {
                from_dir: legacy_dir,
                from_app_id: Some("old-app".to_owned()),
                migration_id: None,
                snapshot_dir: None,
                to_spec: to_spec.clone(),
            },
            &host,
        )
        .unwrap();

        host.set_health_check_failure("opensecond", "health probe failed");
        let (mut out, stdout, _) = captured(true);
        let exit = run_with_host(&migration, &mut host, false, 1_800_000_000, &mut out).unwrap();
        assert_eq!(exit, Exit::Failed);
        let body: serde_json::Value = serde_json::from_str(&stdout.text()).unwrap();
        assert_eq!(body["status"], "rolled_back");
        assert_eq!(
            host.service_status("opensecond"),
            ServiceStatus::NotInstalled
        );
        assert_eq!(
            host.read_file(&secret).unwrap().as_deref(),
            Some(b"preserve-me".as_slice())
        );
    }
}
