//! `opensecond install`: reconcile the three-plane host installation (`binaries`, `hooks`,
//! and `state`) via `opensecond_install` idempotently.

use opensecond_install::adapters::os::OsHost;
use opensecond_install::{
    AppSpec, ConflictPolicy, HostExecutor, Platform, ReconcileOptions, apply_plan,
    reconcile_with_options,
};

use crate::args::InstallArgs;
use crate::commands::version::VERSION;
use crate::exit::{CliError, Exit};
use crate::host_install::{
    AppSpecRequest, HostEnv, HostLayout, build_app_spec, describe_action, map_plan_error,
    now_unix_secs, resolve_current_cli_content, resolve_optional_server_content,
};
use crate::output::{Out, Tone};

/// `opensecond install`.
pub(crate) fn run(args: &InstallArgs, out: &mut Out) -> Result<Exit, CliError> {
    let mut host = OsHost::new();
    let platform = Platform::current();
    let env = HostEnv::from_system();
    let layout = HostLayout::resolve(platform, &env, &args.layout.to_overrides())?;
    let cli_content = resolve_current_cli_content(&host)?;
    let server_content = resolve_optional_server_content(args.server_bin.as_deref(), &host)?;

    let spec = build_app_spec(&AppSpecRequest {
        version: VERSION.to_owned(),
        layout,
        cli_content,
        server_content,
        include_service: !args.no_service,
        native_messaging_origins: args.native_messaging_origins.clone(),
        native_messaging_firefox_ids: args.native_messaging_firefox_ids.clone(),
        native_messaging_browsers: args.browsers.iter().copied().map(Into::into).collect(),
        retire_units: args.retire_units.clone(),
    })?;

    let options = ReconcileOptions {
        conflict_policy: if args.overwrite {
            ConflictPolicy::Overwrite
        } else {
            ConflictPolicy::FailOnConflict
        },
    };
    run_with_host(
        &spec,
        &mut host,
        options,
        args.dry_run,
        now_unix_secs(),
        out,
    )
}

/// Executes or previews host reconciliation against `host`.
pub(crate) fn run_with_host<H: HostExecutor>(
    spec: &AppSpec,
    host: &mut H,
    options: ReconcileOptions,
    dry_run: bool,
    now_unix: u64,
    out: &mut Out,
) -> Result<Exit, CliError> {
    let plan = reconcile_with_options(spec, host, now_unix, options)
        .map_err(|err| map_plan_error(&err))?;
    let planned = plan.len();
    let already_installed = plan.is_empty();

    let applied = if dry_run || already_installed {
        0
    } else {
        apply_plan(host, &plan.actions)
            .map_err(|err| CliError::failed(format!("failed applying install action: {err}")))?
            .actions_applied
    };

    if out.json() {
        out.value(&serde_json::json!({
            "dryRun": dry_run,
            "alreadyInstalled": already_installed,
            "actionsPlanned": planned,
            "actionsApplied": applied,
            "receiptPath": spec.receipt_path,
            "binDir": spec.binaries.bin_dir,
            "stateDirs": plan.receipt.state_dirs,
            "actions": plan.actions,
        }))?;
        return Ok(Exit::Ok);
    }

    if already_installed {
        out.line(&format!(
            "{} Already up to date ({}).",
            out.paint(Tone::Good, "ok"),
            spec.receipt_path
        ))?;
        return Ok(Exit::Ok);
    }

    let heading = if dry_run {
        format!("Dry run: {planned} action(s) planned:")
    } else {
        format!(
            "{} Installed OpenSecond {} ({applied} action(s) applied):",
            out.paint(Tone::Good, "ok"),
            spec.version
        )
    };
    out.line(&heading)?;
    for action in &plan.actions {
        out.line(&format!("  - {}", describe_action(action)))?;
    }
    out.line(&format!("Receipt: {}", spec.receipt_path))?;
    Ok(Exit::Ok)
}

#[cfg(test)]
mod tests {
    use opensecond_install::adapters::os::OsHost;
    use opensecond_install::{FileContent, FileMode, HostView as _};

    use super::*;
    use crate::host_install::{LayoutOverrides, diagnose_host};
    use crate::output::tests::captured;

    fn tempdir_layout(root: &std::path::Path) -> HostLayout {
        HostLayout::resolve(
            Platform::current(),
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
                no_shim: !cfg!(unix),
            },
        )
        .unwrap()
    }

    fn test_spec(root: &std::path::Path, retire_units: Vec<String>) -> AppSpec {
        let layout = tempdir_layout(root);
        build_app_spec(&AppSpecRequest {
            version: "0.1.0".to_owned(),
            layout,
            cli_content: FileContent::inline(b"#!/bin/sh\necho opensecond\n"),
            server_content: Some(FileContent::inline(b"#!/bin/sh\necho opensecond-server\n")),
            include_service: true,
            native_messaging_origins: Vec::new(),
            native_messaging_firefox_ids: Vec::new(),
            native_messaging_browsers: Vec::new(),
            retire_units,
        })
        .unwrap()
    }

    #[test]
    fn os_host_install_dry_run_is_readonly_and_apply_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let spec = test_spec(dir.path(), Vec::new());
        let mut host = OsHost::filesystem_only();

        let (mut dry_out, dry_stdout, _) = captured(true);
        let dry_exit = run_with_host(
            &spec,
            &mut host,
            ReconcileOptions::default(),
            true,
            1_800_000_000,
            &mut dry_out,
        )
        .unwrap();
        assert_eq!(dry_exit, Exit::Ok);
        let dry_json: serde_json::Value = serde_json::from_str(&dry_stdout.text()).unwrap();
        assert_eq!(dry_json["dryRun"], true);
        assert!(dry_json["actionsPlanned"].as_u64().unwrap() > 0);
        assert_eq!(dry_json["actionsApplied"], 0);
        assert!(!host.exists(&spec.receipt_path));

        let (mut apply_out, apply_stdout, _) = captured(true);
        let apply_exit = run_with_host(
            &spec,
            &mut host,
            ReconcileOptions::default(),
            false,
            1_800_000_000,
            &mut apply_out,
        )
        .unwrap();
        assert_eq!(apply_exit, Exit::Ok);
        let apply_json: serde_json::Value = serde_json::from_str(&apply_stdout.text()).unwrap();
        assert_eq!(apply_json["dryRun"], false);
        assert_eq!(apply_json["alreadyInstalled"], false);
        assert_eq!(apply_json["actionsPlanned"], apply_json["actionsApplied"]);
        assert!(host.exists(&spec.receipt_path));
        assert!(diagnose_host(&spec.receipt_path, &host).unwrap().is_clean());

        // Second run at a later timestamp emits zero actions.
        let (mut second_out, second_stdout, _) = captured(true);
        let second_exit = run_with_host(
            &spec,
            &mut host,
            ReconcileOptions::default(),
            false,
            1_800_000_999,
            &mut second_out,
        )
        .unwrap();
        assert_eq!(second_exit, Exit::Ok);
        let second_json: serde_json::Value = serde_json::from_str(&second_stdout.text()).unwrap();
        assert_eq!(second_json["alreadyInstalled"], true);
        assert_eq!(second_json["actionsPlanned"], 0);
        assert_eq!(second_json["actionsApplied"], 0);
    }

    #[test]
    fn os_host_install_retires_generic_legacy_unit() {
        let dir = tempfile::tempdir().unwrap();
        let spec = test_spec(dir.path(), vec!["legacy-daemon.service".to_owned()]);
        let legacy_unit = spec.hooks.legacy_units[0].unit_path.clone().unwrap();
        let mut host = OsHost::filesystem_only();
        apply_plan(
            &mut host,
            &[opensecond_install::Action::WriteFile {
                path: legacy_unit.clone(),
                content: FileContent::inline(b"[Unit]\nDescription=Legacy\n"),
                mode: FileMode::Regular,
                sha256: opensecond_install::ContentHash::of(b"[Unit]\nDescription=Legacy\n"),
                description: "legacy unit".to_owned(),
            }],
        )
        .unwrap();
        assert!(host.exists(&legacy_unit));

        let (mut out, _, _) = captured(false);
        let exit = run_with_host(
            &spec,
            &mut host,
            ReconcileOptions::default(),
            false,
            1_800_000_000,
            &mut out,
        )
        .unwrap();
        assert_eq!(exit, Exit::Ok);
        assert!(!host.exists(&legacy_unit));
    }
}
