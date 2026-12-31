//! The runner's provider instances: each agent runtime it has, by a stable id. The Claude Code
//! logins and pay-per-token accounts the failover picks among (`crate::accounts`) are
//! instances of the `claude` and `http` drivers; the ACP agent is the `acp` instance.
//!
//! They live in one file, `providers.json` ([`store`]), which the runner serves as
//! `GET /providers` with each instance's health ([`health`]), adds to with `POST /providers`,
//! changes with `PUT /providers/{id}` (a whole configuration, or only its label, accent and
//! whether it may be picked) and takes from with `DELETE /providers/{id}`. Their secrets are in
//! the runner's secrets folder ([`secrets`]), never in the file and never on the wire.

use std::collections::BTreeMap;

use opensecond_api::providers as wire_types;
use opensecond_api::providers::registry::{
    ProviderRegistryInfo, RegistryDistribution, SandboxMode,
};
use opensecond_api::providers::{
    AccessMode, EnvView, ProviderAuth, ProviderDriver, ProviderHealth, ProviderInstance,
    ProviderSource, SecretState,
};
use opensecond_api::time::Timestamp as WireTime;
use opensecond_core::providers::schema::Control;
use opensecond_core::providers::secrets::{SecretStore as _, hint};
use opensecond_core::providers::{
    AuthState, ConfigValue, DriverKind, EnvWrite, InstanceSource, ProviderInstanceView,
    ProviderRecord, ProviderWrite, RuntimeHealth, RuntimeMode,
};

use crate::accounts::{self, Account, Accounts};
use crate::engine::switch::Engines;

#[cfg(test)]
mod contract;
pub mod health;
pub mod ollama;
pub mod registry;
pub mod secrets;
pub mod store;

pub use health::Health;
pub use registry::{AcpRegistrySource, RegistryError};
pub use secrets::FileSecretStore;
pub use store::{ProviderStore, ProvidersError, UpdateError};

/// The instances in failover order: accounts first (opt-in ones last of them, the default
/// account first of the rest, then by their order, then as the file lists them), then the
/// other instances as listed.
#[must_use]
pub fn failover_order(
    mut records: Vec<ProviderRecord>,
    default: Option<&str>,
) -> Vec<ProviderRecord> {
    records.sort_by_key(|r| {
        let not_default = Some(r.id.as_str()) != default;
        (
            !r.driver.is_account(),
            r.opt_in && not_default,
            not_default,
            r.order.unwrap_or(i64::MAX),
        )
    });
    records
}

/// An instance's health now: its program's last answer, and for an account its login as its
/// usage look last found it (a turned-off one isn't looked at).
#[must_use]
pub fn health_of(record: &ProviderRecord, accounts: &Accounts, engines: &Engines) -> RuntimeHealth {
    let programs = engines.health();
    match record.driver {
        DriverKind::Claude | DriverKind::Http => {
            let account = Account::from(record);
            let auth = health::auth_of(
                &account,
                accounts.use_of(&account.id).as_ref(),
                record.enabled && accounts.logins.logged_in(&account),
            );
            health::runtime(programs.claude().as_ref(), auth)
        }
        DriverKind::Acp => programs
            .instance_health(record.id.as_str())
            .unwrap_or_else(|| health::runtime(programs.acp().as_ref(), AuthState::Unknown)),
        DriverKind::Codex => programs
            .instance_health(record.id.as_str())
            .unwrap_or_else(|| health::runtime(programs.codex().as_ref(), AuthState::Unknown)),
        DriverKind::OpenCode => programs
            .instance_health(record.id.as_str())
            .unwrap_or_else(|| health::runtime(programs.opencode().as_ref(), AuthState::Unknown)),
        DriverKind::Other(_) => RuntimeHealth::default(),
    }
}

/// An instance as the wire carries it.
#[must_use]
pub fn wire(view: ProviderInstanceView) -> ProviderInstance {
    let h = view.health;
    ProviderInstance {
        id: view.id.to_string(),
        driver: ProviderDriver::from(view.driver.as_str()),
        continuation_family: view.continuation_family,
        device: view.device,
        label: view.label,
        initials: view.initials,
        accent: view.accent.map(String::from),
        enabled: view.enabled,
        order: view.order,
        groups: view.groups,
        groups_only: view.groups_only,
        opt_in: view.opt_in,
        used_5h: None,
        used_7d: None,
        limited_until: None,
        limited_why: None,
        health: ProviderHealth {
            installed: h.installed,
            version: h.version,
            auth: ProviderAuth::from(h.auth.word()),
            auth_detail: h.auth.detail().map(str::to_owned),
            checked_at: h
                .checked_at
                .map(|t| WireTime::new(t.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())),
            error: h.error,
        },
        source: ProviderSource::from(match view.source {
            InstanceSource::Runner => "runner",
            InstanceSource::Server => "server",
        }),
        config: BTreeMap::new(),
        secrets: BTreeMap::new(),
        env: Vec::new(),
        modes: Vec::new(),
        registry: None,
        models: Vec::new(),
        available: None,
        why: None,
        mode_choices: Vec::new(),
    }
}

/// One instance of this runner (`device`) with its health, as the wire carries it: its config
/// fields, whether each secret is set (with a masked hint), its environment (a sensitive
/// variable's state only) and its modes. Never a secret's value.
#[must_use]
pub fn instance(
    record: &ProviderRecord,
    accounts: &Accounts,
    engines: &Engines,
    device: &str,
) -> ProviderInstance {
    instance_with_registry(record, accounts, engines, device, None)
}

/// One instance of this runner (`device`) with its health and registry update metadata.
#[must_use]
pub fn instance_with_registry(
    record: &ProviderRecord,
    accounts: &Accounts,
    engines: &Engines,
    device: &str,
    registry: Option<&AcpRegistrySource>,
) -> ProviderInstance {
    let health = health_of(record, accounts, engines);
    let mut out = wire(ProviderInstanceView::of(record, device, health));
    if let Some(u) = accounts.use_of(record.id.as_str()) {
        out.used_5h = u.used5h;
        out.used_7d = u.used7d;
        if accounts::limited(Some(&u)) {
            out.limited_until = u.limited_until.map(WireTime::new);
            out.limited_why = u.limited_why;
        }
    }
    with_config(&mut out, record, accounts.providers().secrets());
    out.registry = registry_info(record, registry);
    out
}

fn registry_info(
    record: &ProviderRecord,
    registry: Option<&AcpRegistrySource>,
) -> Option<ProviderRegistryInfo> {
    let pin = record.registry.as_ref()?;
    let latest_version = registry.and_then(|src| src.latest_version(&pin.agent_id));
    let update_available = latest_version
        .as_deref()
        .is_some_and(|latest| latest != pin.version);
    Some(ProviderRegistryInfo {
        agent_id: pin.agent_id.clone(),
        installed_version: pin.version.clone(),
        latest_version,
        update_available,
        distribution: RegistryDistribution::from(pin.distribution.as_str()),
        sha256: pin.sha256.clone(),
        icon: pin.icon.clone(),
        sandbox: SandboxMode::from(pin.sandbox.word()),
    })
}

/// Fills `out`'s config, secrets, environment and modes from `record`, each secret's state read
/// from `secrets`.
pub fn with_config(out: &mut ProviderInstance, record: &ProviderRecord, secrets: &FileSecretStore) {
    let state = |key: Option<&str>| {
        let value = key.and_then(|k| {
            secrets.get(k).unwrap_or_else(|e| {
                tracing::warn!("providers: {e}");
                None
            })
        });
        SecretState {
            set: value.is_some(),
            hint: value.as_deref().map(hint),
        }
    };
    out.config = record
        .config_values()
        .into_iter()
        .map(|(k, v)| (k, config_to_wire(v)))
        .collect();
    let stored = record.secret_fields();
    out.secrets = record.descriptor().map_or_else(
        |_| BTreeMap::new(),
        |d| {
            d.fields
                .iter()
                .filter(|f| f.control == Control::Secret)
                .map(|f| {
                    (
                        f.key.to_owned(),
                        state(stored.get(f.key).map(String::as_str)),
                    )
                })
                .collect()
        },
    );
    out.env = record
        .env
        .iter()
        .map(|e| EnvView {
            name: e.name.clone(),
            sensitive: e.sensitive(),
            value: if e.sensitive() { None } else { e.value.clone() },
            secret: e.secret.as_deref().map(|k| state(Some(k))),
        })
        .collect();
    out.modes = record
        .modes
        .iter()
        .map(|m| AccessMode::from(m.word()))
        .collect();
}

fn config_to_wire(v: ConfigValue) -> wire_types::ConfigValue {
    match v {
        ConfigValue::Text(t) => wire_types::ConfigValue::Text(t),
        ConfigValue::List(l) => wire_types::ConfigValue::List(l),
    }
}

/// A write as the wire carries it, as the rules take it.
///
/// # Errors
/// A mode isn't one this runner knows, in words.
pub fn write_of(w: &wire_types::ProviderWrite) -> Result<ProviderWrite, String> {
    let modes = w
        .modes
        .as_ref()
        .map(|modes| {
            modes
                .iter()
                .map(|m| {
                    RuntimeMode::parse(m.as_str())
                        .ok_or_else(|| format!("{} is not an access mode", m.as_str()))
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .transpose()?;
    Ok(ProviderWrite {
        enabled: w.enabled,
        label: w.label.clone(),
        accent: w.accent.clone(),
        config: w.config.as_ref().map(|c| {
            c.iter()
                .map(|(k, v)| {
                    let v = match v {
                        wire_types::ConfigValue::Text(t) => ConfigValue::Text(t.clone()),
                        wire_types::ConfigValue::List(l) => ConfigValue::List(l.clone()),
                    };
                    (k.clone(), v)
                })
                .collect()
        }),
        env: w.env.as_ref().map(|env| {
            env.iter()
                .map(|e| EnvWrite {
                    name: e.name.clone(),
                    value: e.value.clone(),
                    sensitive: e.sensitive,
                })
                .collect()
        }),
        modes,
        order: w.order,
        groups: w.groups.clone(),
        groups_only: w.groups_only,
        opt_in: w.opt_in,
    })
}

/// Every instance of this runner (`device`), in failover order, with its health.
///
/// # Errors
/// The providers file is wrong.
pub fn instances(
    accounts: &Accounts,
    engines: &Engines,
    device: &str,
) -> Result<Vec<ProviderInstance>, ProvidersError> {
    instances_with_registry(accounts, engines, device, None)
}

/// Every instance of this runner (`device`), in failover order, with its health and registry
/// update metadata.
///
/// # Errors
/// The providers file is wrong.
pub fn instances_with_registry(
    accounts: &Accounts,
    engines: &Engines,
    device: &str,
    registry: Option<&AcpRegistrySource>,
) -> Result<Vec<ProviderInstance>, ProvidersError> {
    let records = accounts.providers().read()?;
    let default = accounts.default_account();
    Ok(failover_order(records, default.as_deref())
        .iter()
        .map(|r| instance_with_registry(r, accounts, engines, device, registry))
        .collect())
}

#[cfg(test)]
mod tests {
    use opensecond_core::providers::InstanceId;

    use super::*;

    fn record(id: &str, driver: DriverKind, order: Option<i64>) -> ProviderRecord {
        let mut r = ProviderRecord::new(InstanceId::new(id).unwrap(), driver, id);
        r.order = order;
        r
    }

    #[test]
    fn instances_list_in_failover_order() {
        let mut opt = record("opt", DriverKind::Claude, Some(0));
        opt.opt_in = true;
        let list = vec![
            record("acp", DriverKind::Acp, None),
            record("personal", DriverKind::Claude, Some(4)),
            opt,
            record("team", DriverKind::Claude, Some(2)),
            record("dev1", DriverKind::Claude, Some(1)),
            record("dev2", DriverKind::Claude, Some(1)),
            record("loose", DriverKind::Http, None),
        ];
        let ids = |default| {
            failover_order(list.clone(), default)
                .iter()
                .map(|r| r.id.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(None),
            ["dev1", "dev2", "team", "personal", "loose", "opt", "acp"]
        );
        assert_eq!(
            ids(Some("personal")),
            ["personal", "dev1", "dev2", "team", "loose", "opt", "acp"]
        );
    }

    #[test]
    fn health_reads_as_the_wire_says_it() {
        let r = record("dev1", DriverKind::Claude, Some(1));
        let health = RuntimeHealth {
            installed: true,
            version: Some("2.1.341".to_owned()),
            auth: AuthState::Authenticated(Some("max".to_owned())),
            checked_at: Some("2026-12-10T10:00:00Z".parse().unwrap()),
            error: None,
        };
        let w = wire(ProviderInstanceView::of(&r, "pc", health));
        let json = serde_json::to_value(&w).unwrap();
        assert_eq!(json["health"]["auth"], "authenticated");
        assert_eq!(json["health"]["authDetail"], "max");
        assert_eq!(json["health"]["checkedAt"], "2026-12-10T10:00:00.000Z");
        assert_eq!(json["source"], "runner");
        assert_eq!(json["initials"], "DE");
    }

    #[tokio::test]
    async fn wire_and_instance_include_family_opt_in_and_live_telemetry() {
        use std::collections::BTreeMap;

        use crate::accounts::{Logins, UseChange, from_now};
        use crate::config::Config;
        use crate::engine::claude::ClaudeCode;

        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("runner");
        std::fs::create_dir_all(&home).unwrap();
        let h_str = home.display().to_string();
        let u_str = dir.path().display().to_string();
        let env = move |k: &str| match k {
            "OPENSECOND_RUNNER_HOME" => Some(h_str.clone()),
            "HOME" => Some(u_str.clone()),
            _ => None,
        };
        let config = Config::load(&env, "pc").unwrap();
        let logins = Logins::new(dir.path().to_path_buf(), dir.path().join("secrets"), false);
        let claude = std::sync::Arc::new(
            ClaudeCode::new(config.agent_command.clone())
                .with_prompts_dir(config.home.join("prompts")),
        );
        let accounts = Accounts::in_memory(&config, logins, claude.clone())
            .await
            .unwrap();
        let engines = Engines::claude_only(claude).with_providers(accounts.providers().clone());

        let mut cdx = record("cdx-work", DriverKind::Codex, Some(2));
        cdx.codex_home = Some("~/shared-codex".to_owned());
        cdx.shadow_home = Some("~/.codex-work".to_owned());
        cdx.opt_in = true;
        cdx.groups = vec!["work".to_owned()];
        cdx.groups_only = true;
        accounts.providers().write(&[cdx.clone()]).unwrap();

        accounts
            .save(
                "cdx-work",
                UseChange {
                    used5h: Some(42.0),
                    used7d: Some(15.5),
                    ..UseChange::default()
                },
            )
            .await;
        let future = from_now(std::time::Duration::from_mins(20));
        accounts
            .mark_limited("cdx-work", Some(future), "rate_limit_exceeded")
            .await;

        let inst = instance_with_registry(&cdx, &accounts, &engines, "pc", None);
        assert_eq!(inst.continuation_family, "codex:~/shared-codex");
        assert!(inst.opt_in);
        assert_eq!(inst.used_5h, Some(42.0));
        assert_eq!(inst.used_7d, Some(15.5));
        assert!(inst.limited_until.is_some());
        assert_eq!(inst.limited_why.as_deref(), Some("rate_limit_exceeded"));

        accounts.clear_limit("cdx-work").await;
        let cleared = instance_with_registry(&cdx, &accounts, &engines, "pc", None);
        assert_eq!(cleared.limited_until, None);
        assert_eq!(cleared.limited_why, None);

        let w = write_of(&wire_types::ProviderWrite {
            order: Some(5),
            groups: Some(vec!["team".to_owned()]),
            groups_only: Some(true),
            opt_in: Some(true),
            config: Some(BTreeMap::new()),
            ..wire_types::ProviderWrite::default()
        })
        .unwrap();
        assert_eq!(w.order, Some(5));
        assert_eq!(w.groups, Some(vec!["team".to_owned()]));
        assert_eq!(w.groups_only, Some(true));
        assert_eq!(w.opt_in, Some(true));
    }
}
