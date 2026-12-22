//! Scoped SQLite persistence over `PluginStoreHandle` (`plugin_perceive_*` tables and
//! `plugin:perceive:*` settings). Never persists secret API keys or model weight blobs.

use opensecond_core::{MessageId, RoomId};
use opensecond_perceive::{
    CascadeAction, PerceptionDecision, PerceptionEngine, PerceptionSnapshot, ScopeId,
};
use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SqlParam, SqlRow};
use serde_json::Value;

use crate::backend::{BackendKind, PerceiveBootstrapConfig};
use crate::dto::{PerceiveConfigView, PerceiveDecisionView};
use crate::manifest::{
    CalibrationArtifact, RECOMMENDED_MODEL_ID, RECOMMENDED_MODEL_VERSION, normalize_sha256_hex,
};

const KEY_BACKEND: &str = "backend";
const KEY_INJECT_TURN_CONTEXT: &str = "injectTurnContext";
const KEY_OBSERVE_TURNS: &str = "observeTurns";
const KEY_MODEL_ID: &str = "modelId";
const KEY_MODEL_VERSION: &str = "modelVersion";
const KEY_QUANTIZATION: &str = "quantization";
const KEY_LOCAL_ENDPOINT_URL: &str = "localEndpointUrl";
const KEY_HOSTED_ENDPOINT_URL: &str = "hostedEndpointUrl";
const KEY_API_KEY_ENV: &str = "apiKeyEnv";
const KEY_MODEL_PATH: &str = "modelPath";
const KEY_EXPECTED_SHA256: &str = "expectedSha256";
const KEY_MANIFEST_PATH: &str = "manifestPath";
const KEY_CALIBRATION_PATH: &str = "calibrationPath";
const KEY_INFERENCE_TIMEOUT_MS: &str = "inferenceTimeoutMs";
const KEY_MAX_CONTEXT_TOKENS: &str = "maxContextTokens";

pub(crate) const DEFAULT_INFERENCE_TIMEOUT_MS: u64 = 2_500;
pub(crate) const DEFAULT_MAX_CONTEXT_TOKENS: usize = 240;
const MAX_DECISIONS_KEPT: usize = 256;

/// Canonical `opensecond_perceive::ScopeId` for an OpenSecond room.
#[must_use]
pub(crate) fn room_scope(room: RoomId) -> ScopeId {
    ScopeId::new(format!("room:{}", room.get()))
}

/// Parses a room id from a `"room:<id>"` scope string.
#[must_use]
pub(crate) fn parse_room_from_scope(scope: &str) -> Option<i64> {
    scope
        .strip_prefix("room:")
        .and_then(|rest| rest.parse::<i64>().ok())
        .filter(|&id| id >= 1)
}

/// Default configuration for fresh installs (disabled-by-default, fail-open, zero bundled weights).
#[must_use]
pub(crate) fn default_config() -> PerceiveConfigView {
    PerceiveConfigView {
        backend: BackendKind::Disabled,
        inject_turn_context: true,
        observe_turns: true,
        model_id: RECOMMENDED_MODEL_ID.to_owned(),
        model_version: RECOMMENDED_MODEL_VERSION.to_owned(),
        quantization: None,
        local_endpoint_url: None,
        hosted_endpoint_url: None,
        api_key_env: None,
        model_path: None,
        expected_sha256: None,
        manifest_path: None,
        calibration_path: None,
        inference_timeout_ms: DEFAULT_INFERENCE_TIMEOUT_MS,
        max_context_tokens: DEFAULT_MAX_CONTEXT_TOKENS,
    }
}

/// Durable adapter storing Perceive configuration, calibrated engine snapshots, and
/// dual-track decisions inside `plugin_perceive_*` SQLite tables.
#[derive(Clone, Debug)]
pub(crate) struct PerceivePersistence {
    store: PluginStoreHandle,
}

impl PerceivePersistence {
    pub(crate) fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    #[expect(
        dead_code,
        reason = "convenience wrapper retained for tests and callers without bootstrap defaults"
    )]
    pub(crate) async fn load_config(&self) -> Result<PerceiveConfigView, PluginError> {
        self.load_config_with_defaults(&PerceiveBootstrapConfig::default())
            .await
    }

    pub(crate) async fn load_config_with_defaults(
        &self,
        defaults: &PerceiveBootstrapConfig,
    ) -> Result<PerceiveConfigView, PluginError> {
        let mut cfg = default_config();
        let stored_backend = self
            .store
            .get_setting_as::<BackendKind>(KEY_BACKEND)
            .await?;
        if stored_backend.is_none() {
            apply_bootstrap_defaults(&mut cfg, defaults);
        }
        if let Some(backend) = stored_backend {
            cfg.backend = backend;
        }
        if let Some(inject) = self
            .store
            .get_setting_as::<bool>(KEY_INJECT_TURN_CONTEXT)
            .await?
        {
            cfg.inject_turn_context = inject;
        }
        if let Some(observe) = self.store.get_setting_as::<bool>(KEY_OBSERVE_TURNS).await? {
            cfg.observe_turns = observe;
        }
        if let Some(model_id) = self.store.get_setting_as::<String>(KEY_MODEL_ID).await?
            && !model_id.trim().is_empty()
        {
            cfg.model_id = model_id;
        }
        if let Some(model_version) = self
            .store
            .get_setting_as::<String>(KEY_MODEL_VERSION)
            .await?
            && !model_version.trim().is_empty()
        {
            cfg.model_version = model_version;
        }
        if let Some(q) = self.get_opt_string(KEY_QUANTIZATION).await? {
            cfg.quantization = Some(q);
        } else if stored_backend.is_some() {
            cfg.quantization = None;
        }
        if let Some(u) = self.get_opt_string(KEY_LOCAL_ENDPOINT_URL).await? {
            cfg.local_endpoint_url = Some(u);
        } else if stored_backend.is_some() {
            cfg.local_endpoint_url = None;
        }
        if let Some(u) = self.get_opt_string(KEY_HOSTED_ENDPOINT_URL).await? {
            cfg.hosted_endpoint_url = Some(u);
        } else if stored_backend.is_some() {
            cfg.hosted_endpoint_url = None;
        }
        if let Some(v) = self.get_opt_string(KEY_API_KEY_ENV).await? {
            cfg.api_key_env = Some(v);
        } else if stored_backend.is_some() {
            cfg.api_key_env = None;
        }
        if let Some(p) = self.get_opt_string(KEY_MODEL_PATH).await? {
            cfg.model_path = Some(p);
        } else if stored_backend.is_some() {
            cfg.model_path = None;
        }
        if let Some(s) = self.get_opt_string(KEY_EXPECTED_SHA256).await? {
            cfg.expected_sha256 = Some(s);
        } else if stored_backend.is_some() {
            cfg.expected_sha256 = None;
        }
        if let Some(p) = self.get_opt_string(KEY_MANIFEST_PATH).await? {
            cfg.manifest_path = Some(p);
        } else if stored_backend.is_some() {
            cfg.manifest_path = None;
        }
        if let Some(p) = self.get_opt_string(KEY_CALIBRATION_PATH).await? {
            cfg.calibration_path = Some(p);
        } else if stored_backend.is_some() {
            cfg.calibration_path = None;
        }
        if let Some(timeout) = self
            .store
            .get_setting_as::<u64>(KEY_INFERENCE_TIMEOUT_MS)
            .await?
        {
            cfg.inference_timeout_ms = timeout.clamp(250, 30_000);
        }
        if let Some(tokens) = self
            .store
            .get_setting_as::<usize>(KEY_MAX_CONTEXT_TOKENS)
            .await?
        {
            cfg.max_context_tokens = tokens.clamp(64, 1_000);
        }
        Ok(cfg)
    }

    pub(crate) async fn save_config(&self, cfg: &PerceiveConfigView) -> Result<(), PluginError> {
        self.store.set_setting_as(KEY_BACKEND, &cfg.backend).await?;
        self.store
            .set_setting_as(KEY_INJECT_TURN_CONTEXT, &cfg.inject_turn_context)
            .await?;
        self.store
            .set_setting_as(KEY_OBSERVE_TURNS, &cfg.observe_turns)
            .await?;
        self.store
            .set_setting_as(KEY_MODEL_ID, &cfg.model_id)
            .await?;
        self.store
            .set_setting_as(KEY_MODEL_VERSION, &cfg.model_version)
            .await?;
        self.set_opt_string(KEY_QUANTIZATION, cfg.quantization.as_deref())
            .await?;
        self.set_opt_string(KEY_LOCAL_ENDPOINT_URL, cfg.local_endpoint_url.as_deref())
            .await?;
        self.set_opt_string(KEY_HOSTED_ENDPOINT_URL, cfg.hosted_endpoint_url.as_deref())
            .await?;
        self.set_opt_string(KEY_API_KEY_ENV, cfg.api_key_env.as_deref())
            .await?;
        self.set_opt_string(KEY_MODEL_PATH, cfg.model_path.as_deref())
            .await?;
        self.set_opt_string(KEY_EXPECTED_SHA256, cfg.expected_sha256.as_deref())
            .await?;
        self.set_opt_string(KEY_MANIFEST_PATH, cfg.manifest_path.as_deref())
            .await?;
        self.set_opt_string(KEY_CALIBRATION_PATH, cfg.calibration_path.as_deref())
            .await?;
        self.store
            .set_setting_as(KEY_INFERENCE_TIMEOUT_MS, &cfg.inference_timeout_ms)
            .await?;
        self.store
            .set_setting_as(KEY_MAX_CONTEXT_TOKENS, &cfg.max_context_tokens)
            .await?;
        Ok(())
    }

    async fn get_opt_string(&self, key: &str) -> Result<Option<String>, PluginError> {
        Ok(self
            .store
            .get_setting_as::<String>(key)
            .await?
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()))
    }

    async fn set_opt_string(&self, key: &str, value: Option<&str>) -> Result<(), PluginError> {
        match value.map(str::trim).filter(|s| !s.is_empty()) {
            Some(v) => self.store.set_setting_as(key, &v.to_owned()).await,
            None => self.store.delete_setting(key).await,
        }
    }

    pub(crate) async fn load_engine(
        &self,
        scope: &ScopeId,
    ) -> Result<PerceptionEngine, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT snapshot_json FROM plugin_perceive_snapshots WHERE scope = ? LIMIT 1",
                vec![SqlParam::Text(scope.as_str().to_owned())],
            )
            .await?;

        let Some(row) = rows.into_iter().next() else {
            return Ok(PerceptionEngine::new(scope.clone()));
        };

        let raw = row_str(&row, "snapshot_json")?;
        let snapshot: PerceptionSnapshot = serde_json::from_str(&raw)
            .map_err(|err| PluginError::Storage(format!("corrupt perceive snapshot: {err}")))?;
        PerceptionEngine::from_snapshot(snapshot)
            .map_err(|err| PluginError::Storage(format!("invalid perceive snapshot: {err}")))
    }

    pub(crate) async fn save_engine(
        &self,
        room: Option<RoomId>,
        engine: &PerceptionEngine,
        updated_at_secs: i64,
    ) -> Result<(), PluginError> {
        let snapshot = engine.export_snapshot();
        let snapshot_json = serde_json::to_string(&snapshot).map_err(|err| {
            PluginError::Storage(format!("failed serializing perceive snapshot: {err}"))
        })?;
        let room_param = room.map_or(SqlParam::Null, |r| SqlParam::Integer(r.get()));

        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_perceive_snapshots \
                 (scope, room_id, snapshot_json, updated_at_secs) \
                 VALUES (?, ?, ?, ?)",
                vec![
                    SqlParam::Text(snapshot.scope.as_str().to_owned()),
                    room_param,
                    SqlParam::Text(snapshot_json),
                    SqlParam::Integer(updated_at_secs),
                ],
            )
            .await?;
        Ok(())
    }

    pub(crate) async fn reset_online_platt_all(
        &self,
        cal: &CalibrationArtifact,
        updated_at_secs: i64,
    ) -> Result<usize, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT room_id, snapshot_json FROM plugin_perceive_snapshots",
                Vec::new(),
            )
            .await?;
        let mut reset_count = 0_usize;
        for row in rows {
            let raw = row_str(&row, "snapshot_json")?;
            let mut snapshot: PerceptionSnapshot = serde_json::from_str(&raw)
                .map_err(|err| PluginError::Storage(format!("corrupt perceive snapshot: {err}")))?;
            snapshot.feedback_count = 0;
            apply_calibration_to_snapshot(&mut snapshot, cal, true)
                .map_err(PluginError::Storage)?;
            let engine = PerceptionEngine::from_snapshot(snapshot)
                .map_err(|err| PluginError::Storage(format!("invalid perceive snapshot: {err}")))?;
            let room = row.get("room_id").and_then(Value::as_i64).map(RoomId::new);
            self.save_engine(room, &engine, updated_at_secs).await?;
            reset_count += 1;
        }
        Ok(reset_count)
    }

    pub(crate) async fn record_decision(
        &self,
        room: Option<RoomId>,
        message_id: Option<MessageId>,
        decision: &PerceptionDecision,
    ) -> Result<(), PluginError> {
        let decision_json = serde_json::to_string(decision).map_err(|err| {
            PluginError::Storage(format!("failed serializing perceive decision: {err}"))
        })?;
        let dialogue_act = decision
            .candidate_lift
            .as_ref()
            .map(|lift| lift.track_a.dialogue_act.as_str().to_owned());
        let modality = decision
            .candidate_lift
            .as_ref()
            .map(|lift| lift.track_a.modality.as_str().to_owned());
        let cascade_label = cascade_action_label(&decision.cascade_action);
        let mutated_count = i64::try_from(decision.mutated_belief_count()).unwrap_or(i64::MAX);
        let quarantined_count =
            i64::try_from(decision.fan_out.provenance.quarantined_count).unwrap_or(i64::MAX);

        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_perceive_decisions \
                 (decision_id, scope, room_id, envelope_id, message_id, social_tone, summary_notes, \
                  dialogue_act, modality, cascade_action, calibrated_confidence, mutated_claims, \
                  quarantined_claims, requires_escalation, saturated, decision_json, created_at_secs) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(decision.decision_id.as_str().to_owned()),
                    SqlParam::Text(decision.scope.as_str().to_owned()),
                    room.map_or(SqlParam::Null, |r| SqlParam::Integer(r.get())),
                    SqlParam::Text(decision.envelope_id.as_str().to_owned()),
                    message_id.map_or(SqlParam::Null, |m| SqlParam::Integer(m.get())),
                    SqlParam::Text(decision.social_signal.social_tone.as_str().to_owned()),
                    SqlParam::Text(decision.social_signal.summary_notes.clone()),
                    dialogue_act.into(),
                    modality.into(),
                    SqlParam::Text(cascade_label.to_owned()),
                    SqlParam::Real(decision.calibrated_confidence),
                    SqlParam::Integer(mutated_count),
                    SqlParam::Integer(quarantined_count),
                    SqlParam::from(decision.fan_out.wake.requires_escalation),
                    SqlParam::from(decision.saturation_report.is_saturated),
                    SqlParam::Text(decision_json),
                    SqlParam::Integer(decision.timestamp.as_secs()),
                ],
            )
            .await?;

        self.prune_decisions().await
    }

    async fn prune_decisions(&self) -> Result<(), PluginError> {
        let offset = i64::try_from(MAX_DECISIONS_KEPT).unwrap_or(256);
        let stale = self
            .store
            .query(
                "SELECT decision_id FROM plugin_perceive_decisions \
                 ORDER BY created_at_secs DESC, decision_id DESC \
                 LIMIT 64 OFFSET ?",
                vec![SqlParam::Integer(offset)],
            )
            .await?;
        for row in stale {
            if let Ok(id) = row_str(&row, "decision_id") {
                let _ = self
                    .store
                    .execute(
                        "DELETE FROM plugin_perceive_decisions WHERE decision_id = ?",
                        vec![SqlParam::Text(id)],
                    )
                    .await?;
            }
        }
        Ok(())
    }

    pub(crate) async fn list_decisions(
        &self,
        room_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<PerceiveDecisionView>, PluginError> {
        let capped = i64::try_from(limit.clamp(1, 100)).unwrap_or(20);
        let rows = if let Some(room) = room_id {
            self.store
                .query(
                    "SELECT decision_json FROM plugin_perceive_decisions \
                     WHERE room_id = ? \
                     ORDER BY created_at_secs DESC, decision_id DESC \
                     LIMIT ?",
                    vec![SqlParam::Integer(room), SqlParam::Integer(capped)],
                )
                .await?
        } else {
            self.store
                .query(
                    "SELECT decision_json FROM plugin_perceive_decisions \
                     ORDER BY created_at_secs DESC, decision_id DESC \
                     LIMIT ?",
                    vec![SqlParam::Integer(capped)],
                )
                .await?
        };

        rows.iter()
            .map(|row| {
                let raw = row_str(row, "decision_json")?;
                let decision: PerceptionDecision = serde_json::from_str(&raw).map_err(|err| {
                    PluginError::Storage(format!("corrupt perceive decision JSON: {err}"))
                })?;
                Ok(decision_to_view(&decision))
            })
            .collect()
    }

    pub(crate) async fn count_decisions(&self) -> Result<usize, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT COUNT(*) AS cnt FROM plugin_perceive_decisions",
                Vec::new(),
            )
            .await?;
        let cnt = rows
            .first()
            .and_then(|r| r.get("cnt"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0);
        Ok(usize::try_from(cnt).unwrap_or(0))
    }
}

pub(crate) fn apply_calibration_to_snapshot(
    snapshot: &mut PerceptionSnapshot,
    cal: &CalibrationArtifact,
    force_platt: bool,
) -> Result<(), String> {
    snapshot.thresholds = cal
        .to_conformal_thresholds()
        .map_err(|err| err.to_string())?;
    if force_platt || snapshot.feedback_count == 0 {
        snapshot.calibrator = cal.to_platt_calibrator().map_err(|err| err.to_string())?;
    }
    if let Some(feature) = cal.confidence_feature {
        snapshot.config.confidence_feature = feature;
    }
    if let Some(margin) = cal.min_mutation_margin {
        snapshot.config.cascade.min_mutation_margin = margin;
    }
    if let Some(alpha) = cal.target_risk_alpha {
        snapshot.config.target_risk_alpha = alpha;
    }
    Ok(())
}

fn apply_bootstrap_defaults(cfg: &mut PerceiveConfigView, defaults: &PerceiveBootstrapConfig) {
    if let Some(backend) = defaults.backend {
        cfg.backend = backend;
    } else if defaults.local_endpoint_url.is_some() {
        cfg.backend = BackendKind::LocalLlamaCpp;
    } else if defaults.hosted_endpoint_url.is_some() {
        cfg.backend = BackendKind::HostedHttp;
    }
    if let Some(model_id) = defaults
        .model_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        model_id.clone_into(&mut cfg.model_id);
    }
    if let Some(version) = defaults
        .model_version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        version.clone_into(&mut cfg.model_version);
    }
    for (target, src) in [
        (&mut cfg.quantization, &defaults.quantization),
        (&mut cfg.local_endpoint_url, &defaults.local_endpoint_url),
        (&mut cfg.hosted_endpoint_url, &defaults.hosted_endpoint_url),
        (&mut cfg.api_key_env, &defaults.api_key_env),
        (&mut cfg.model_path, &defaults.model_path),
        (&mut cfg.manifest_path, &defaults.manifest_path),
        (&mut cfg.calibration_path, &defaults.calibration_path),
    ] {
        if let Some(val) = src.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            *target = Some(val.to_owned());
        }
    }
    if let Some(sha) = defaults
        .expected_sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        cfg.expected_sha256 = Some(normalize_sha256_hex(sha).unwrap_or_else(|_| sha.to_owned()));
    }
    if let Some(timeout) = defaults.inference_timeout_ms {
        cfg.inference_timeout_ms = timeout.clamp(250, 30_000);
    }
    if let Some(tokens) = defaults.max_context_tokens {
        cfg.max_context_tokens = tokens.clamp(64, 1_000);
    }
}

pub(crate) fn cascade_action_label(action: &CascadeAction) -> &'static str {
    match action {
        CascadeAction::AcceptLocal => "accept_local",
        CascadeAction::Escalate { .. } => "escalate",
        CascadeAction::Abstain { .. } => "abstain",
    }
}

pub(crate) fn decision_to_view(decision: &PerceptionDecision) -> PerceiveDecisionView {
    PerceiveDecisionView {
        decision_id: decision.decision_id.as_str().to_owned(),
        envelope_id: decision.envelope_id.as_str().to_owned(),
        scope: decision.scope.as_str().to_owned(),
        room_id: parse_room_from_scope(decision.scope.as_str()),
        social_tone: decision.social_signal.social_tone.as_str().to_owned(),
        summary_notes: decision.social_signal.summary_notes.clone(),
        dialogue_act: decision
            .candidate_lift
            .as_ref()
            .map(|lift| lift.track_a.dialogue_act.as_str().to_owned()),
        modality: decision
            .candidate_lift
            .as_ref()
            .map(|lift| lift.track_a.modality.as_str().to_owned()),
        cascade_action: cascade_action_label(&decision.cascade_action).to_owned(),
        calibrated_confidence: decision.calibrated_confidence,
        raw_confidence_score: decision.raw_confidence_score,
        mutation_gate_margin: decision.margin_signal.mutation_gate_margin,
        mutated_claims: decision.mutated_belief_count(),
        quarantined_claims: decision.fan_out.provenance.quarantined_count,
        requires_escalation: decision.fan_out.wake.requires_escalation,
        saturated: decision.saturation_report.is_saturated,
        latency_ms: decision.latency_ms,
        created_at: decision.timestamp.as_secs(),
    }
}

fn row_str(row: &SqlRow, key: &str) -> Result<String, PluginError> {
    match row.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(other) => Err(PluginError::Storage(format!(
            "expected string column '{key}', got {other}"
        ))),
        None => Err(PluginError::Storage(format!(
            "missing column '{key}' in perceive store row"
        ))),
    }
}
