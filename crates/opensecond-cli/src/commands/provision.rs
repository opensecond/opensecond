//! `opensecond provision`: self-hosted server provisioning for `DigitalOcean`, Hetzner, and
//! generic Linux hosts.

use std::io::{BufRead, Write};
use std::path::PathBuf;

use opensecond_api::provisioning::{
    CreateProvisionRunRequest, DestroyProvisionRunRequest, ProvisionProgressEvent,
    ProvisionProgressKind, ProvisionProvider, ProvisionProvidersResponse, ProvisionRollbackOutcome,
    ProvisionRunSnapshot, ProvisionRunsPage, ProvisionStage, RenderProvisionRequest,
};
use zeroize::Zeroizing;

use super::said;
use crate::args::{
    ProvisionCloudInitArgs, ProvisionCloudProviderArg, ProvisionCommand, ProvisionCommandArgs,
    ProvisionCreateArgs, ProvisionDestroyArgs, ProvisionProviderArg, ProvisionStatusArgs,
};
use crate::exit::{CliError, Exit};
use crate::hut::Hut;
use crate::output::{Out, Tone, columns};

/// Runs `opensecond provision …`.
pub(crate) fn run(
    hut: &dyn Hut,
    command: &ProvisionCommand,
    out: &mut Out,
    terminal: bool,
) -> Result<Exit, CliError> {
    let mut stdin = std::io::stdin().lock();
    let mut stderr = std::io::stderr();
    let env_get = |name: &str| std::env::var(name).ok();
    run_with_io(
        hut,
        command,
        out,
        terminal,
        &env_get,
        &mut stdin,
        &mut stderr,
    )
}

fn run_with_io(
    hut: &dyn Hut,
    command: &ProvisionCommand,
    out: &mut Out,
    terminal: bool,
    env_get: &dyn Fn(&str) -> Option<String>,
    stdin: &mut impl BufRead,
    prompt_err: &mut impl Write,
) -> Result<Exit, CliError> {
    match command {
        ProvisionCommand::Providers => providers(hut, out),
        ProvisionCommand::Command(args) => generic_command(hut, args, out),
        ProvisionCommand::CloudInit(args) => cloud_init(hut, args, out),
        ProvisionCommand::Create(args) => {
            create(hut, args, out, terminal, env_get, stdin, prompt_err)
        }
        ProvisionCommand::Status(args) => status(hut, args, out),
        ProvisionCommand::Destroy(args) => {
            destroy(hut, args, out, terminal, env_get, stdin, prompt_err)
        }
    }
}

fn providers(hut: &dyn Hut, out: &mut Out) -> Result<Exit, CliError> {
    let catalog = hut.provisioning_providers().map_err(said(hut))?;
    if out.json() {
        out.value(&catalog)?;
        return Ok(Exit::Ok);
    }
    render_catalog(&catalog, out)?;
    Ok(Exit::Ok)
}

fn render_catalog(catalog: &ProvisionProvidersResponse, out: &mut Out) -> Result<(), CliError> {
    for p in &catalog.providers {
        let kind = if p.has_api {
            "API-managed"
        } else {
            "one-line installer"
        };
        out.line(&format!(
            "{} ({}, {kind})",
            out.paint(Tone::Bold, &p.display_name),
            p.provider
        ))?;
        if let Some(env_var) = &p.token_env_var {
            out.line(&format!("  Token env: {env_var}"))?;
        }
        if let Some(image) = &p.default_image {
            out.line(&format!("  Default image: {image}"))?;
        }
        if !p.regions.is_empty() {
            let ids: Vec<&str> = p.regions.iter().map(|r| r.id.as_str()).collect();
            out.line(&format!("  Regions: {}", ids.join(", ")))?;
        }
        if !p.sizes.is_empty() {
            let rows: Vec<Vec<String>> = p
                .sizes
                .iter()
                .map(|s| {
                    vec![
                        format!("    {}", s.id),
                        format!("{} vCPU", s.vcpus),
                        format!("{} MiB", s.memory_mb),
                        format!("{} GB", s.disk_gb),
                    ]
                })
                .collect();
            for line in columns(&rows) {
                out.line(&line)?;
            }
        }
    }
    let ports: Vec<String> = catalog.open_tcp_ports.iter().map(u16::to_string).collect();
    out.line(&format!(
        "Firewall open TCP ports: {} (max cloud-init: {} bytes)",
        ports.join(", "),
        catalog.max_user_data_bytes
    ))?;
    Ok(())
}

fn generic_command(
    hut: &dyn Hut,
    args: &ProvisionCommandArgs,
    out: &mut Out,
) -> Result<Exit, CliError> {
    if args.join_primary && args.join_primary_code.is_some() {
        return Err(CliError::usage(
            "pass either --join-primary or --join-primary-code, not both",
        ));
    }
    let request = RenderProvisionRequest {
        provider: ProvisionProvider::GenericLinux,
        region: None,
        size: None,
        hostname: None,
        ssh_public_keys: Vec::new(),
        join_primary: args.join_primary,
        join_primary_code: args.join_primary_code.clone(),
        join_primary_ttl_seconds: args.join_ttl,
        include_machine_key: args.include_machine_key,
        enable_encrypted_data_volume: false,
        enable_backups: false,
        opensecond_version: args.version.clone(),
        installer_url: args.installer_url.clone(),
    };
    let reply = hut.render_provisioning(&request).map_err(said(hut))?;
    if out.json() {
        out.value(&reply)?;
        return Ok(Exit::Ok);
    }
    if let Some(cmd) = &reply.install_command {
        out.line(cmd)?;
    }
    if let Some(join) = &reply.join_transfer {
        out.note(&format!(
            "Single-use join ticket minted from {} (fingerprint {}, expires {}).",
            join.source_url, join.fingerprint, join.expires_at
        ));
    }
    Ok(Exit::Ok)
}

fn cloud_init(
    hut: &dyn Hut,
    args: &ProvisionCloudInitArgs,
    out: &mut Out,
) -> Result<Exit, CliError> {
    if args.join_primary && args.join_primary_code.is_some() {
        return Err(CliError::usage(
            "pass either --join-primary or --join-primary-code, not both",
        ));
    }
    let provider = to_api_provider(args.provider);
    let ssh_public_keys = collect_ssh_keys(&args.ssh_keys, &args.ssh_key_files)?;
    let region = args
        .region
        .clone()
        .or_else(|| (provider == ProvisionProvider::GenericLinux).then(|| "generic".to_owned()));
    let size = args
        .size
        .clone()
        .or_else(|| (provider == ProvisionProvider::GenericLinux).then(|| "generic".to_owned()));
    let request = RenderProvisionRequest {
        provider,
        region,
        size,
        hostname: Some(args.hostname.clone()),
        ssh_public_keys,
        join_primary: args.join_primary,
        join_primary_code: args.join_primary_code.clone(),
        join_primary_ttl_seconds: args.join_ttl,
        include_machine_key: args.include_machine_key,
        enable_encrypted_data_volume: args.encrypted_data_volume,
        enable_backups: args.backups,
        opensecond_version: args.version.clone(),
        installer_url: None,
    };
    let reply = hut.render_provisioning(&request).map_err(said(hut))?;
    if out.json() {
        out.value(&reply)?;
        return Ok(Exit::Ok);
    }
    if let Some(yaml) = &reply.cloud_init {
        out.stream(yaml)?;
    }
    if let Some(join) = &reply.join_transfer {
        out.note(&format!(
            "Single-use join ticket minted from {} (fingerprint {}, expires {}).",
            join.source_url, join.fingerprint, join.expires_at
        ));
    }
    Ok(Exit::Ok)
}

fn create(
    hut: &dyn Hut,
    args: &ProvisionCreateArgs,
    out: &mut Out,
    terminal: bool,
    env_get: &dyn Fn(&str) -> Option<String>,
    stdin: &mut impl BufRead,
    prompt_err: &mut impl Write,
) -> Result<Exit, CliError> {
    if args.join_primary && args.join_primary_code.is_some() {
        return Err(CliError::usage(
            "pass either --join-primary or --join-primary-code, not both",
        ));
    }
    let provider = to_api_cloud_provider(args.provider);
    let ssh_public_keys = collect_ssh_keys(&args.ssh_keys, &args.ssh_key_files)?;
    let api_token = resolve_provider_token(
        provider,
        args.token_stdin,
        terminal,
        env_get,
        stdin,
        prompt_err,
    )?;

    let request = CreateProvisionRunRequest {
        provider,
        api_token: (*api_token).clone(),
        region: args.region.clone(),
        size: args.size.clone(),
        hostname: args.hostname.clone(),
        ssh_public_keys,
        join_primary: args.join_primary,
        join_primary_code: args.join_primary_code.clone(),
        join_primary_ttl_seconds: args.join_ttl,
        include_machine_key: args.include_machine_key,
        enable_encrypted_data_volume: args.encrypted_data_volume,
        enable_backups: args.backups,
        opensecond_version: args.version.clone(),
        auto_delete_on_failure: Some(!args.keep_on_failure),
    };
    drop(api_token);

    let snapshot = hut.start_provisioning_run(&request).map_err(said(hut))?;
    drop(request);

    if args.no_follow {
        return emit_run_snapshot(&snapshot, out);
    }
    follow_and_render(hut, &snapshot, out)
}

fn status(hut: &dyn Hut, args: &ProvisionStatusArgs, out: &mut Out) -> Result<Exit, CliError> {
    let Some(id) = args.id.as_deref() else {
        let page = hut.provisioning_runs().map_err(said(hut))?;
        return emit_runs_page(&page, out);
    };
    let snapshot = hut.provisioning_run(id).map_err(said(hut))?;
    if !args.follow || snapshot.stage.is_terminal() {
        return emit_run_snapshot(&snapshot, out);
    }
    follow_and_render(hut, &snapshot, out)
}

fn destroy(
    hut: &dyn Hut,
    args: &ProvisionDestroyArgs,
    out: &mut Out,
    terminal: bool,
    env_get: &dyn Fn(&str) -> Option<String>,
    stdin: &mut impl BufRead,
    prompt_err: &mut impl Write,
) -> Result<Exit, CliError> {
    let snapshot = hut.provisioning_run(&args.id).map_err(said(hut))?;
    let provider = args
        .provider
        .map_or(snapshot.spec.provider, to_api_cloud_provider);

    let needs_token = snapshot.stage.is_terminal()
        && snapshot.server_id.is_some()
        && !snapshot.destroyed
        && !matches!(
            snapshot.rollback,
            Some(ProvisionRollbackOutcome::NotNeeded | ProvisionRollbackOutcome::Destroyed { .. })
        );

    let api_token = if args.token_stdin {
        Some(resolve_provider_token(
            provider, true, terminal, env_get, stdin, prompt_err,
        )?)
    } else if let Some(from_env) = token_from_env(provider, env_get) {
        Some(from_env)
    } else if needs_token {
        Some(resolve_provider_token(
            provider, false, terminal, env_get, stdin, prompt_err,
        )?)
    } else {
        None
    };

    if args.delete {
        let deleted = hut
            .delete_provisioning_run(&args.id, api_token.as_deref().map(String::as_str))
            .map_err(said(hut))?;
        drop(api_token);
        if out.json() {
            out.value(&deleted)?;
        } else {
            out.line(&format!(
                "Deleted provisioning run {}{}.",
                out.paint(Tone::Bold, &deleted.id),
                deleted
                    .destroyed_server_id
                    .as_deref()
                    .map_or_else(String::new, |sid| format!(" (destroyed server {sid})"))
            ))?;
        }
        return Ok(Exit::Ok);
    }

    let req = DestroyProvisionRunRequest {
        api_token: api_token.as_deref().map(ToOwned::to_owned),
    };
    drop(api_token);
    let reply = hut
        .destroy_provisioning_run(&args.id, &req)
        .map_err(said(hut))?;
    drop(req);

    if out.json() {
        out.value(&reply)?;
    } else {
        let detail = match (&reply.server_id, reply.canceled) {
            (Some(sid), true) => format!(" (canceled run and destroyed server {sid})"),
            (Some(sid), false) => format!(" (destroyed server {sid})"),
            (None, true) => " (canceled run)".to_owned(),
            (None, false) => String::new(),
        };
        out.line(&format!(
            "Provisioning run {} torn down{detail}.",
            out.paint(Tone::Bold, &reply.id)
        ))?;
    }
    Ok(Exit::Ok)
}

fn follow_and_render(
    hut: &dyn Hut,
    initial: &ProvisionRunSnapshot,
    out: &mut Out,
) -> Result<Exit, CliError> {
    if !out.json() {
        out.line(&format!(
            "Provisioning {} ({}, {}/{}, host {})",
            out.paint(Tone::Bold, &initial.id),
            initial.spec.provider,
            initial.spec.region,
            initial.spec.size,
            initial.spec.hostname
        ))?;
    }
    let mut events = Vec::new();
    let mut write_failed: Option<CliError> = None;
    let last = hut
        .follow_provisioning_run(&initial.id, &mut |ev: ProvisionProgressEvent| {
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
        && ev.stage == ProvisionStage::Failed
    {
        let message = match ev.event {
            ProvisionProgressKind::Failed {
                error, rollback, ..
            } => format!("{error}; rollback: {}", format_rollback(&rollback)),
            _ => "provisioning failed".to_owned(),
        };
        return Err(CliError::failed(message));
    }
    Ok(Exit::Ok)
}

fn emit_runs_page(page: &ProvisionRunsPage, out: &mut Out) -> Result<Exit, CliError> {
    if out.json() {
        out.value(page)?;
        return Ok(Exit::Ok);
    }
    if page.runs.is_empty() {
        out.line("No provisioning runs recorded.")?;
        return Ok(Exit::Ok);
    }
    let rows: Vec<Vec<String>> = page
        .runs
        .iter()
        .map(|run| {
            vec![
                run.id.clone(),
                run.spec.provider.to_string(),
                format!("{}/{}", run.spec.region, run.spec.size),
                run.spec.hostname.clone(),
                if run.destroyed {
                    format!("{} (destroyed)", run.stage)
                } else {
                    run.stage.to_string()
                },
                run.ipv4.clone().unwrap_or_else(|| "-".to_owned()),
            ]
        })
        .collect();
    for line in columns(&rows) {
        out.line(&line)?;
    }
    Ok(Exit::Ok)
}

fn emit_run_snapshot(snapshot: &ProvisionRunSnapshot, out: &mut Out) -> Result<Exit, CliError> {
    if out.json() {
        out.value(snapshot)?;
    } else {
        let label = format!("[{}]", snapshot.stage);
        out.line(&format!(
            "{} {} ({}, {}/{}, host {})",
            out.paint(stage_tone(snapshot.stage), &label),
            snapshot.id,
            snapshot.spec.provider,
            snapshot.spec.region,
            snapshot.spec.size,
            snapshot.spec.hostname,
        ))?;
        if let Some(sid) = &snapshot.server_id {
            out.line(&format!("  Server ID: {sid}"))?;
        }
        if let Some(ip) = &snapshot.ipv4 {
            out.line(&format!("  IPv4: {ip}"))?;
        }
        if snapshot.destroyed {
            out.line("  Server status: destroyed")?;
        }
        if let Some(rb) = &snapshot.rollback {
            out.line(&format!("  Rollback: {}", format_rollback(rb)))?;
        }
        if let Some(err) = &snapshot.error {
            out.line(&format!("  Error: {err}"))?;
        }
    }
    if snapshot.stage == ProvisionStage::Failed {
        return Err(CliError::failed(
            snapshot
                .error
                .clone()
                .unwrap_or_else(|| "provisioning failed".to_owned()),
        ));
    }
    Ok(Exit::Ok)
}

fn render_event(ev: &ProvisionProgressEvent, out: &mut Out) -> Result<(), CliError> {
    let label = format!("[{}]", ev.stage);
    let detail = match &ev.event {
        ProvisionProgressKind::Entered => {
            let mut parts = Vec::new();
            if let Some(sid) = &ev.server_id {
                parts.push(format!("server={sid}"));
            }
            if let Some(ip) = &ev.ipv4 {
                parts.push(format!("ip={ip}"));
            }
            if parts.is_empty() {
                "entered".to_owned()
            } else {
                parts.join(" ")
            }
        }
        ProvisionProgressKind::Waiting { attempt, observed } => {
            format!("poll #{attempt}: {observed}")
        }
        ProvisionProgressKind::RetryingDestroy { attempt, error } => {
            format!("destroy retry #{attempt}: {error}")
        }
        ProvisionProgressKind::Failed {
            failed_stage,
            error,
            rollback,
        } => {
            format!(
                "failed in {failed_stage}: {error}; {}",
                format_rollback(rollback)
            )
        }
        ProvisionProgressKind::Destroyed { server_id } => {
            format!("destroyed server {server_id}")
        }
    };
    out.line(&format!(
        "  {} (+{}ms) {detail}",
        out.paint(stage_tone(ev.stage), &label),
        ev.elapsed_ms
    ))
}

fn format_rollback(rb: &ProvisionRollbackOutcome) -> String {
    match rb {
        ProvisionRollbackOutcome::NotNeeded => "no server was created".to_owned(),
        ProvisionRollbackOutcome::Destroyed { server_id } => {
            format!("server {server_id} destroyed")
        }
        ProvisionRollbackOutcome::KeptByRequest { server_id } => {
            format!("server {server_id} kept on request")
        }
        ProvisionRollbackOutcome::DestroyFailed { server_id, error } => {
            format!("failed destroying server {server_id} ({error})")
        }
        ProvisionRollbackOutcome::CreateOutcomeUnknown { name } => {
            format!("create outcome unknown; check provider console for {name}")
        }
    }
}

const fn stage_tone(stage: ProvisionStage) -> Tone {
    match stage {
        ProvisionStage::Ready => Tone::Good,
        ProvisionStage::Failed => Tone::Bad,
        ProvisionStage::RollingBack => Tone::Warn,
        ProvisionStage::Validating
        | ProvisionStage::CreatingServer
        | ProvisionStage::WaitingForIp
        | ProvisionStage::Bootstrapping
        | ProvisionStage::WaitingForHealth => Tone::Dim,
    }
}

const fn to_api_cloud_provider(provider: ProvisionCloudProviderArg) -> ProvisionProvider {
    match provider {
        ProvisionCloudProviderArg::Hetzner => ProvisionProvider::Hetzner,
        ProvisionCloudProviderArg::DigitalOcean => ProvisionProvider::DigitalOcean,
    }
}

const fn to_api_provider(provider: ProvisionProviderArg) -> ProvisionProvider {
    match provider {
        ProvisionProviderArg::Hetzner => ProvisionProvider::Hetzner,
        ProvisionProviderArg::DigitalOcean => ProvisionProvider::DigitalOcean,
        ProvisionProviderArg::GenericLinux => ProvisionProvider::GenericLinux,
    }
}

const fn token_env_var(provider: ProvisionProvider) -> &'static str {
    match provider {
        ProvisionProvider::DigitalOcean => "DO_API_TOKEN",
        ProvisionProvider::Hetzner | ProvisionProvider::GenericLinux => "HCLOUD_TOKEN",
    }
}

fn token_from_env(
    provider: ProvisionProvider,
    env_get: &dyn Fn(&str) -> Option<String>,
) -> Option<Zeroizing<String>> {
    let key = token_env_var(provider);
    env_get(key)
        .map(|val| Zeroizing::new(val.trim().to_owned()))
        .filter(|val| !val.is_empty())
}

fn resolve_provider_token(
    provider: ProvisionProvider,
    token_stdin: bool,
    terminal: bool,
    env_get: &dyn Fn(&str) -> Option<String>,
    stdin: &mut impl BufRead,
    prompt_err: &mut impl Write,
) -> Result<Zeroizing<String>, CliError> {
    let env_name = token_env_var(provider);
    if token_stdin {
        let mut line = Zeroizing::new(String::new());
        stdin
            .read_line(&mut line)
            .map_err(|err| CliError::failed(format!("couldn't read token from stdin: {err}")))?;
        let trimmed = Zeroizing::new(line.trim().to_owned());
        if trimmed.is_empty() {
            return Err(CliError::usage(
                "stdin was empty when reading provider API token",
            ));
        }
        return Ok(trimmed);
    }
    if let Some(val) = token_from_env(provider, env_get) {
        return Ok(val);
    }
    if terminal {
        drop(
            write!(prompt_err, "{provider} API token ({env_name}): ")
                .and_then(|()| prompt_err.flush()),
        );
        let mut line = Zeroizing::new(String::new());
        stdin
            .read_line(&mut line)
            .map_err(|err| CliError::failed(format!("couldn't read API token: {err}")))?;
        let trimmed = Zeroizing::new(line.trim().to_owned());
        if trimmed.is_empty() {
            return Err(CliError::usage("provider API token cannot be empty"));
        }
        return Ok(trimmed);
    }
    Err(CliError::usage(format!(
        "missing {provider} API token: set {env_name} or pass --token-stdin"
    )))
}

fn collect_ssh_keys(inline: &[String], files: &[PathBuf]) -> Result<Vec<String>, CliError> {
    let mut keys: Vec<String> = inline
        .iter()
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty())
        .collect();
    for path in files {
        let text = std::fs::read_to_string(path).map_err(|err| {
            CliError::usage(format!(
                "couldn't read SSH key file {}: {err}",
                path.display()
            ))
        })?;
        for line in text.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && !trimmed.starts_with('#') {
                keys.push(trimmed.to_owned());
            }
        }
    }
    if keys.is_empty() {
        return Err(CliError::usage(
            "at least one --ssh-key or --ssh-key-file is required",
        ));
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::commands::fake::FakeHut;
    use crate::output::tests::captured;

    #[test]
    fn provision_providers_and_command_render() {
        let fake = FakeHut::signed_in();
        let (mut out, stdout, _) = captured(false);
        assert_eq!(
            run(&fake, &ProvisionCommand::Providers, &mut out, false).unwrap(),
            Exit::Ok
        );
        let text = stdout.text();
        assert!(text.contains("DigitalOcean"), "{text}");
        assert!(text.contains("Hetzner Cloud"), "{text}");
        assert!(text.contains("DO_API_TOKEN"), "{text}");

        let (mut out, stdout, _) = captured(false);
        let cmd_args = ProvisionCommandArgs {
            join_primary: true,
            join_primary_code: None,
            join_ttl: Some(600),
            include_machine_key: false,
            version: None,
            installer_url: None,
        };
        assert_eq!(
            run(&fake, &ProvisionCommand::Command(cmd_args), &mut out, false).unwrap(),
            Exit::Ok
        );
        let text = stdout.text();
        assert!(text.contains("curl -fsSL"), "{text}");
        assert!(text.contains("--join-primary"), "{text}");
    }

    #[test]
    fn provision_cloud_init_reads_key_file_and_renders_yaml() {
        let dir = tempfile::tempdir().unwrap();
        let key_path = dir.path().join("id_ed25519.pub");
        std::fs::write(
            &key_path,
            "# operator key\nssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKksNuZqJe6Z/4Yvqo6HmHvmx80Tw+5mHEAKRbDx47Ey ops@example.com\n",
        )
        .unwrap();

        let fake = FakeHut::signed_in();
        let (mut out, stdout, _) = captured(false);
        let args = ProvisionCloudInitArgs {
            provider: ProvisionProviderArg::DigitalOcean,
            region: Some("nyc3".to_owned()),
            size: Some("s-2vcpu-4gb".to_owned()),
            hostname: "opensecond.example.com".to_owned(),
            ssh_keys: Vec::new(),
            ssh_key_files: vec![key_path],
            join_primary: false,
            join_primary_code: None,
            join_ttl: None,
            include_machine_key: false,
            encrypted_data_volume: true,
            backups: false,
            version: None,
        };
        assert_eq!(
            run(&fake, &ProvisionCommand::CloudInit(args), &mut out, false).unwrap(),
            Exit::Ok
        );
        let yaml = stdout.text();
        assert!(yaml.starts_with("#cloud-config\n"), "{yaml}");
        assert!(yaml.contains("ssh_pwauth: false"), "{yaml}");
    }

    #[test]
    fn provision_create_and_destroy_read_env_or_stdin_and_never_echo_token() {
        let fake = FakeHut::signed_in();
        let (mut out, stdout, stderr) = captured(false);
        let secret_token = "hcloud-cli-secret-token-never-print";
        let env_get = |name: &str| (name == "HCLOUD_TOKEN").then(|| format!("  {secret_token}  "));
        let create_args = ProvisionCreateArgs {
            provider: ProvisionCloudProviderArg::Hetzner,
            region: "ash".to_owned(),
            size: "cpx21".to_owned(),
            hostname: "opensecond.example.com".to_owned(),
            ssh_keys: vec!["ssh-ed25519 AAAA ops@example.com".to_owned()],
            ssh_key_files: Vec::new(),
            join_primary: true,
            join_primary_code: None,
            join_ttl: None,
            include_machine_key: false,
            encrypted_data_volume: true,
            backups: false,
            version: None,
            keep_on_failure: false,
            token_stdin: false,
            no_follow: false,
        };
        let mut empty_stdin = Cursor::new(Vec::<u8>::new());
        let mut prompt_buf = Vec::new();
        let exit = run_with_io(
            &fake,
            &ProvisionCommand::Create(create_args),
            &mut out,
            false,
            &env_get,
            &mut empty_stdin,
            &mut prompt_buf,
        )
        .unwrap();
        assert_eq!(exit, Exit::Ok);
        let out_text = stdout.text();
        let err_text = stderr.text();
        assert!(out_text.contains("[ready]"), "{out_text}");
        assert!(!out_text.contains(secret_token));
        assert!(!err_text.contains(secret_token));
        assert_eq!(fake.inner().started_provisions.len(), 1);
        assert!(fake.inner().started_provisions[0].join_primary);

        let (mut out, stdout, stderr) = captured(false);
        let destroy_args = ProvisionDestroyArgs {
            id: "prov_fake_1".to_owned(),
            provider: Some(ProvisionCloudProviderArg::Hetzner),
            token_stdin: true,
            delete: true,
        };
        let mut stdin_tok = Cursor::new(format!("{secret_token}\n").into_bytes());
        let mut prompt_buf = Vec::new();
        let exit = run_with_io(
            &fake,
            &ProvisionCommand::Destroy(destroy_args),
            &mut out,
            false,
            &|_| None,
            &mut stdin_tok,
            &mut prompt_buf,
        )
        .unwrap();
        assert_eq!(exit, Exit::Ok);
        assert!(!stdout.text().contains(secret_token));
        assert!(!stderr.text().contains(secret_token));
        assert_eq!(
            fake.inner().destroyed_provisions,
            vec![("prov_fake_1".to_owned(), true)]
        );
    }
}
