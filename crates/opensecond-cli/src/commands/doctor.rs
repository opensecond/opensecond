//! `opensecond doctor`: checks the server, the sign-in, the huts and runners, the accounts and
//! their limits, the browser extension, the clock and TLS, and says how to fix each problem.
//!
//! It exits 0 when nothing failed (warnings are fine) and 1 when something did.

use std::collections::BTreeSet;
use std::net::IpAddr;
use std::time::{Duration, Instant, SystemTime};

use opensecond_api::auth::AuthMode;
use opensecond_api::ids::RoomId;
use opensecond_api::machines::{MachineState, WarningLevel};
use opensecond_api::state::State;
use opensecond_install::adapters::os::OsHost;
use opensecond_install::{
    Diagnostic, DiagnosticKind, DoctorReport, HostPath, HostView, Platform, Severity,
};
use opensecond_vault::{
    FindingCode, HostPosture, IsolationBoundary, PostureFinding, PostureReport, RiskLevel,
    audit_posture,
};
use serde::Serialize;

use crate::args::{DoctorArgs, Global};
use crate::connect::Connector;
use crate::exit::{CliError, Exit, looks_like_tls};
use crate::host_install::{
    HostEnv, VAULT_POSTURE_FILENAME, diagnose_host, load_install_receipt, resolve_host_path,
    resolve_receipt_path,
};
use crate::hut::Hut;
use crate::output::{Out, Tone};
use crate::when;

/// How long the server gets to answer.
const REACH: Duration = Duration::from_secs(5);

/// A clock this far from the server's is worth a warning.
const SKEW_WARN: Duration = Duration::from_secs(60);

/// A clock this far off breaks sign-in: tokens look expired, or not yet valid.
const SKEW_FAIL: Duration = Duration::from_secs(300);

/// How a check came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Verdict {
    /// Fine.
    Ok,
    /// Works, but look at it.
    Warn,
    /// Broken.
    Fail,
    /// Not checked (something it needs failed first).
    Skip,
}

/// One check.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Check {
    /// What was checked: `server`, `tls`, `clock`, `sign-in`, `huts`, `accounts`, `extension`.
    pub(crate) area: &'static str,
    /// How it came out.
    pub(crate) verdict: Verdict,
    /// What was found.
    pub(crate) what: String,
    /// How to fix it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) fix: Option<String>,
}

impl Check {
    fn new(area: &'static str, verdict: Verdict, what: impl Into<String>) -> Self {
        Self {
            area,
            verdict,
            what: what.into(),
            fix: None,
        }
    }

    fn fix(mut self, fix: impl Into<String>) -> Self {
        self.fix = Some(fix.into());
        self
    }
}

/// `opensecond doctor`.
pub(crate) fn run(
    connector: &Connector,
    global: &Global,
    args: &DoctorArgs,
    out: &mut Out,
) -> Result<Exit, CliError> {
    if args.host || args.state_dir.is_some() || args.secrets_dir.is_some() {
        let receipt_path = resolve_receipt_path(
            Platform::current(),
            &HostEnv::from_system(),
            args.state_dir.as_deref(),
        )?;
        let explicit_secrets_dir = args
            .secrets_dir
            .as_deref()
            .map(resolve_host_path)
            .transpose()?;
        let host = OsHost::new();
        if let Some(secrets_dir) = explicit_secrets_dir {
            return run_host_with_options(&receipt_path, Some(&secrets_dir), None, &host, out);
        }
        return run_host(&receipt_path, &host, out);
    }

    let config = connector.config()?;
    let mut checks = match Connector::server(global, &config) {
        Ok(server) => {
            let hut = connector.look(&server, connector.kept_for(&server, &config))?;
            examine(&*hut, SystemTime::now())
        }
        Err(_) => vec![
            Check::new(
                "sign-in",
                Verdict::Fail,
                "No server is set up on this computer.",
            )
            .fix("Run `opensecond login`."),
        ],
    };

    let isolated_config =
        std::env::var_os(crate::config::CONFIG_DIR_VAR).is_some_and(|val| !val.is_empty());
    let explicit_state =
        std::env::var_os(crate::host_install::STATE_DIR_VAR).is_some_and(|val| !val.is_empty());
    if (!isolated_config || explicit_state)
        && let Ok(receipt_path) =
            resolve_receipt_path(Platform::current(), &HostEnv::from_system(), None)
    {
        let host = OsHost::new();
        if host.exists(&receipt_path) {
            let report = diagnose_host(&receipt_path, &host)?;
            checks.extend(checks_from_host_report(&receipt_path, &report));
        }
    }

    show(&checks, out)?;
    Ok(
        if checks.iter().any(|check| check.verdict == Verdict::Fail) {
            Exit::Failed
        } else {
            Exit::Ok
        },
    )
}

/// JSON payload emitted by `opensecond doctor --host --json`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct HostDoctorJson<'a> {
    ok: bool,
    failed: usize,
    warnings: usize,
    checks: &'a [Check],
    receipt_path: &'a HostPath,
    diagnostics: &'a [Diagnostic],
    #[serde(skip_serializing_if = "Option::is_none")]
    vault_posture: Option<&'a PostureReport>,
}

/// Runs local receipt-driven host lifecycle diagnostics against `host`.
pub(crate) fn run_host(
    receipt_path: &HostPath,
    host: &impl HostView,
    out: &mut Out,
) -> Result<Exit, CliError> {
    run_host_with_options(receipt_path, None, None, host, out)
}

/// Runs local receipt-driven host diagnostics with an optional explicit [`HostPosture`] snapshot.
#[cfg(test)]
pub(crate) fn run_host_with_posture(
    receipt_path: &HostPath,
    host: &impl HostView,
    posture_override: Option<&HostPosture>,
    out: &mut Out,
) -> Result<Exit, CliError> {
    run_host_with_options(receipt_path, None, posture_override, host, out)
}

fn run_host_with_options(
    receipt_path: &HostPath,
    explicit_secrets_dir: Option<&HostPath>,
    posture_override: Option<&HostPosture>,
    host: &impl HostView,
    out: &mut Out,
) -> Result<Exit, CliError> {
    let report = diagnose_host(receipt_path, host)?;
    let mut checks = checks_from_host_report(receipt_path, &report);
    let vault_outcome = if let Some(posture) = posture_override {
        Some(Ok(audit_posture(posture)))
    } else {
        inspect_host_vault_posture(receipt_path, explicit_secrets_dir, host)
    };
    let vault_posture = match vault_outcome {
        Some(Ok(posture_report)) => {
            checks.extend(checks_from_vault_posture(&posture_report));
            Some(posture_report)
        }
        Some(Err(warn_check)) => {
            checks.push(warn_check);
            None
        }
        None => None,
    };

    if out.json() {
        let fails = checks.iter().filter(|c| c.verdict == Verdict::Fail).count();
        let warns = checks.iter().filter(|c| c.verdict == Verdict::Warn).count();
        let payload = HostDoctorJson {
            ok: fails == 0,
            failed: fails,
            warnings: warns,
            checks: &checks,
            receipt_path,
            diagnostics: &report.diagnostics,
            vault_posture: vault_posture.as_ref(),
        };
        out.value(&payload)?;
    } else {
        show(&checks, out)?;
    }

    Ok(if report.is_healthy() {
        Exit::Ok
    } else {
        Exit::Failed
    })
}

/// Audits the host's secrets custody posture via `opensecond_vault::audit_posture` without ever reading
/// secret file contents.
fn inspect_host_vault_posture(
    receipt_path: &HostPath,
    explicit_secrets_dir: Option<&HostPath>,
    host: &impl HostView,
) -> Option<Result<PostureReport, Check>> {
    let receipt = load_install_receipt(receipt_path, host);
    let mut secret_dirs = Vec::new();
    if let Some(dir) = explicit_secrets_dir {
        secret_dirs.push(dir.clone());
    }
    if let Some(receipt) = &receipt {
        if let Ok(data_secrets) = receipt.state_dirs.data_dir.join("secrets") {
            secret_dirs.push(data_secrets);
        }
        if let Ok(state_secrets) = receipt.state_dirs.state_dir.join("secrets") {
            secret_dirs.push(state_secrets);
        }
    }

    let current_uid = current_os_uid();
    for dir in secret_dirs {
        if !dir_has_plaintext_secret_files(&dir, host) {
            continue;
        }
        let dir_uid = path_owner_uid(&dir).unwrap_or(current_uid);
        if dir_uid == current_uid {
            let posture = HostPosture {
                boundary: IsolationBoundary::SameUidPlaintextFiles {
                    dir: dir.as_str().to_owned(),
                },
                vault_uid: dir_uid,
                sibling_agent_uids: BTreeSet::from([current_uid]),
                secrets_in_env: false,
                broker_enforced: false,
                core_dumps_disabled: false,
            };
            return Some(Ok(audit_posture(&posture)));
        }
    }

    let mut posture_paths = Vec::new();
    if let Some(receipt) = &receipt {
        if let Ok(path) = receipt.state_dirs.state_dir.join(VAULT_POSTURE_FILENAME) {
            posture_paths.push(path);
        }
        if let Ok(path) = receipt.state_dirs.config_dir.join(VAULT_POSTURE_FILENAME) {
            posture_paths.push(path);
        }
    } else if let Some(parent) = receipt_path.parent()
        && let Ok(path) = parent.join(VAULT_POSTURE_FILENAME)
    {
        posture_paths.push(path);
    }

    for path in posture_paths {
        if let Ok(Some(bytes)) = host.read_file(&path) {
            match serde_json::from_slice::<HostPosture>(&bytes) {
                Ok(posture) => return Some(Ok(audit_posture(&posture))),
                Err(err) => {
                    return Some(Err(Check::new(
                        "vault",
                        Verdict::Warn,
                        format!("Could not parse vault posture manifest `{path}`: {err}"),
                    )
                    .fix(
                        "Write a valid `opensecond_vault::HostPosture` JSON document or remove the corrupt file.",
                    )));
                }
            }
        }
    }

    None
}

fn dir_has_plaintext_secret_files(dir: &HostPath, host: &impl HostView) -> bool {
    if !host.is_dir(dir) {
        return false;
    }
    let Ok(entries) = host.list_dir(dir) else {
        return false;
    };
    entries.iter().any(|entry| {
        let Some(name) = entry.file_name() else {
            return false;
        };
        if name.starts_with('.') || name == VAULT_POSTURE_FILENAME {
            return false;
        }
        !host.is_dir(entry) && host.exists(entry)
    })
}

fn current_os_uid() -> u32 {
    #[cfg(unix)]
    {
        rustix::process::getuid().as_raw()
    }
    #[cfg(not(unix))]
    {
        0
    }
}

fn path_owner_uid(path: &HostPath) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        std::fs::metadata(path.as_str()).ok().map(|meta| meta.uid())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// Maps a `opensecond_vault::PostureReport` into non-secret CLI `Check` items.
pub(crate) fn checks_from_vault_posture(report: &PostureReport) -> Vec<Check> {
    if report.findings.is_empty() {
        if report.privilege_separated {
            return vec![Check::new(
                "vault",
                Verdict::Ok,
                "Secret custody is privilege-separated (Low risk; non-exportable broker enforced).",
            )];
        }
        return vec![
            Check::new(
                "vault",
                Verdict::Warn,
                format!(
                    "[{}] Host secret custody is not privilege-separated.",
                    risk_label(report.overall_risk)
                ),
            )
            .fix(
                "Isolate secret custody behind an OS privilege boundary and enforce non-exportable credential brokering.",
            ),
        ];
    }

    report
        .findings
        .iter()
        .map(|finding| {
            Check::new(
                "vault",
                Verdict::Warn,
                format!("[{}] {}", risk_label(finding.risk), finding.summary),
            )
            .fix(fix_for_vault_finding(finding))
        })
        .collect()
}

const fn risk_label(risk: RiskLevel) -> &'static str {
    match risk {
        RiskLevel::Low => "Low",
        RiskLevel::Medium => "Medium",
        RiskLevel::High => "High",
        RiskLevel::Critical => "Critical",
    }
}

fn fix_for_vault_finding(finding: &PostureFinding) -> String {
    match finding.code {
        FindingCode::SameUidPlaintextExposure => {
            "Move secrets to an isolated service user with systemd LoadCredentialEncrypted= (Linux), \
             macOS Keychain ACL / Secure Enclave (macOS), or DPAPI + AppContainer (Windows), and \
             issue only os_cap_... broker tokens to coding assistants."
                .to_owned()
        }
        _ => finding.remediation.clone(),
    }
}

/// Maps a `opensecond_install::DoctorReport` into CLI `Check` items.
pub(crate) fn checks_from_host_report(
    receipt_path: &HostPath,
    report: &DoctorReport,
) -> Vec<Check> {
    if report.is_clean() {
        return vec![Check::new(
            "host",
            Verdict::Ok,
            format!("Host installation matches receipt `{receipt_path}`."),
        )];
    }

    report
        .diagnostics
        .iter()
        .map(|diag| {
            let verdict = match diag.severity {
                Severity::Error => Verdict::Fail,
                Severity::Warning => Verdict::Warn,
                Severity::Info => Verdict::Ok,
            };
            Check::new("host", verdict, diag.message.clone()).fix(fix_for_diagnostic(&diag.kind))
        })
        .collect()
}

fn fix_for_diagnostic(kind: &DiagnosticKind) -> &'static str {
    match kind {
        DiagnosticKind::MissingReceipt { .. } => {
            "Run `opensecond install` or pass `--state-dir <DIR>`."
        }
        DiagnosticKind::CorruptReceipt { .. } => {
            "Run `opensecond install --overwrite` to regenerate `install-receipt.json`."
        }
        DiagnosticKind::UnmanagedPathConflict { .. } => {
            "Run `opensecond install --overwrite` to adopt conflicting paths, or move them aside."
        }
        DiagnosticKind::OrphanedLegacyUnit { .. } | DiagnosticKind::OrphanedLegacyPath { .. } => {
            "Run `opensecond install --retire-unit <UNIT>` to retire leftover legacy hooks."
        }
        DiagnosticKind::MissingFile { .. }
        | DiagnosticKind::DriftedFile { .. }
        | DiagnosticKind::DriftedMode { .. }
        | DiagnosticKind::MissingUnit { .. }
        | DiagnosticKind::ServiceNotEnabled { .. }
        | DiagnosticKind::ServiceNotRunning { .. }
        | DiagnosticKind::BrokenSymlink { .. }
        | DiagnosticKind::MissingNativeMessaging { .. }
        | DiagnosticKind::MissingStateDir { .. } => {
            "Run `opensecond install` to reconcile the host back to its declared state."
        }
    }
}

/// Every check, against `hut`, with `now` this computer's clock.
pub(crate) fn examine(hut: &dyn Hut, now: SystemTime) -> Vec<Check> {
    let server = hut.address();
    let mut checks = Vec::new();
    let started = Instant::now();
    let reached = hut.health(REACH);
    let took = started.elapsed().as_millis();
    match &reached {
        Ok(_) => checks.push(Check::new(
            "server",
            Verdict::Ok,
            format!("{server} answers ({took} ms)."),
        )),
        Err(error) => {
            let words = error.to_string();
            if looks_like_tls(&words) {
                checks.push(
                    Check::new(
                        "tls",
                        Verdict::Fail,
                        format!("TLS to {server} fails: {words}"),
                    )
                    .fix(
                        "The server's certificate isn't trusted here (self-signed, expired, or \
                             for another name). Give it a certificate from a public authority, or \
                             reach it over a private network by its own address.",
                    ),
                );
            } else {
                checks.push(
                    Check::new(
                        "server",
                        Verdict::Fail,
                        format!("{server} doesn't answer: {words}"),
                    )
                    .fix(
                        "Check the address (`opensecond status`), that the server runs \
                             (`opensecond-server serve` on its computer), and that this computer \
                             reaches it (VPN, firewall).",
                    ),
                );
            }
            for area in ["clock", "sign-in", "huts", "accounts", "extension"] {
                checks.push(Check::new(area, Verdict::Skip, "The server didn't answer."));
            }
            return checks;
        }
    }
    checks.push(tls(&server));
    checks.push(clock(hut, now));
    let signed_in = match hut.auth_status() {
        Ok(auth) if auth.signed_in => {
            let mode = if auth.info.mode == AuthMode::Report {
                Check::new(
                    "sign-in",
                    Verdict::Warn,
                    "Signed in, but the server lets requests in without a session (report mode).",
                )
                .fix("Run the server with `--auth-mode enforce` once every device is paired.")
            } else {
                Check::new("sign-in", Verdict::Ok, "This computer is signed in.")
            };
            checks.push(mode);
            true
        }
        Ok(_) => {
            checks.push(
                Check::new("sign-in", Verdict::Fail, "This computer isn't signed in.")
                    .fix("Run `opensecond login`."),
            );
            false
        }
        Err(error) => {
            checks.push(Check::new(
                "sign-in",
                Verdict::Fail,
                format!("The sign-in check failed: {error}"),
            ));
            false
        }
    };
    if !signed_in {
        for area in ["huts", "accounts", "extension"] {
            checks.push(Check::new(area, Verdict::Skip, "Not signed in."));
        }
        return checks;
    }
    checks.extend(huts(hut, now));
    match hut.state(RoomId::MAIN) {
        Ok(state) => {
            checks.extend(runners(&state));
            checks.extend(accounts(&state, now));
            checks.extend(extension(&state, now));
        }
        Err(error) => checks.push(Check::new(
            "accounts",
            Verdict::Fail,
            format!("The server's state didn't load: {error}"),
        )),
    }
    checks
}

/// Whether the address is encrypted, or on a network of its own.
fn tls(server: &str) -> Check {
    if server.starts_with("https://") {
        return Check::new(
            "tls",
            Verdict::Ok,
            "HTTPS, with a certificate this computer trusts.",
        );
    }
    let host = server
        .trim_start_matches("http://")
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    let host = match host.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => host,
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let private = host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| match ip {
            IpAddr::V4(ip) => {
                let [a, b, ..] = ip.octets();
                ip.is_loopback()
                    || ip.is_private()
                    || ip.is_link_local()
                    || (a == 100 && (64..128).contains(&b))
            }
            IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
        });
    if private {
        Check::new(
            "tls",
            Verdict::Ok,
            "Plain HTTP, to this computer or a private network.",
        )
    } else {
        Check::new(
            "tls",
            Verdict::Warn,
            "Plain HTTP over a network that may not be yours: tokens and chats travel unencrypted.",
        )
        .fix("Put the server behind HTTPS, or reach it over a VPN by its private address.")
    }
}

/// This computer's clock against the server's.
fn clock(hut: &dyn Hut, now: SystemTime) -> Check {
    let theirs = match hut.server_time(REACH) {
        Ok(Some(theirs)) => theirs,
        Ok(None) => return Check::new("clock", Verdict::Skip, "The server sends no Date."),
        Err(error) => {
            return Check::new("clock", Verdict::Skip, format!("No server time: {error}"));
        }
    };
    let (skew, behind) = match theirs.duration_since(now) {
        Ok(ahead) => (ahead, true),
        Err(past) => (past.duration(), false),
    };
    let words = |skew: Duration| {
        format!(
            "This computer's clock is {} s {} the server's.",
            skew.as_secs(),
            if behind { "behind" } else { "ahead of" }
        )
    };
    let fix = "Turn on network time on whichever computer is wrong (`timedatectl set-ntp true` \
               on Linux; Date & Time settings on macOS and Windows).";
    if skew >= SKEW_FAIL {
        Check::new("clock", Verdict::Fail, words(skew) + " Sign-in breaks.").fix(fix)
    } else if skew >= SKEW_WARN {
        Check::new("clock", Verdict::Warn, words(skew)).fix(fix)
    } else {
        Check::new("clock", Verdict::Ok, "The clock agrees with the server's.")
    }
}

/// Each hut's state and warnings.
fn huts(hut: &dyn Hut, now: SystemTime) -> Vec<Check> {
    let page = match hut.machines() {
        Ok(page) => page,
        Err(error) => {
            return vec![Check::new(
                "huts",
                Verdict::Fail,
                format!("The huts didn't load: {error}"),
            )];
        }
    };
    if page.machines.is_empty() {
        return vec![
            Check::new(
                "huts",
                Verdict::Warn,
                "No huts: nothing for coding sessions to run on.",
            )
            .fix("Add one: install a runner on a computer and pair it from the desktop app."),
        ];
    }
    let mut checks = Vec::new();
    for machine in &page.machines {
        let seen = machine
            .seen
            .as_ref()
            .map_or_else(|| "never".to_owned(), |seen| when::since(seen, now));
        match machine.state {
            MachineState::Offline | MachineState::Stale => checks.push(
                Check::new(
                    "huts",
                    if machine.state == MachineState::Offline {
                        Verdict::Fail
                    } else {
                        Verdict::Warn
                    },
                    format!("{} is {} (last seen {seen}).", machine.name, machine.state),
                )
                .fix(format!(
                    "Check that {} is on and awake, and that its runner runs.",
                    machine.name
                )),
            ),
            _ => {}
        }
        for warning in &machine.warnings {
            let verdict = if warning.level == WarningLevel::Critical {
                Verdict::Fail
            } else {
                Verdict::Warn
            };
            checks.push(Check::new(
                "huts",
                verdict,
                format!("{}: {}", machine.name, warning.text),
            ));
        }
    }
    if checks.is_empty() {
        checks.push(Check::new(
            "huts",
            Verdict::Ok,
            format!("{} huts, all online.", page.machines.len()),
        ));
    }
    checks
}

/// The runners the server reaches for coding sessions.
fn runners(state: &State) -> Vec<Check> {
    state
        .machines
        .iter()
        .filter_map(|(name, error)| Some((name, error.as_ref()?)))
        .map(|(name, error)| {
            Check::new(
                "runners",
                Verdict::Fail,
                format!("The server can't reach {name}'s runner: {error}"),
            )
            .fix(format!(
                "Check that {name}'s runner runs and that the server's computer reaches it."
            ))
        })
        .collect()
}

/// The accounts' sign-in and limits.
fn accounts(state: &State, now: SystemTime) -> Vec<Check> {
    if state.usage.is_empty() {
        return vec![
            Check::new("accounts", Verdict::Warn, "No agent account is set up.")
                .fix("Log in to Claude on the hut (`claude`, then /login), or pick a model provider in the app."),
        ];
    }
    let mut checks = Vec::new();
    for row in &state.usage {
        let places = if row.places.is_empty() {
            "the hut".to_owned()
        } else {
            row.places.join(", ")
        };
        if !row.logged_in {
            checks.push(
                Check::new(
                    "accounts",
                    Verdict::Fail,
                    format!("{} isn't logged in.", row.name),
                )
                .fix(format!("On {places}, run `claude` and log in (/login).")),
            );
            continue;
        }
        if let Some(until) = row
            .limited_until
            .as_ref()
            .filter(|until| when::instant(until).is_some_and(|at| at > now))
        {
            checks.push(Check::new(
                "accounts",
                Verdict::Warn,
                format!(
                    "{} is out of usage until {}.",
                    row.name,
                    when::since(until, now)
                ),
            ));
            continue;
        }
        let used = row
            .used_5h
            .unwrap_or_default()
            .max(row.used_7d.unwrap_or_default());
        if used >= 90.0 {
            checks.push(Check::new(
                "accounts",
                Verdict::Warn,
                format!("{} has {:.0}% left.", row.name, 100.0 - used),
            ));
        }
    }
    if state.usage.iter().all(|row| !row.logged_in) {
        return checks;
    }
    if checks.is_empty() {
        checks.push(Check::new(
            "accounts",
            Verdict::Ok,
            format!("{} accounts logged in, with room left.", state.usage.len()),
        ));
    }
    checks
}

/// The browser extension's pairing.
fn extension(state: &State, now: SystemTime) -> Vec<Check> {
    if state.chrome.is_empty() {
        return vec![
            Check::new(
                "extension",
                Verdict::Warn,
                "No Chrome extension is paired: the assistant can't use your browser.",
            )
            .fix("Add the extension to Chrome from the desktop app and pair it there."),
        ];
    }
    let mut checks = Vec::new();
    for profile in &state.chrome {
        if profile.outdated {
            checks.push(
                Check::new(
                    "extension",
                    Verdict::Warn,
                    format!("The extension in {} is out of date.", profile.label),
                )
                .fix("Update it from chrome://extensions (Update), or reinstall it."),
            );
        }
        if !profile.connected {
            let seen = profile
                .seen
                .as_ref()
                .map_or_else(|| "never".to_owned(), |seen| when::since(seen, now));
            checks.push(
                Check::new(
                    "extension",
                    Verdict::Warn,
                    format!(
                        "The extension in {} isn't connected (last seen {seen}).",
                        profile.label
                    ),
                )
                .fix("Open Chrome on that computer; the extension connects by itself."),
            );
        }
    }
    if checks.is_empty() {
        checks.push(Check::new(
            "extension",
            Verdict::Ok,
            format!(
                "{} Chrome profiles paired and connected.",
                state.chrome.len()
            ),
        ));
    }
    checks
}

/// Prints the checks.
fn show(checks: &[Check], out: &mut Out) -> Result<(), CliError> {
    if out.json() {
        let fails = checks.iter().filter(|c| c.verdict == Verdict::Fail).count();
        let warns = checks.iter().filter(|c| c.verdict == Verdict::Warn).count();
        return out.value(&serde_json::json!({
            "ok": fails == 0,
            "failed": fails,
            "warnings": warns,
            "checks": checks,
        }));
    }
    for check in checks {
        let (mark, tone) = match check.verdict {
            Verdict::Ok => ("ok  ", Tone::Good),
            Verdict::Warn => ("warn", Tone::Warn),
            Verdict::Fail => ("FAIL", Tone::Bad),
            Verdict::Skip => ("skip", Tone::Dim),
        };
        out.line(&format!(
            "{} {:<9} {}",
            out.paint(tone, mark),
            check.area,
            check.what
        ))?;
        if let Some(fix) = &check.fix {
            out.line(&format!(
                "               {} {fix}",
                out.paint(Tone::Dim, "fix:")
            ))?;
        }
    }
    let fails = checks.iter().filter(|c| c.verdict == Verdict::Fail).count();
    let warns = checks.iter().filter(|c| c.verdict == Verdict::Warn).count();
    out.line("")?;
    out.line(&match (fails, warns) {
        (0, 0) => out.paint(Tone::Good, "All good."),
        (0, warns) => format!("No problems; {warns} to look at."),
        (fails, warns) => out.paint(Tone::Bad, &format!("{fails} problems, {warns} to look at.")),
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::fake::FakeHut;

    fn verdict(checks: &[Check], area: &str) -> Vec<Verdict> {
        checks
            .iter()
            .filter(|c| c.area == area)
            .map(|c| c.verdict)
            .collect()
    }

    #[test]
    fn a_server_that_doesnt_answer_fails_and_skips_the_rest() {
        let fake = FakeHut::signed_in();
        fake.inner().reachable = false;
        let checks = examine(&fake, SystemTime::now());
        assert_eq!(verdict(&checks, "server"), [Verdict::Fail]);
        assert_eq!(verdict(&checks, "huts"), [Verdict::Skip]);
        assert!(checks[0].fix.is_some());
    }

    #[test]
    fn a_clock_far_from_the_servers_fails_and_says_how_to_fix_it() {
        let fake = FakeHut::signed_in();
        let now = SystemTime::now();
        fake.inner().server_time = Some(now + Duration::from_secs(600));
        let checks = examine(&fake, now);
        let clock = checks.iter().find(|c| c.area == "clock").unwrap();
        assert_eq!(clock.verdict, Verdict::Fail);
        assert!(clock.what.contains("behind"), "{}", clock.what);
        assert!(clock.fix.as_deref().unwrap().contains("network time"));
        fake.inner().server_time = Some(now + Duration::from_secs(5));
        assert_eq!(verdict(&examine(&fake, now), "clock"), [Verdict::Ok]);
    }

    #[test]
    fn not_signed_in_fails_with_the_fix() {
        let fake = FakeHut::new();
        let checks = examine(&fake, SystemTime::now());
        let sign_in = checks.iter().find(|c| c.area == "sign-in").unwrap();
        assert_eq!(sign_in.verdict, Verdict::Fail);
        assert_eq!(sign_in.fix.as_deref(), Some("Run `opensecond login`."));
    }

    #[test]
    fn an_account_logged_out_fails_and_names_where_to_log_in() {
        let fake = FakeHut::signed_in();
        {
            let mut inner = fake.inner();
            inner.state.usage[0].logged_in = false;
            inner.state.usage[0].places = vec!["the build box".to_owned()];
        }
        let checks = examine(&fake, SystemTime::now());
        let account = checks
            .iter()
            .find(|c| c.area == "accounts" && c.verdict == Verdict::Fail)
            .unwrap();
        assert!(account.fix.as_deref().unwrap().contains("the build box"));
    }

    #[test]
    fn no_extension_paired_is_a_warning() {
        let fake = FakeHut::signed_in();
        fake.inner().state.chrome.clear();
        assert_eq!(
            verdict(&examine(&fake, SystemTime::now()), "extension"),
            [Verdict::Warn]
        );
    }

    #[test]
    fn plain_http_is_fine_only_on_a_private_network() {
        assert_eq!(tls("https://hut.example.com").verdict, Verdict::Ok);
        assert_eq!(tls("http://127.0.0.1:18990").verdict, Verdict::Ok);
        assert_eq!(tls("http://192.168.1.10:18990").verdict, Verdict::Ok);
        // The shared address space (RFC 6598) that VPN meshes hand out.
        let shared = std::net::Ipv4Addr::new(100, 64, 0, 7);
        assert_eq!(tls(&format!("http://{shared}:18990")).verdict, Verdict::Ok);
        assert_eq!(tls("http://[::1]:18990").verdict, Verdict::Ok);
        assert_eq!(tls("http://hut.example.com").verdict, Verdict::Warn);
        assert_eq!(tls("http://203.0.113.9:80").verdict, Verdict::Warn);
    }

    #[test]
    fn host_doctor_detects_missing_receipt_clean_install_and_drift() {
        use opensecond_install::{FileContent, apply_plan, reconcile};

        use crate::host_install::{AppSpecRequest, HostLayout, LayoutOverrides, build_app_spec};
        use crate::output::tests::captured;

        let dir = tempfile::tempdir().unwrap();
        let mut host = OsHost::filesystem_only();
        let layout = HostLayout::resolve(
            Platform::current(),
            &HostEnv {
                home: Some(dir.path().join("home")),
                ..HostEnv::default()
            },
            &LayoutOverrides {
                bin_dir: Some(dir.path().join("bin")),
                data_dir: Some(dir.path().join("data")),
                config_dir: Some(dir.path().join("config")),
                state_dir: Some(dir.path().join("state")),
                cache_dir: Some(dir.path().join("cache")),
                unit_dir: Some(dir.path().join("units")),
                shim_dir: Some(dir.path().join("shims")),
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

        // Missing receipt fails cleanly with missing_receipt diagnostic.
        let (mut missing_out, missing_stdout, _) = captured(true);
        let missing_exit = run_host(&spec.receipt_path, &host, &mut missing_out).unwrap();
        assert_eq!(missing_exit, Exit::Failed);
        let missing_json: serde_json::Value = serde_json::from_str(&missing_stdout.text()).unwrap();
        assert_eq!(missing_json["ok"], false);
        assert_eq!(
            missing_json["diagnostics"][0]["kind"]["kind"],
            "missing_receipt"
        );

        // Install and verify doctor reports clean.
        let plan = reconcile(&spec, &host, 1_800_000_000).unwrap();
        apply_plan(&mut host, &plan.actions).unwrap();

        let (mut ok_out, ok_stdout, _) = captured(true);
        let ok_exit = run_host(&spec.receipt_path, &host, &mut ok_out).unwrap();
        assert_eq!(ok_exit, Exit::Ok);
        let ok_json: serde_json::Value = serde_json::from_str(&ok_stdout.text()).unwrap();
        assert_eq!(ok_json["ok"], true);
        assert_eq!(ok_json["failed"], 0);
        assert_eq!(ok_json["checks"][0]["area"], "host");
        assert_eq!(ok_json["checks"][0]["verdict"], "ok");
        assert_eq!(ok_json["diagnostics"].as_array().unwrap().len(), 0);

        // Tamper with installed binary and service unit, then confirm doctor flags drift.
        let bin_path = spec
            .binaries
            .bin_dir
            .join(&crate::host_install::exe_name(spec.platform, "opensecond"))
            .unwrap();
        std::fs::write(bin_path.as_str(), b"corrupted").unwrap();
        let unit_artifact = opensecond_install::adapters::render_service_artifacts(
            spec.platform,
            spec.hooks.service.as_ref().unwrap(),
        )
        .into_iter()
        .find(|art| art.kind == opensecond_install::adapters::RenderedArtifactKind::ServiceUnit)
        .unwrap();
        std::fs::write(unit_artifact.path.as_str(), b"drifted unit content\n").unwrap();

        let (mut drift_out, drift_stdout, _) = captured(true);
        let drift_exit = run_host(&spec.receipt_path, &host, &mut drift_out).unwrap();
        assert_eq!(drift_exit, Exit::Failed);
        let drift_json: serde_json::Value = serde_json::from_str(&drift_stdout.text()).unwrap();
        assert_eq!(drift_json["ok"], false);
        assert!(drift_json["failed"].as_u64().unwrap() >= 2);
        let drifted_paths: Vec<&str> = drift_json["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["kind"]["kind"] == "drifted_file")
            .filter_map(|d| d["kind"]["path"].as_str())
            .collect();
        assert!(drifted_paths.contains(&bin_path.as_str()));
        assert!(drifted_paths.contains(&unit_artifact.path.as_str()));
    }

    fn install_test_host(root: &std::path::Path) -> (OsHost, opensecond_install::AppSpec) {
        use opensecond_install::{FileContent, apply_plan, reconcile};

        use crate::host_install::{AppSpecRequest, HostLayout, LayoutOverrides, build_app_spec};

        let mut host = OsHost::filesystem_only();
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
            include_service: false,
            native_messaging_origins: Vec::new(),
            native_messaging_firefox_ids: Vec::new(),
            native_messaging_browsers: Vec::new(),
            retire_units: Vec::new(),
        })
        .unwrap();
        let plan = reconcile(&spec, &host, 1_800_000_000).unwrap();
        apply_plan(&mut host, &plan.actions).unwrap();
        (host, spec)
    }

    #[test]
    fn host_doctor_audits_same_uid_plaintext_secrets_without_leaking_values() {
        use crate::output::tests::captured;

        let dir = tempfile::tempdir().unwrap();
        let (host, spec) = install_test_host(dir.path());

        let secrets_dir = dir.path().join("data/secrets");
        std::fs::create_dir_all(&secrets_dir).unwrap();
        let sentinel_secret = "sentinel-plaintext-secret-do-not-leak-9988";
        let secret_file = secrets_dir.join("openai-api-key");
        std::fs::write(&secret_file, sentinel_secret).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&secrets_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
            std::fs::set_permissions(&secret_file, std::fs::Permissions::from_mode(0o600)).unwrap();
        }

        let (mut warn_out, warn_stdout, _) = captured(true);
        let warn_exit = run_host(&spec.receipt_path, &host, &mut warn_out).unwrap();
        assert_eq!(warn_exit, Exit::Ok);
        let warn_raw = warn_stdout.text();
        assert!(!warn_raw.contains(sentinel_secret));
        let warn_json: serde_json::Value = serde_json::from_str(&warn_raw).unwrap();
        assert_eq!(warn_json["ok"], true);
        assert!(warn_json["warnings"].as_u64().unwrap() >= 1);
        assert_eq!(warn_json["vaultPosture"]["overall_risk"], "Critical");
        assert_eq!(warn_json["vaultPosture"]["privilege_separated"], false);
        assert!(warn_json["checks"].as_array().unwrap().iter().any(|c| {
            c["area"] == "vault"
                && c["verdict"] == "warn"
                && c["fix"]
                    .as_str()
                    .unwrap()
                    .contains("LoadCredentialEncrypted")
                && c["fix"].as_str().unwrap().contains("macOS Keychain ACL")
        }));

        let (mut human_out, human_stdout, _) = captured(false);
        assert_eq!(
            run_host(&spec.receipt_path, &host, &mut human_out).unwrap(),
            Exit::Ok
        );
        let human_text = human_stdout.text();
        assert!(!human_text.contains(sentinel_secret));
        assert!(human_text.contains("vault"));
        assert!(human_text.contains("LoadCredentialEncrypted"));
    }

    #[test]
    fn host_doctor_reports_low_risk_for_isolated_vault_boundary() {
        use crate::output::tests::captured;

        let dir = tempfile::tempdir().unwrap();
        let (host, spec) = install_test_host(dir.path());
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

        let (mut iso_out, iso_stdout, _) = captured(true);
        assert_eq!(
            run_host_with_posture(&spec.receipt_path, &host, Some(&isolated), &mut iso_out)
                .unwrap(),
            Exit::Ok
        );
        let iso_json: serde_json::Value = serde_json::from_str(&iso_stdout.text()).unwrap();
        assert_eq!(iso_json["warnings"], 0);
        assert_eq!(iso_json["vaultPosture"]["overall_risk"], "Low");
        assert_eq!(iso_json["vaultPosture"]["privilege_separated"], true);
        let iso_vault = iso_json["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["area"] == "vault")
            .unwrap();
        assert_eq!(iso_vault["verdict"], "ok");

        std::fs::write(
            dir.path().join("state/vault-posture.json"),
            serde_json::to_vec(&isolated).unwrap(),
        )
        .unwrap();
        let (mut manifest_out, manifest_stdout, _) = captured(true);
        assert_eq!(
            run_host(&spec.receipt_path, &host, &mut manifest_out).unwrap(),
            Exit::Ok
        );
        let manifest_json: serde_json::Value =
            serde_json::from_str(&manifest_stdout.text()).unwrap();
        assert_eq!(manifest_json["warnings"], 0);
        assert_eq!(manifest_json["vaultPosture"]["overall_risk"], "Low");
        assert_eq!(manifest_json["vaultPosture"]["privilege_separated"], true);
    }
}
