//! Namespaced plugin events published onto `KernelEventBus` and bridged to `LiveHub` SSE.

use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::PluginError;

/// Publisher identifier stamped on kernel-emitted [`PluginEvent`]s.
pub const KERNEL_PLUGIN_ID: &str = "kernel";
/// Topic emitted when a bounded Thread's accountable owner is assigned or reassigned.
pub const TOPIC_THREAD_ASSIGNED: &str = "kernel.thread.assigned";
/// Topic emitted when a parent Thread delegates one or more child Threads.
pub const TOPIC_THREAD_DELEGATED: &str = "kernel.thread.delegated";
/// Topic emitted when a delegation group or child rollup is claimed for parent wake.
pub const TOPIC_DELEGATION_ROLLED_UP: &str = "kernel.delegation.rolled_up";
/// Topic emitted when a USD budget soft warning, hard brake, or ceiling refusal triggers.
pub const TOPIC_BUDGET_BRAKE: &str = "kernel.budget.brake";

/// Payload for [`TOPIC_THREAD_ASSIGNED`] (`kernel.thread.assigned`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadAssignedEvent {
    /// Bounded Thread room id.
    pub thread_id: i64,
    /// `"human"` or `"agent"`.
    pub assignee_kind: String,
    /// New assigned Agent id, when `assignee_kind == "agent"`.
    pub assignee_agent_id: Option<String>,
    /// Prior assigned Agent id, when previously assigned to an Agent.
    pub previous_agent_id: Option<String>,
    /// Incremented authoritative monotonic fence token.
    pub fence_token: u64,
    /// Owning Space id.
    pub space_id: i64,
}

/// Payload for [`TOPIC_THREAD_DELEGATED`] (`kernel.thread.delegated`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadDelegatedEvent {
    /// Created delegation group id.
    pub group_id: String,
    /// Parent bounded Thread room id.
    pub parent_thread_id: i64,
    /// Created child Thread room ids in batch order.
    pub child_thread_ids: Vec<i64>,
    /// Agent id that initiated the delegation.
    pub delegated_by_agent_id: String,
    /// Total USD cents reserved across child delegation holds.
    pub total_reserved_cents: u64,
}

/// Terminal outcome breakdown carried in [`DelegationRolledUpEvent`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DelegationTerminalCounts {
    /// Total children in the group.
    pub total: usize,
    /// Children ending in `completed`.
    pub completed: usize,
    /// Children ending in `failed`.
    pub failed: usize,
    /// Children ending in `canceled`.
    pub canceled: usize,
}

/// Payload for [`TOPIC_DELEGATION_ROLLED_UP`] (`kernel.delegation.rolled_up`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DelegationRolledUpEvent {
    /// Delegation group id.
    pub group_id: String,
    /// Parent bounded Thread room id.
    pub parent_thread_id: i64,
    /// Inserted rollup `messages.id`.
    pub rollup_message_id: i64,
    /// Terminal breakdown counts.
    pub terminal_counts: DelegationTerminalCounts,
}

/// Payload for [`TOPIC_BUDGET_BRAKE`] (`kernel.budget.brake`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetBrakeEvent {
    /// Affected Agent id.
    pub agent_id: String,
    /// Optional bounded Thread room id.
    pub thread_id: Option<i64>,
    /// Brake status (`"soft_warn"`, `"hard_brake"`, or `"exceeded"`).
    pub brake_status: String,
    /// Accumulated USD cents spent.
    pub spent_cents: u64,
    /// Configured USD cents ceiling.
    pub limit_cents: u64,
}

/// Event emitted by a plugin onto `KernelEventBus` and optionally forwarded to SSE clients.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginEvent {
    /// Owning plugin identifier (stamped by the kernel publisher).
    pub plugin_id: String,
    /// Plugin-scoped topic name (e.g., `"stack_updated"`).
    pub topic: String,
    /// Arbitrary JSON payload for subscribers and UI slots.
    pub payload: Value,
}

/// Kernel backend trait backing [`KernelEventPublisher`].
pub trait EventPublisher: Send + Sync + fmt::Debug {
    /// Publishes an event authored by the bound plugin.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when publishing is rejected or fails.
    fn publish(&self, event: PluginEvent) -> Result<(), PluginError>;
}

/// Plugin-bound event publisher injected through [`crate::context::PluginContext`].
#[derive(Clone, Debug)]
pub struct KernelEventPublisher {
    plugin_id: String,
    backend: Arc<dyn EventPublisher>,
}

impl KernelEventPublisher {
    /// Creates a publisher bound to `plugin_id`.
    #[must_use]
    pub fn new(plugin_id: impl Into<String>, backend: Arc<dyn EventPublisher>) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            backend,
        }
    }

    /// Owning plugin identifier.
    #[must_use]
    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }

    /// Publishes a namespaced event stamped with this plugin's identifier.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when topic is empty or publishing fails.
    pub fn publish(&self, topic: impl Into<String>, payload: Value) -> Result<(), PluginError> {
        let topic = topic.into();
        if topic.trim().is_empty() {
            return Err(PluginError::Internal(
                "plugin event topic cannot be empty".to_owned(),
            ));
        }
        self.backend.publish(PluginEvent {
            plugin_id: self.plugin_id.clone(),
            topic,
            payload,
        })
    }

    /// Serializes `payload` as JSON and publishes it under `topic`.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when serialization fails, topic is empty, or publishing fails.
    pub fn publish_typed<T: Serialize>(
        &self,
        topic: impl Into<String>,
        payload: &T,
    ) -> Result<(), PluginError> {
        let value = serde_json::to_value(payload)
            .map_err(|err| PluginError::Internal(format!("serialize event payload: {err}")))?;
        self.publish(topic, value)
    }
}
