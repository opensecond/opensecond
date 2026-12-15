//! `opensecond uninstall`: receipt-driven reverse teardown preserving Plane 3 user data and
//! secrets by default (`KeepData`), or purging all Plane 3 directories with `--purge-data`.

use opensecond_install::adapters::os::OsHost;
use opensecond_install::{
    HostExecutor, HostPath, Platform, UninstallMode, apply_plan, plan_uninstall_from_path,
};

use crate::args::UninstallArgs;
use crate::exit::{CliError, Exit};
use crate::host_install::{HostEnv, describe_action, map_uninstall_error, resolve_receipt_path};
use crate::output::{Out, Tone};

/// `opensecond uninstall`.
pub(crate) fn run(args: &UninstallArgs, out: &mut Out) -> Result<Exit, CliError> {
    let mut host = OsHost::new();
    let receipt_path = resolve_receipt_path(
        Platform::current(),
        &HostEnv::from_system(),
        args.state_dir.as_deref(),
    )?;
    let mode = if args.purge_data {
        UninstallMode::PurgeAll
    } else {
        UninstallMode::KeepData
    };
    run_with_host(&receipt_path, mode, args.dry_run, &mut host, out)
}

/// Plans or applies receipt-driven reverse teardown against `host`.
pub(crate) fn run_with_host<H: HostExecutor>(
    receipt_path: &HostPath,
    mode: UninstallMode,
    dry_run: bool,
    host: &mut H,
    out: &mut Out,
) -> Result<Exit, CliError> {
    let plan = plan_uninstall_from_path(receipt_path, host, mode)
        .map_err(|err| map_uninstall_error(&err))?;
    let planned = plan.len();

    let applied = if dry_run || plan.is_empty() {
        0
    } else {
        apply_plan(host, &plan.actions)
            .map_err(|err| CliError::failed(format!("failed applying uninstall action: {err}")))?
            .actions_applied
    };

    if out.json() {
        out.value(&serde_json::json!({
            "dryRun": dry_run,
            "mode": plan.mode,
            "actionsPlanned": planned,
            "actionsApplied": applied,
            "receiptPath": receipt_path,
            "preservedDirs": plan.preserved_dirs,
            "purgedDirs": plan.purged_dirs,
            "actions": plan.actions,
        }))?;
        return Ok(Exit::Ok);
    }

    let heading = if dry_run {
        format!("Dry run: {planned} teardown action(s) planned:")
    } else {
        format!(
            "{} Uninstalled OpenSecond ({applied} action(s) applied):",
            out.paint(Tone::Good, "ok")
        )
    };
    out.line(&heading)?;
    for action in &plan.actions {
        out.line(&format!("  - {}", describe_action(action)))?;
    }
    if !plan.preserved_dirs.is_empty() {
        out.line("Preserved user data directories:")?;
        for dir in &plan.preserved_dirs {
            out.line(&format!("  - {dir}"))?;
        }
    }
    if !plan.purged_dirs.is_empty() {
        out.line("Purged user state directories:")?;
        for dir in &plan.purged_dirs {
            out.line(&format!("  - {dir}"))?;
        }
    }
    Ok(Exit::Ok)
}

#[cfg(test)]
mod tests {
    use opensecond_install::adapters::os::OsHost;
    use opensecond_install::{
        Action, ContentHash, FileContent, FileMode, HostView as _, reconcile,
    };

    use super::*;
    use crate::host_install::{AppSpecRequest, HostLayout, LayoutOverrides, build_app_spec};
    use crate::output::tests::captured;

    fn install_fixture(root: &std::path::Path, host: &mut OsHost) -> opensecond_install::AppSpec {
        let layout = HostLayout::resolve(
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
        .unwrap();
        let spec = build_app_spec(&AppSpecRequest {
            version: "0.1.0".to_owned(),
            layout,
            cli_content: FileContent::inline(b"#!/bin/sh\necho opensecond\n"),
            server_content: None,
            include_service: true,
            native_messaging_origins: Vec::new(),
            native_messaging_firefox_ids: Vec::new(),
            native_messaging_browsers: Vec::new(),
            retire_units: Vec::new(),
        })
        .unwrap();
        let plan = reconcile(&spec, host, 1_800_000_000).unwrap();
        apply_plan(host, &plan.actions).unwrap();

        let secret_path = spec.state.data_dir.join("secret.key").unwrap();
        let secret_bytes = b"example-user-secret";
        apply_plan(
            host,
            &[Action::WriteFile {
                path: secret_path,
                content: FileContent::inline(secret_bytes),
                mode: FileMode::Private,
                sha256: ContentHash::of(secret_bytes),
                description: "user secret".to_owned(),
            }],
        )
        .unwrap();
        spec
    }

    #[test]
    fn uninstall_keeps_data_by_default_and_purges_when_requested() {
        let dir = tempfile::tempdir().unwrap();
        let mut host = OsHost::filesystem_only();
        let spec = install_fixture(dir.path(), &mut host);
        let secret_path = spec.state.data_dir.join("secret.key").unwrap();
        let bin_path = spec
            .binaries
            .bin_dir
            .join(&crate::host_install::exe_name(spec.platform, "opensecond"))
            .unwrap();

        // Dry run touches nothing.
        let (mut dry_out, dry_stdout, _) = captured(true);
        let dry_exit = run_with_host(
            &spec.receipt_path,
            UninstallMode::KeepData,
            true,
            &mut host,
            &mut dry_out,
        )
        .unwrap();
        assert_eq!(dry_exit, Exit::Ok);
        let dry_json: serde_json::Value = serde_json::from_str(&dry_stdout.text()).unwrap();
        assert_eq!(dry_json["mode"], "keep_data");
        assert!(host.exists(&bin_path));
        assert!(host.exists(&spec.receipt_path));

        // KeepData removes binaries, OS hooks, and receipt while keeping Plane 3 data intact.
        let (mut keep_out, keep_stdout, _) = captured(true);
        let keep_exit = run_with_host(
            &spec.receipt_path,
            UninstallMode::KeepData,
            false,
            &mut host,
            &mut keep_out,
        )
        .unwrap();
        assert_eq!(keep_exit, Exit::Ok);
        let keep_json: serde_json::Value = serde_json::from_str(&keep_stdout.text()).unwrap();
        assert_eq!(keep_json["mode"], "keep_data");
        assert_ne!(keep_json["preservedDirs"].as_array().unwrap().len(), 0);
        assert_eq!(keep_json["purgedDirs"].as_array().unwrap().len(), 0);
        assert!(!host.exists(&bin_path));
        assert!(!host.exists(&spec.receipt_path));
        assert_eq!(
            host.read_file(&secret_path).unwrap().as_deref(),
            Some(b"example-user-secret".as_slice())
        );

        // Reinstall and verify PurgeAll deletes Plane 3 directories too.
        let reinstall = reconcile(&spec, &host, 1_800_000_100).unwrap();
        apply_plan(&mut host, &reinstall.actions).unwrap();

        let (mut purge_out, purge_stdout, _) = captured(true);
        let purge_exit = run_with_host(
            &spec.receipt_path,
            UninstallMode::PurgeAll,
            false,
            &mut host,
            &mut purge_out,
        )
        .unwrap();
        assert_eq!(purge_exit, Exit::Ok);
        let purge_json: serde_json::Value = serde_json::from_str(&purge_stdout.text()).unwrap();
        assert_eq!(purge_json["mode"], "purge_all");
        assert_eq!(purge_json["preservedDirs"].as_array().unwrap().len(), 0);
        assert_ne!(purge_json["purgedDirs"].as_array().unwrap().len(), 0);
        assert!(!host.exists(&spec.state.data_dir));
        assert!(!host.exists(&spec.state.state_dir));
    }

    #[test]
    fn uninstall_returns_not_found_when_receipt_missing() {
        let dir = tempfile::tempdir().unwrap();
        let mut host = OsHost::filesystem_only();
        let missing = HostPath::from_std_path(&dir.path().join("install-receipt.json")).unwrap();
        let (mut out, _, _) = captured(false);
        let err = run_with_host(
            &missing,
            UninstallMode::KeepData,
            false,
            &mut host,
            &mut out,
        )
        .unwrap_err();
        assert_eq!(err.exit(), Exit::NotFound);
    }
}
