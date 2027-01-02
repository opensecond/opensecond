//! Server host implementation of [`opensecond_plugin_sdk::FleetBatchPort`].
//!
//! Bridges microkernel fleet scheduling plugins to [`MachineService`], [`RunnerService`], and
//! [`Secrets`] so plugins can inspect paired machine health/capabilities and run detached batch
//! commands with just-in-time secret resolution (never persisting raw secret values in plugin
//! SQLite tables).

use std::collections::BTreeMap;

use futures_util::StreamExt as _;
use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::secrets::Secrets;
use opensecond_plugin_sdk::{
    FleetBatchLogChunk, FleetBatchPort, FleetBatchRunStatus, FleetBatchStartRequest,
    FleetMachineInfo, PluginError,
};
use serde_json::{Value, json};

use crate::services::machines::MachineService;
use crate::services::runner_api::Verb;
use crate::services::runners::RunnerService;

/// Maximum artifact download size accepted from a runner (256 MiB).
const MAX_ARTIFACT_DOWNLOAD_BYTES: usize = 256 * 1024 * 1024;

/// Kernel host bridge implementing [`FleetBatchPort`] over [`MachineService`], [`RunnerService`],
/// and [`Secrets`].
#[derive(Clone, Debug)]
pub struct ServerFleetBatchPort {
    machines: MachineService,
    runners: RunnerService,
    secrets: Secrets,
}

impl ServerFleetBatchPort {
    /// Creates a new [`ServerFleetBatchPort`].
    #[must_use]
    pub const fn new(machines: MachineService, runners: RunnerService, secrets: Secrets) -> Self {
        Self {
            machines,
            runners,
            secrets,
        }
    }
}

impl FleetBatchPort for ServerFleetBatchPort {
    fn list_machines(&self) -> BoxFuture<'_, Result<Vec<FleetMachineInfo>, PluginError>> {
        Box::pin(async move {
            self.machines
                .fleet_batch_machines()
                .await
                .map_err(|e| PluginError::Internal(format!("list fleet machines: {e}")))
        })
    }

    fn start_batch_run<'a>(
        &'a self,
        machine: &'a str,
        req: FleetBatchStartRequest,
    ) -> BoxFuture<'a, Result<FleetBatchRunStatus, PluginError>> {
        Box::pin(async move {
            let mut resolved_secrets = BTreeMap::new();
            for secret_ref in &req.secret_refs {
                let key = secret_ref.strip_prefix("vault:").unwrap_or(secret_ref);
                let val = self.secrets.read(key).await;
                if val.is_empty() {
                    return Err(PluginError::Internal(format!("missing host secret: {key}")));
                }
                let env_name = key.to_ascii_uppercase().replace('-', "_");
                resolved_secrets.insert(env_name, val);
            }

            let payload = json!({
                "runId": req.run_id,
                "source": req.source,
                "command": req.command,
                "env": req.env,
                "secrets": resolved_secrets,
                "maxSecs": req.max_secs,
                "keepGlobs": req.keep_globs,
                "cacheKey": req.cache_key,
                "gpuGranted": req.gpu_granted,
            });
            let answer = self
                .runners
                .api()
                .call(machine, Verb::Post, "/batch/runs", Some(payload))
                .await
                .map_err(|e| PluginError::Internal(format!("runner {machine} start_batch: {e}")))?;
            serde_json::from_value(answer)
                .map_err(|e| PluginError::Internal(format!("decode batch run status: {e}")))
        })
    }

    fn list_batch_runs<'a>(
        &'a self,
        machine: &'a str,
    ) -> BoxFuture<'a, Result<Vec<FleetBatchRunStatus>, PluginError>> {
        Box::pin(async move {
            let answer = self
                .runners
                .api()
                .call(machine, Verb::Get, "/batch/runs", None)
                .await
                .map_err(|e| PluginError::Internal(format!("runner {machine} list_batch: {e}")))?;
            let runs = answer
                .get("runs")
                .cloned()
                .unwrap_or(Value::Array(Vec::new()));
            serde_json::from_value(runs)
                .map_err(|e| PluginError::Internal(format!("decode batch runs list: {e}")))
        })
    }

    fn read_batch_log<'a>(
        &'a self,
        machine: &'a str,
        run_id: &'a str,
        offset: u64,
        limit: usize,
    ) -> BoxFuture<'a, Result<FleetBatchLogChunk, PluginError>> {
        Box::pin(async move {
            let path = format!("/batch/runs/{run_id}/log?offset={offset}&limit={limit}");
            let answer = self
                .runners
                .api()
                .call(machine, Verb::Get, &path, None)
                .await
                .map_err(|e| PluginError::Internal(format!("runner {machine} read_log: {e}")))?;
            serde_json::from_value(answer)
                .map_err(|e| PluginError::Internal(format!("decode batch log chunk: {e}")))
        })
    }

    fn cancel_batch_run<'a>(
        &'a self,
        machine: &'a str,
        run_id: &'a str,
    ) -> BoxFuture<'a, Result<FleetBatchRunStatus, PluginError>> {
        Box::pin(async move {
            let path = format!("/batch/runs/{run_id}/cancel");
            let answer = self
                .runners
                .api()
                .call(machine, Verb::Post, &path, None)
                .await
                .map_err(|e| {
                    PluginError::Internal(format!("runner {machine} cancel_batch: {e}"))
                })?;
            serde_json::from_value(answer)
                .map_err(|e| PluginError::Internal(format!("decode cancel status: {e}")))
        })
    }

    fn fetch_batch_artifact<'a>(
        &'a self,
        machine: &'a str,
        run_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, PluginError>> {
        Box::pin(async move {
            let path = format!("/batch/runs/{run_id}/artifacts");
            let mut stream = match self.runners.api().stream(machine, &path).await {
                Ok(stream) => stream,
                Err(crate::services::runner_api::RunnerError::Refused(msg))
                    if msg.contains("no artifacts") || msg.contains("not found") =>
                {
                    return Ok(None);
                }
                Err(e) => {
                    return Err(PluginError::Internal(format!(
                        "runner {machine} fetch_artifact: {e}"
                    )));
                }
            };
            let mut out = Vec::new();
            while let Some(chunk) = stream.next().await {
                let bytes = chunk.map_err(|e| {
                    PluginError::Internal(format!("runner {machine} artifact stream: {e}"))
                })?;
                if out.len().saturating_add(bytes.len()) > MAX_ARTIFACT_DOWNLOAD_BYTES {
                    return Err(PluginError::Internal(
                        "artifact exceeds 256 MiB download limit".to_owned(),
                    ));
                }
                out.extend_from_slice(&bytes);
            }
            if out.is_empty() {
                Ok(None)
            } else {
                Ok(Some(out))
            }
        })
    }

    fn ack_batch_run<'a>(
        &'a self,
        machine: &'a str,
        run_id: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            let path = format!("/batch/runs/{run_id}");
            drop(
                self.runners
                    .api()
                    .call(machine, Verb::Delete, &path, None)
                    .await
                    .map_err(|e| {
                        PluginError::Internal(format!("runner {machine} ack_batch: {e}"))
                    })?,
            );
            Ok(())
        })
    }

    fn has_secret<'a>(&'a self, secret_name: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            let key = secret_name.strip_prefix("vault:").unwrap_or(secret_name);
            !self.secrets.read(key).await.is_empty()
        })
    }
}
