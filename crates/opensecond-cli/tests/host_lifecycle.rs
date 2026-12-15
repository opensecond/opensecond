//! Compiled-binary end-to-end tests for `opensecond install`, `opensecond doctor --host`,
//! `opensecond uninstall`, and `opensecond migrate`.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "integration test helpers: assertion failures abort the test directly"
)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

struct Cli {
    home: tempfile::TempDir,
    config: tempfile::TempDir,
}

impl Cli {
    fn new() -> Self {
        Self {
            home: tempfile::tempdir().unwrap(),
            config: tempfile::tempdir().unwrap(),
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_opensecond"))
            .args(args)
            .env("HOME", self.home.path())
            .env("OPENSECOND_CONFIG_DIR", self.config.path())
            .env("NO_COLOR", "1")
            .env_remove("OPENSECOND_SERVER")
            .env_remove("OPENSECOND_STATE_DIR")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn json(&self, args: &[&str], expected_code: i32) -> Value {
        let mut full = args.to_vec();
        full.push("--json");
        let output = self.run(&full);
        assert_eq!(
            output.status.code(),
            Some(expected_code),
            "opensecond {full:?}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap_or_else(|err| {
            panic!(
                "invalid JSON from opensecond {full:?} ({err}): {}",
                String::from_utf8_lossy(&output.stdout)
            )
        })
    }
}

struct Planes {
    _root: tempfile::TempDir,
    bin_dir: PathBuf,
    data_dir: PathBuf,
    config_dir: PathBuf,
    state_dir: PathBuf,
    cache_dir: PathBuf,
    unit_dir: PathBuf,
}

impl Planes {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let p = root.path();
        Self {
            bin_dir: p.join("bin"),
            data_dir: p.join("data"),
            config_dir: p.join("config"),
            state_dir: p.join("state"),
            cache_dir: p.join("cache"),
            unit_dir: p.join("units"),
            _root: root,
        }
    }

    fn layout_flags<'a>(&'a self, out: &mut Vec<&'a str>) {
        out.extend([
            "--bin-dir",
            self.bin_dir.to_str().unwrap(),
            "--data-dir",
            self.data_dir.to_str().unwrap(),
            "--config-dir",
            self.config_dir.to_str().unwrap(),
            "--state-dir",
            self.state_dir.to_str().unwrap(),
            "--cache-dir",
            self.cache_dir.to_str().unwrap(),
            "--unit-dir",
            self.unit_dir.to_str().unwrap(),
            "--no-service",
            "--no-shim",
        ]);
    }
}

fn cli_exe_name() -> &'static str {
    if cfg!(windows) {
        "opensecond.exe"
    } else {
        "opensecond"
    }
}

fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn install_doctor_drift_and_uninstall_round_trip() {
    let cli = Cli::new();
    let planes = Planes::new();

    // 1. Dry-run previews actions without creating the receipt or binary.
    let mut dry_args = vec!["install", "--dry-run"];
    planes.layout_flags(&mut dry_args);
    let dry = cli.json(&dry_args, 0);
    assert_eq!(dry["dryRun"], true);
    assert!(dry["actionsPlanned"].as_u64().unwrap() > 0);
    assert_eq!(dry["actionsApplied"], 0);
    assert!(!planes.state_dir.join("install-receipt.json").exists());
    assert!(!planes.bin_dir.join(cli_exe_name()).exists());

    // 2. Real install materializes binary, state dirs, and install-receipt.json.
    let mut install_args = vec!["install"];
    planes.layout_flags(&mut install_args);
    let installed = cli.json(&install_args, 0);
    assert_eq!(installed["dryRun"], false);
    assert_eq!(installed["alreadyInstalled"], false);
    assert_eq!(installed["actionsPlanned"], installed["actionsApplied"]);
    let installed_bin = planes.bin_dir.join(cli_exe_name());
    assert!(installed_bin.is_file());
    assert!(planes.state_dir.join("install-receipt.json").is_file());

    // 3. Doctor --host passes cleanly.
    let doc_ok = cli.json(
        &["doctor", "--host", "--state-dir", s(&planes.state_dir)],
        0,
    );
    assert_eq!(doc_ok["ok"], true);
    assert_eq!(doc_ok["failed"], 0);
    assert_eq!(doc_ok["checks"][0]["area"], "host");
    assert_eq!(doc_ok["checks"][0]["verdict"], "ok");

    // 4. Second install is idempotent (0 actions).
    let second = cli.json(&install_args, 0);
    assert_eq!(second["alreadyInstalled"], true);
    assert_eq!(second["actionsPlanned"], 0);
    assert_eq!(second["actionsApplied"], 0);

    // 5. Tampering with the managed binary causes doctor --host to flag drift and exit 1.
    std::fs::write(&installed_bin, b"tampered-bytes").unwrap();
    let doc_drift = cli.json(
        &["doctor", "--host", "--state-dir", s(&planes.state_dir)],
        1,
    );
    assert_eq!(doc_drift["ok"], false);
    assert!(
        doc_drift["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["kind"]["kind"] == "drifted_file")
    );

    // 6. Seed user state file in Plane 3 and uninstall (default KeepData): binary & receipt gone, file intact.
    let user_key_path = planes.data_dir.join("identity.key");
    std::fs::write(&user_key_path, b"example-user-data").unwrap();
    let keep = cli.json(&["uninstall", "--state-dir", s(&planes.state_dir)], 0);
    assert_eq!(keep["mode"], "keep_data");
    assert!(!installed_bin.exists());
    assert!(!planes.state_dir.join("install-receipt.json").exists());
    assert_eq!(std::fs::read(&user_key_path).unwrap(), b"example-user-data");

    // 7. Reinstall then uninstall --purge-data removes Plane 3 directories too.
    cli.json(&install_args, 0);
    let purge = cli.json(
        &[
            "uninstall",
            "--purge-data",
            "--state-dir",
            s(&planes.state_dir),
        ],
        0,
    );
    assert_eq!(purge["mode"], "purge_all");
    assert!(!planes.data_dir.exists());
    assert!(!planes.state_dir.exists());
}

#[test]
fn migrate_copies_legacy_state_and_is_idempotent() {
    let cli = Cli::new();
    let planes = Planes::new();
    let legacy = tempfile::tempdir().unwrap();
    let legacy_data = legacy.path().join("data");
    std::fs::create_dir_all(&legacy_data).unwrap();
    std::fs::write(legacy_data.join("identity.key"), b"migrate-payload").unwrap();

    let mut migrate_args = vec!["migrate", "--from", s(legacy.path())];
    planes.layout_flags(&mut migrate_args);

    let first = cli.json(&migrate_args, 0);
    assert_eq!(first["status"], "completed");
    assert_eq!(
        std::fs::read(planes.data_dir.join("identity.key")).unwrap(),
        b"migrate-payload"
    );
    assert_eq!(
        std::fs::read(legacy_data.join("identity.key")).unwrap(),
        b"migrate-payload"
    );

    let second = cli.json(&migrate_args, 0);
    assert_eq!(second["status"], "already_completed");
    assert_eq!(second["alreadyCompleted"], true);
    assert_eq!(second["actionsApplied"], 0);
}

#[cfg(unix)]
#[test]
fn native_messaging_manifest_install_doctor_and_uninstall() {
    let cli = Cli::new();
    let planes = Planes::new();
    let mut args = vec![
        "install",
        "--native-messaging-origin",
        "chrome-extension://knldjmfmopnpolahpmmgbagdohdnhkik/",
        "--browser",
        "chrome",
    ];
    planes.layout_flags(&mut args);

    let res = cli.json(&args, 0);
    assert_eq!(res["alreadyInstalled"], false);

    let doc = cli.json(
        &["doctor", "--host", "--state-dir", s(&planes.state_dir)],
        0,
    );
    assert_eq!(doc["ok"], true);

    let manifest = if cfg!(target_os = "macos") {
        cli.home
            .path()
            .join("Library/Application Support/Google/Chrome/NativeMessagingHosts/dev.opensecond.host.json")
    } else {
        cli.home
            .path()
            .join(".config/google-chrome/NativeMessagingHosts/dev.opensecond.host.json")
    };
    assert!(manifest.is_file());

    // Mutate manifest and verify host doctor flags drift.
    std::fs::write(&manifest, b"{}").unwrap();
    let drifted = cli.json(
        &["doctor", "--host", "--state-dir", s(&planes.state_dir)],
        1,
    );
    assert_eq!(drifted["ok"], false);

    cli.json(&["uninstall", "--state-dir", s(&planes.state_dir)], 0);
    assert!(!manifest.exists());
}

#[test]
fn doctor_host_reports_vault_posture_for_plaintext_secrets_vs_isolated_boundary() {
    use std::collections::BTreeSet;

    use opensecond_vault::{HostPosture, IsolationBoundary};

    let cli = Cli::new();
    let planes = Planes::new();
    let mut install_args = vec!["install"];
    planes.layout_flags(&mut install_args);
    cli.json(&install_args, 0);

    // Seed a plaintext secret file in Plane 3 data_dir/secrets.
    let secrets_dir = planes.data_dir.join("secrets");
    std::fs::create_dir_all(&secrets_dir).unwrap();
    let secret_sentinel = "cli-e2e-sentinel-value-do-not-print-54321";
    let secret_file = secrets_dir.join("slack-bot-token");
    std::fs::write(&secret_file, secret_sentinel).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&secrets_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&secret_file, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    let doc_plain = cli.json(
        &["doctor", "--host", "--state-dir", s(&planes.state_dir)],
        0,
    );
    let doc_plain_str = serde_json::to_string(&doc_plain).unwrap();
    assert!(!doc_plain_str.contains(secret_sentinel));
    assert_eq!(doc_plain["ok"], true);
    assert_eq!(doc_plain["vaultPosture"]["overall_risk"], "Critical");
    assert_eq!(doc_plain["vaultPosture"]["privilege_separated"], false);
    assert!(
        doc_plain["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["area"] == "vault" && c["verdict"] == "warn")
    );

    // Explicit --secrets-dir also audits arbitrary directories cleanly.
    let extra_secrets = tempfile::tempdir().unwrap();
    std::fs::write(extra_secrets.path().join("anthropic-key"), secret_sentinel).unwrap();
    let doc_explicit = cli.json(
        &[
            "doctor",
            "--host",
            "--state-dir",
            s(&planes.state_dir),
            "--secrets-dir",
            s(extra_secrets.path()),
        ],
        0,
    );
    assert!(
        !serde_json::to_string(&doc_explicit)
            .unwrap()
            .contains(secret_sentinel)
    );
    assert_eq!(doc_explicit["vaultPosture"]["overall_risk"], "Critical");

    // Once plaintext files are removed and an isolated OS boundary is declared, doctor reports Low risk.
    std::fs::remove_dir_all(&secrets_dir).unwrap();
    let isolated = HostPosture {
        boundary: IsolationBoundary::LinuxSystemdCreds {
            service_user: "opensecond-vault".to_owned(),
            socket_path: "/run/opensecond/vault.sock".to_owned(),
            creds_dir: "/etc/credstore.encrypted".to_owned(),
        },
        vault_uid: 991,
        sibling_agent_uids: BTreeSet::from([1000]),
        secrets_in_env: false,
        broker_enforced: true,
        core_dumps_disabled: true,
    };
    std::fs::write(
        planes.state_dir.join("vault-posture.json"),
        serde_json::to_vec(&isolated).unwrap(),
    )
    .unwrap();

    let doc_iso = cli.json(
        &["doctor", "--host", "--state-dir", s(&planes.state_dir)],
        0,
    );
    assert_eq!(doc_iso["ok"], true);
    assert_eq!(doc_iso["warnings"], 0);
    assert_eq!(doc_iso["vaultPosture"]["overall_risk"], "Low");
    assert_eq!(doc_iso["vaultPosture"]["privilege_separated"], true);
    assert!(
        doc_iso["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["area"] == "vault" && c["verdict"] == "ok")
    );
}
