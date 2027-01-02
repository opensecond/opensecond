//! What each runner machine has left: every runner samples its machine every 20 seconds and
//! posts it (`POST /api/runner/machine`); the server keeps the latest sample per machine and a
//! day of 5-minute points (each the worst of its samples), and shows them in the Machines view
//! (`GET /api/machines`) and the assistant's `machines` tool. A machine that is offline or too
//! full takes no new session ([`MachineService::can_place`]).
//!
//! The rules (warnings, states, words, points) are `opensecond-core`'s [`opensecond_core::machine`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use jiff::Timestamp;
use opensecond_api as api;
use opensecond_core::Clock;
use opensecond_core::fleet::{
    CapabilityProbe, FleetConfig, FleetNodeSnapshot, FleetTracker, capability_tag, timestamp_ms,
};
use opensecond_core::machine::{
    BatterySample, CapSample, CpuSample, DiskSample, GpuSample, KEEP_MS, MachineState,
    MemorySample, Point, RunnerSample, Sample, Seen, Thresholds, bucket_of, can_place_with_fleet,
    state_with_fleet, status, summary, warnings,
};
use opensecond_db::{DbError, MachineStore, StoredSample, ThreadStore, UsageStore};
use opensecond_fleet::{
    CapabilityTag, FleetError, FleetEvent, PlacementError, PlacementOutcome, WorkloadId,
    WorkloadRequirements,
};
use opensecond_plugin_sdk::{FleetCapabilityProbe, FleetMachineInfo};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::convert::timestamp_to_api;
use crate::services::runners::{RunnerService, text};

/// How often old points are dropped, in milliseconds.
const PRUNE_EVERY: i64 = 600_000;

/// Why a sample wasn't taken.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MachineError {
    /// Not a sample of the runner that sent it.
    #[error("{0}")]
    Refused(String),
    /// The database failed.
    #[error("database error")]
    Database(#[from] DbError),
}

/// The machines' samples, states and history.
#[derive(Clone, Debug)]
pub struct MachineService {
    store: MachineStore,
    threads: ThreadStore,
    usage: UsageStore,
    runners: RunnerService,
    clock: Arc<dyn Clock>,
    started: Timestamp,
    limits: Thresholds,
    pruned: Arc<std::sync::atomic::AtomicI64>,
    fleet: Arc<Mutex<FleetTracker>>,
}

/// A machine's latest sample, read.
struct Latest {
    at: Timestamp,
    json: Value,
    sample: Sample,
}

impl MachineService {
    /// The service over `store`, the threads and accounts it shows with each machine, and the
    /// runners; the server counts as started now.
    #[must_use]
    pub fn new(
        store: MachineStore,
        threads: ThreadStore,
        usage: UsageStore,
        runners: RunnerService,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let started = clock.now();
        let limits = Thresholds::default();
        let mut tracker =
            FleetTracker::new(FleetConfig::from_machine_thresholds(&limits)).unwrap_or_default();
        Self::ensure_registered_locked(&mut tracker, &runners.machines());
        Self {
            store,
            threads,
            usage,
            runners,
            clock,
            started,
            limits,
            pruned: Arc::default(),
            fleet: Arc::new(Mutex::new(tracker)),
        }
    }

    fn lock_fleet(&self) -> MutexGuard<'_, FleetTracker> {
        self.fleet.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn ensure_registered_locked(fleet: &mut FleetTracker, machines: &[String]) {
        for machine in machines {
            if let Err(error) = fleet.register_node(machine, BTreeSet::new()) {
                tracing::debug!(%machine, %error, "could not register runner in fleet tracker");
            }
        }
    }

    fn monotonic_ts(fleet: &FleetTracker, machine: &str, now: Timestamp) -> Timestamp {
        let now_ms = timestamp_ms(now);
        let prev_ms = fleet
            .node(machine)
            .and_then(|node| node.phi().last_heartbeat_ms());
        match prev_ms {
            Some(prev) if now_ms < prev => i64::try_from(prev)
                .ok()
                .and_then(|ms| Timestamp::from_millisecond(ms).ok())
                .unwrap_or(now),
            _ => now,
        }
    }

    fn reconcile_fleet_at(&self, now: Timestamp) -> Vec<FleetEvent> {
        let machines = self.runners.machines();
        let events = {
            let mut fleet = self.lock_fleet();
            Self::ensure_registered_locked(&mut fleet, &machines);
            let registered: Vec<String> = fleet
                .nodes()
                .keys()
                .map(|id| id.as_str().to_owned())
                .collect();
            let mut events = Vec::new();
            for machine in registered {
                let safe_now = Self::monotonic_ts(&fleet, &machine, now);
                match fleet.reconcile_node(&machine, safe_now) {
                    Ok(mut node_events) => events.append(&mut node_events),
                    Err(error) => {
                        tracing::debug!(%machine, %error, "fleet reconcile skipped");
                    }
                }
            }
            events
        };
        log_fleet_events(&events);
        events
    }

    fn fleet_snapshot_at(&self, machine: &str, now: Timestamp) -> Option<FleetNodeSnapshot> {
        let fleet = self.lock_fleet();
        let safe_now = Self::monotonic_ts(&fleet, machine, now);
        fleet.snapshot(machine, safe_now)
    }

    fn fleet_snapshots_for(
        &self,
        machines: &[String],
        now: Timestamp,
    ) -> BTreeMap<String, FleetNodeSnapshot> {
        let fleet = self.lock_fleet();
        let mut out = BTreeMap::new();
        for machine in machines {
            let safe_now = Self::monotonic_ts(&fleet, machine, now);
            if let Some(snap) = fleet.snapshot(machine, safe_now) {
                out.insert(machine.clone(), snap);
            }
        }
        out
    }

    /// Returns the point-in-time `opensecond-fleet` snapshot for `machine`, if registered.
    #[must_use]
    pub fn fleet_snapshot(&self, machine: &str) -> Option<FleetNodeSnapshot> {
        let now = self.clock.now();
        let _ = self.reconcile_fleet_at(now);
        self.fleet_snapshot_at(machine, now)
    }

    /// Returns point-in-time `opensecond-fleet` snapshots across all registered runner machines.
    #[must_use]
    pub fn fleet_snapshots(&self) -> Vec<FleetNodeSnapshot> {
        let now = self.clock.now();
        let _ = self.reconcile_fleet_at(now);
        let fleet = self.lock_fleet();
        fleet
            .nodes()
            .keys()
            .filter_map(|id| {
                let name = id.as_str();
                let safe_now = Self::monotonic_ts(&fleet, name, now);
                fleet.snapshot(name, safe_now)
            })
            .collect()
    }

    /// Drives level-triggered `opensecond-fleet` reconciliation at the current clock timestamp.
    #[must_use]
    pub fn fleet_reconcile(&self) -> Vec<FleetEvent> {
        self.reconcile_fleet_at(self.clock.now())
    }

    /// Evaluates deterministic capability-matched placement across the reconciled fleet.
    ///
    /// # Errors
    ///
    /// Returns [`PlacementError`] if the fleet is empty or no `Ready` node satisfies `requirements`.
    pub fn fleet_place(
        &self,
        requirements: &WorkloadRequirements,
    ) -> Result<PlacementOutcome, PlacementError> {
        let now = self.clock.now();
        let _ = self.reconcile_fleet_at(now);
        let fleet = self.lock_fleet();
        fleet.place(requirements)
    }

    /// Computes deterministic SHA-256 equal-jitter reconnect backoff (ms) for `(machine, attempt)`.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` cannot be normalized to a node id or backoff config is invalid.
    pub fn fleet_reconnect_delay_ms(&self, machine: &str, attempt: u32) -> Result<u64, FleetError> {
        self.lock_fleet().reconnect_delay_ms(machine, attempt)
    }

    /// Merges additional capability tags onto `machine` (registering it if absent).
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` cannot be normalized to a node id.
    pub fn fleet_add_capabilities(
        &self,
        machine: &str,
        capabilities: BTreeSet<CapabilityTag>,
    ) -> Result<(), FleetError> {
        self.lock_fleet().add_capabilities(machine, capabilities)
    }

    /// Administratively cordons `machine` so it refuses new sessions until [`Self::fleet_uncordon`].
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` cannot be normalized to a node id.
    pub fn fleet_cordon(&self, machine: &str) -> Result<Vec<FleetEvent>, FleetError> {
        let now = self.clock.now();
        let events = {
            let mut fleet = self.lock_fleet();
            let safe_now = Self::monotonic_ts(&fleet, machine, now);
            fleet.cordon(machine, safe_now)?
        };
        log_fleet_events(&events);
        Ok(events)
    }

    /// Initiates a graceful drain on `machine`.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` cannot be normalized to a node id.
    pub fn fleet_drain(&self, machine: &str) -> Result<Vec<FleetEvent>, FleetError> {
        let now = self.clock.now();
        let events = {
            let mut fleet = self.lock_fleet();
            let safe_now = Self::monotonic_ts(&fleet, machine, now);
            fleet.drain(machine, safe_now)?
        };
        log_fleet_events(&events);
        Ok(events)
    }

    /// Lifts an administrative cordon or drain on `machine`.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` is not currently cordoned or draining.
    pub fn fleet_uncordon(&self, machine: &str) -> Result<Vec<FleetEvent>, FleetError> {
        let now = self.clock.now();
        let events = {
            let mut fleet = self.lock_fleet();
            let safe_now = Self::monotonic_ts(&fleet, machine, now);
            fleet.uncordon(machine, safe_now)?
        };
        log_fleet_events(&events);
        Ok(events)
    }

    /// Tracks an active runner session workload on `machine` in `opensecond-fleet`.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` is not `Ready` or the session is already active.
    pub fn fleet_assign_session(
        &self,
        machine: &str,
        session_id: &str,
    ) -> Result<WorkloadId, FleetError> {
        self.lock_fleet().assign_session(machine, session_id)
    }

    /// Marks an active runner session finished or reclaimed on `machine` and reconciles.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if the session is not active on `machine`.
    pub fn fleet_remove_session(
        &self,
        machine: &str,
        session_id: &str,
    ) -> Result<Vec<FleetEvent>, FleetError> {
        let now = self.clock.now();
        let events = {
            let mut fleet = self.lock_fleet();
            let safe_now = Self::monotonic_ts(&fleet, machine, now);
            fleet.remove_session(machine, session_id, safe_now)?
        };
        log_fleet_events(&events);
        Ok(events)
    }

    /// The limits the states and warnings are judged by.
    #[must_use]
    pub fn thresholds(&self) -> Thresholds {
        self.limits
    }

    /// `machine`'s runner's sample (`body`): kept as its latest and folded into its 5-minute
    /// point.
    ///
    /// # Errors
    ///
    /// [`MachineError::Refused`] when it isn't an object, or names another runner;
    /// [`MachineError::Database`].
    pub async fn take(&self, machine: &str, body: &Value) -> Result<(), MachineError> {
        if !body.is_object() {
            return Err(MachineError::Refused("not a sample".to_owned()));
        }
        let named = text(body, "machine").unwrap_or_default();
        if named != machine || !self.runners.is_runner(&named) {
            return Err(MachineError::Refused(format!("no runner called {named}")));
        }
        self.runners.heard(machine);
        let now = self.clock.now();
        let at_ms = now.as_millisecond();
        let bucket = bucket_of(at_ms);
        let sample = sample_of(body);
        let point = Point::of(&sample, at_ms);
        let prune = (at_ms - self.pruned.load(std::sync::atomic::Ordering::Relaxed) > PRUNE_EVERY)
            .then(|| {
                self.pruned
                    .store(at_ms, std::sync::atomic::Ordering::Relaxed);
                at_ms - KEEP_MS
            });
        let stored = StoredSample {
            machine: machine.to_owned(),
            at: now,
            data: body.to_string(),
        };
        self.store
            .take(
                &stored,
                bucket,
                |was| {
                    let point = match was
                        .and_then(|was| serde_json::from_str::<api::machines::Point>(was).ok())
                    {
                        Some(was) => point_from_api(&was, bucket).worst(point),
                        None => point,
                    };
                    serde_json::to_string(&point_to_api(&point)).unwrap_or_default()
                },
                prune,
            )
            .await?;
        let events = {
            let mut fleet = self.lock_fleet();
            let safe_now = Self::monotonic_ts(&fleet, machine, now);
            let platform = text(body, "platform");
            let events = match fleet.record_sample(machine, safe_now, platform.as_deref(), &sample)
            {
                Ok(events) => events,
                Err(error) => {
                    tracing::warn!(%machine, %error, "failed to update fleet tracker sample");
                    Vec::new()
                }
            };
            // Ingest auto-probed capabilities from runner sample, if present.
            if let Some(caps_obj) = body.get("capabilities").and_then(Value::as_object) {
                let checked_ms = timestamp_ms(safe_now);
                let probes: Vec<CapabilityProbe> = caps_obj
                    .iter()
                    .filter_map(|(name, entry)| {
                        let tag = capability_tag(name).ok()?;
                        let ok = entry.get("ok").and_then(Value::as_bool).unwrap_or(false);
                        let why = entry.get("why").and_then(Value::as_str).unwrap_or_default();
                        Some(CapabilityProbe::new(tag, ok, why, checked_ms))
                    })
                    .collect();
                if !probes.is_empty()
                    && let Err(error) = fleet.record_capability_probes(machine, probes)
                {
                    tracing::warn!(%machine, %error, "failed to record capability probes");
                }
            }
            // Ingest OS memory-pressure cooldown gate signal (macOS critical or Linux PSI full).
            let psi_full = body
                .get("memory")
                .and_then(|m| m.get("psi"))
                .and_then(|p| p.get("full60"))
                .and_then(Value::as_f64)
                .map(|pct| pct / 100.0);
            let os_critical = sample.memory.as_ref().is_some_and(|mem| {
                mem.pressure
                    .as_deref()
                    .is_some_and(|p| p.eq_ignore_ascii_case("critical"))
            });
            if (sample.memory.is_some() || psi_full.is_some())
                && let Err(error) =
                    fleet.observe_memory_pressure(machine, safe_now, os_critical, psi_full)
            {
                tracing::warn!(%machine, %error, "failed to update memory pressure gate");
            }
            events
        };
        log_fleet_events(&events);
        Ok(())
    }

    /// Returns a unified fleet snapshot of every configured/paired runner with live telemetry,
    /// auto-probed capabilities, capability drift timestamps, and memory-pressure holds.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading latest samples fails.
    #[expect(
        clippy::too_many_lines,
        reason = "assembles fleet machine snapshot from runner telemetry, capabilities, and pressure gate"
    )]
    pub async fn fleet_batch_machines(&self) -> Result<Vec<FleetMachineInfo>, DbError> {
        let now = self.clock.now();
        let now_ms = now.as_millisecond();
        let latest = self.latest().await?;
        let configured = self.runners.api().machines();
        let mut names = BTreeSet::new();
        for m in configured {
            names.insert(m);
        }
        for m in latest.keys() {
            names.insert(m.clone());
        }

        let snapshots: BTreeMap<String, FleetNodeSnapshot> = self
            .fleet_snapshots()
            .into_iter()
            .map(|s| (s.node_id.as_str().to_owned(), s))
            .collect();

        let mut out = Vec::with_capacity(names.len());
        for machine in names {
            let place = self.runners.api().place(&machine);
            let latest_entry = latest.get(&machine);
            let snap = snapshots.get(&machine);
            let last_seen_ms = latest_entry.map(|l| l.at.as_millisecond());
            // Consider online if a sample arrived within the last 90 seconds (or runner is heard).
            let online = last_seen_ms.is_some_and(|seen| now_ms.saturating_sub(seen) <= 90_000)
                || snap.is_some_and(|s| {
                    matches!(
                        s.state,
                        opensecond_core::fleet::NodeState::Ready
                            | opensecond_core::fleet::NodeState::Pressured
                            | opensecond_core::fleet::NodeState::Draining
                            | opensecond_core::fleet::NodeState::Cordoned
                    )
                });

            let mut capabilities = BTreeMap::new();
            if let Some(s) = snap {
                for (name, st) in &s.capability_probes {
                    capabilities.insert(
                        name.clone(),
                        FleetCapabilityProbe {
                            ok: st.ok,
                            why: st.reason.clone(),
                            checked_at_ms: st.checked_at_ms,
                            lost_since_ms: st.lost_since_ms,
                        },
                    );
                }
            }
            // Fall back to latest stored JSON capabilities if FleetTracker has not seen a beat since
            // server restart (preserves last reported caps across restarts!).
            if capabilities.is_empty()
                && let Some(caps_obj) = latest_entry
                    .and_then(|l| l.json.get("capabilities"))
                    .and_then(Value::as_object)
            {
                let fallback_ms = last_seen_ms
                    .and_then(|ms| u64::try_from(ms).ok())
                    .unwrap_or(0);
                for (name, entry) in caps_obj {
                    capabilities.insert(
                        name.to_ascii_lowercase(),
                        FleetCapabilityProbe {
                            ok: entry.get("ok").and_then(Value::as_bool).unwrap_or(false),
                            why: entry
                                .get("why")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_owned(),
                            checked_at_ms: fallback_ms,
                            lost_since_ms: None,
                        },
                    );
                }
            }

            let os = latest_entry
                .and_then(|l| text(&l.json, "platform"))
                .map(|p| match p.as_str() {
                    "darwin" => "macos".to_owned(),
                    "win32" => "windows".to_owned(),
                    other => other.to_owned(),
                });
            let arch = capabilities
                .keys()
                .find_map(|k| k.strip_prefix("arch:").map(str::to_owned));
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "bounded positive host metrics"
            )]
            let to_u32 =
                |v: f64| -> Option<u32> { (v.is_finite() && v >= 0.0).then_some(v.round() as u32) };
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "bounded positive host byte counters"
            )]
            let to_u64 =
                |v: f64| -> Option<u64> { (v.is_finite() && v >= 0.0).then_some(v.round() as u64) };
            let cpu_cores = latest_entry
                .and_then(|l| l.sample.cpu.as_ref().and_then(|c| c.cores))
                .and_then(to_u32);
            let load1 = latest_entry.and_then(|l| l.sample.cpu.as_ref().and_then(|c| c.load1));
            let cpu_usage = latest_entry.and_then(|l| l.sample.cpu.as_ref().and_then(|c| c.usage));
            let ram_available_bytes = latest_entry
                .and_then(|l| l.sample.memory.as_ref().and_then(|m| m.available))
                .and_then(to_u64);
            let ram_total_bytes = latest_entry
                .and_then(|l| l.sample.memory.as_ref().and_then(|m| m.total))
                .and_then(to_u64);
            let disk_free_bytes = latest_entry.and_then(|l| {
                l.sample
                    .disks
                    .iter()
                    .filter_map(|d| d.free)
                    .filter_map(to_u64)
                    .max()
            });
            let active_sessions = latest_entry
                .and_then(|l| l.sample.runner.as_ref().and_then(|r| r.sessions))
                .and_then(to_u32)
                .unwrap_or(0);
            let mp = snap.map(|s| &s.memory_pressure);

            out.push(FleetMachineInfo {
                machine,
                place,
                online,
                last_seen_ms,
                os,
                arch,
                cpu_cores,
                load1,
                cpu_usage,
                memory_pressure_blocked: mp.is_some_and(|m| m.blocked),
                memory_pressure_until_ms: mp
                    .and_then(|m| m.until_ms)
                    .and_then(|ms| i64::try_from(ms).ok()),
                memory_pressure_reason: mp.and_then(|m| m.reason.clone()),
                ram_available_bytes,
                ram_total_bytes,
                disk_free_bytes,
                capabilities,
                active_sessions,
            });
        }
        Ok(out)
    }

    /// Latest sample timestamps per machine id.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading machine samples fails.
    pub async fn latest_times(&self) -> Result<BTreeMap<String, Timestamp>, DbError> {
        Ok(self
            .store
            .latest()
            .await?
            .into_iter()
            .map(|row| (row.machine, row.at))
            .collect())
    }

    async fn latest(&self) -> Result<BTreeMap<String, Latest>, DbError> {
        Ok(self
            .store
            .latest()
            .await?
            .into_iter()
            .filter_map(|row| {
                let json: Value = serde_json::from_str(&row.data).ok()?;
                let sample = sample_of(&json);
                Some((
                    row.machine,
                    Latest {
                        at: row.at,
                        json,
                        sample,
                    },
                ))
            })
            .collect())
    }

    fn state_with_fleet(
        &self,
        latest: Option<&Latest>,
        fleet: Option<&FleetNodeSnapshot>,
        now: Timestamp,
    ) -> (MachineState, Option<f64>) {
        let seen = latest.map(|latest| Seen {
            sample: &latest.sample,
            at: latest.at,
        });
        state_with_fleet(seen.as_ref(), fleet, self.started, now, &self.limits)
    }

    /// Whether a new session may start on `machine`, and why not.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn can_place(&self, machine: &str) -> Result<Result<(), String>, DbError> {
        let latest = self.latest().await?;
        let now = self.clock.now();
        let _ = self.reconcile_fleet_at(now);
        let fleet = self.fleet_snapshot_at(machine, now);
        let latest = latest.get(machine);
        let (state, age) = self.state_with_fleet(latest, fleet.as_ref(), now);
        Ok(can_place_with_fleet(
            state,
            age,
            latest.map(|latest| &latest.sample),
            fleet.as_ref(),
            &self.limits,
        ))
    }

    /// One line per runner machine (only `only`'s when given), for the assistant.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn summaries(&self, only: Option<&str>) -> Result<Vec<String>, DbError> {
        let latest = self.latest().await?;
        let now = self.clock.now();
        let _ = self.reconcile_fleet_at(now);
        let machines = self.runners.machines();
        let snapshots = self.fleet_snapshots_for(&machines, now);
        Ok(machines
            .into_iter()
            .filter(|machine| only.is_none_or(|only| only == machine))
            .map(|machine| {
                let seen = latest.get(&machine);
                let (state, age) = self.state_with_fleet(seen, snapshots.get(&machine), now);
                summary(
                    &self.runners.place(&machine),
                    &machine,
                    state,
                    age,
                    seen.map(|latest| &latest.sample),
                    &self.limits,
                )
            })
            .collect())
    }

    /// The Machines view: every runner machine's state, figures, warnings, sessions and (with
    /// `history`) its last day.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn view(&self, history: bool) -> Result<api::machines::MachinesPage, DbError> {
        let latest = self.latest().await?;
        let accounts = self.usage.all().await?;
        let now = self.clock.now();
        let _ = self.reconcile_fleet_at(now);
        let machines_list = self.runners.machines();
        let fleet_snapshots = self.fleet_snapshots_for(&machines_list, now);
        let mut machines = Vec::new();
        for machine in machines_list {
            let seen = latest.get(&machine);
            let fleet = fleet_snapshots.get(&machine);
            let (state, age) = self.state_with_fleet(seen, fleet, now);
            let placed = can_place_with_fleet(
                state,
                age,
                seen.map(|latest| &latest.sample),
                fleet,
                &self.limits,
            );
            let empty = Value::Null;
            let json = seen.map_or(&empty, |latest| &latest.json);
            let threads = self.threads.on_machine(&machine).await?;
            let sessions = map_machine_sessions(&machine, json, &threads, &accounts);
            let history = if history {
                Some(self.machine_history(&machine, now).await?)
            } else {
                None
            };
            machines.push(api::machines::Machine {
                id: machine.clone().into(),
                name: self.runners.place(&machine),
                host: text(json, "host"),
                platform: text(json, "platform"),
                state: api::machines::MachineState::from(state.as_str()),
                status: status(state, age),
                seen: seen.map(|latest| timestamp_to_api(latest.at)),
                age: age.map(f64::round),
                placeable: Some(placed.is_ok()),
                skip_why: placed.err(),
                warnings: machine_warnings(seen, &self.limits),
                cpu: field(json, "cpu"),
                memory: field(json, "memory"),
                gpus: field(json, "gpus").unwrap_or_default(),
                disks: field(json, "disks").unwrap_or_default(),
                battery: field(json, "battery"),
                runner: json
                    .get("runner")
                    .filter(|r| r.is_object())
                    .map(runner_facts),
                sessions,
                history,
            });
        }
        Ok(api::machines::MachinesPage {
            at: timestamp_to_api(now),
            thresholds: Some(api_thresholds(&self.limits)),
            machines,
        })
    }

    async fn machine_history(
        &self,
        machine: &str,
        now: Timestamp,
    ) -> Result<Vec<api::machines::Point>, DbError> {
        Ok(self
            .store
            .points_since(machine, now.as_millisecond() - KEEP_MS)
            .await?
            .iter()
            .filter_map(|point| serde_json::from_str(point).ok())
            .collect())
    }
}

fn map_machine_sessions(
    machine: &str,
    json: &Value,
    threads: &[opensecond_core::thread::CodingThread],
    accounts: &[opensecond_core::account::AccountUse],
) -> Vec<api::machines::MachineSession> {
    json.get("sessions")
        .and_then(Value::as_array)
        .map_or_default(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let id = text(row, "id")?;
                    let thread = threads.iter().find(|thread| thread.id == id);
                    let account = text(row, "account")
                        .or_else(|| thread.and_then(|thread| thread.account.clone()));
                    let known = account.as_deref().and_then(|account| {
                        accounts
                            .iter()
                            .find(|a| a.machine == machine && a.id == account)
                    });
                    Some(api::machines::MachineSession {
                        id: id.into(),
                        title: thread
                            .map(|thread| thread.title.clone())
                            .or_else(|| text(row, "title")),
                        status: thread
                            .map(|thread| thread.status.as_str().to_owned())
                            .or_else(|| text(row, "status")),
                        running: row.get("running").and_then(Value::as_bool) == Some(true),
                        doing: thread.and_then(|thread| thread.doing.clone()),
                        account_name: known.map(|a| a.name.clone()).or_else(|| account.clone()),
                        account,
                        used5h: known.and_then(|a| a.used5h),
                        used7d: known.and_then(|a| a.used7d),
                        limited_until: known.and_then(|a| a.limited_until).map(timestamp_to_api),
                    })
                })
                .collect()
        })
}

fn machine_warnings(
    seen: Option<&Latest>,
    limits: &Thresholds,
) -> Vec<api::machines::MachineWarning> {
    seen.map_or_default(|latest| {
        warnings(&latest.sample, limits)
            .into_iter()
            .map(|warning| api::machines::MachineWarning {
                level: api::machines::WarningLevel::from(warning.level.as_str()),
                text: warning.text,
            })
            .collect()
    })
}

fn api_thresholds(limits: &Thresholds) -> api::machines::Thresholds {
    api::machines::Thresholds {
        min_available_gb: limits.min_available_gb,
        min_free_disk_gb: limits.min_free_disk_gb,
        max_load_per_core: limits.max_load_per_core,
        alert_disk_gb: limits.alert_disk_gb,
        warn_disk_pct: limits.warn_disk_pct,
        min_cap_room_gb: limits.min_cap_room_gb,
        stale_seconds: limits.stale_seconds,
        offline_seconds: limits.offline_seconds,
    }
}

/// `key` of `json` read as `T`, when it is there and reads.
fn field<T: DeserializeOwned>(json: &Value, key: &str) -> Option<T> {
    json.get(key)
        .filter(|value| !value.is_null())
        .and_then(|value| serde_json::from_value(value.clone()).ok())
}

/// A finite number at `key`.
fn num(json: &Value, key: &str) -> Option<f64> {
    json.get(key)
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
}

/// The runner's own figures, as the view shows them (its cap only when it has a limit).
fn runner_facts(runner: &Value) -> api::machines::RunnerFacts {
    let count = |key: &str| {
        runner
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    let cap = runner
        .get("cgroup")
        .filter(|cap| num(cap, "max").is_some() || num(cap, "high").is_some())
        .map(|cap| api::machines::Cap {
            name: text(cap, "name"),
            used: num(cap, "capUsed").or_else(|| num(cap, "current")),
            high: num(cap, "high"),
            max: num(cap, "max"),
            by: text(cap, "maxBy").or_else(|| text(cap, "highBy")),
        });
    api::machines::RunnerFacts {
        sessions: count("sessions"),
        queued: count("queued"),
        open: count("open"),
        claude: count("claude"),
        claude_rss: num(runner, "claudeRss"),
        rss: num(runner, "rss"),
        cap,
    }
}

/// The figures of a runner's sample the rules read.
pub(crate) fn sample_of(json: &Value) -> Sample {
    let list = |key: &str| {
        json.get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    Sample {
        cpu: json
            .get("cpu")
            .filter(|cpu| cpu.is_object())
            .map(|cpu| CpuSample {
                cores: num(cpu, "cores"),
                load1: num(cpu, "load1"),
                load5: num(cpu, "load5"),
                usage: num(cpu, "usage"),
            }),
        memory: json
            .get("memory")
            .filter(|memory| memory.is_object())
            .map(|memory| MemorySample {
                total: num(memory, "total"),
                available: num(memory, "available"),
                swap_total: num(memory, "swapTotal"),
                swap_used: num(memory, "swapUsed"),
                pressure: text(memory, "pressure"),
            }),
        gpus: list("gpus")
            .iter()
            .map(|gpu| GpuSample {
                name: text(gpu, "name"),
                util: num(gpu, "util"),
                mem_used: num(gpu, "memUsed"),
                mem_total: num(gpu, "memTotal"),
                cores: num(gpu, "cores"),
                shared: gpu.get("shared").and_then(Value::as_bool) == Some(true),
                procs: gpu
                    .get("procs")
                    .and_then(Value::as_array)
                    .map_or_default(|procs| {
                        procs
                            .iter()
                            .map(|proc| {
                                (
                                    text(proc, "name").unwrap_or_default(),
                                    text(proc, "unit"),
                                    num(proc, "mem").unwrap_or(0.0),
                                )
                            })
                            .collect()
                    }),
            })
            .collect(),
        disks: list("disks")
            .iter()
            .map(|disk| DiskSample {
                path: text(disk, "path"),
                total: num(disk, "total"),
                free: num(disk, "free"),
            })
            .collect(),
        battery: json
            .get("battery")
            .filter(|battery| battery.is_object())
            .map(|battery| BatterySample {
                percent: num(battery, "percent"),
                plugged: battery.get("plugged").and_then(Value::as_bool) == Some(true),
                state: text(battery, "state"),
                minutes_left: num(battery, "minutesLeft"),
            }),
        runner: json
            .get("runner")
            .filter(|r| r.is_object())
            .map(|runner| RunnerSample {
                sessions: num(runner, "sessions"),
                claude: num(runner, "claude"),
                cap: runner
                    .get("cgroup")
                    .filter(|cap| cap.is_object())
                    .map(|cap| CapSample {
                        name: text(cap, "name"),
                        max: num(cap, "max"),
                        high: num(cap, "high"),
                        cap_used: num(cap, "capUsed"),
                        current: num(cap, "current"),
                        max_by: text(cap, "maxBy"),
                        high_by: text(cap, "highBy"),
                    }),
            }),
    }
}

/// A point as the contract writes it (`at`: the start of its 5 minutes).
fn point_to_api(point: &Point) -> api::machines::Point {
    api::machines::Point {
        at: Timestamp::from_millisecond(point.bucket)
            .ok()
            .map(timestamp_to_api),
        cpu: point.cpu,
        load: point.load,
        mem_avail: point.mem_avail,
        gpu: point.gpu,
        vram: point.vram,
        disk_free: point.disk_free,
    }
}

/// A stored point, back in the rules' terms.
fn point_from_api(point: &api::machines::Point, bucket: i64) -> Point {
    Point {
        bucket,
        cpu: point.cpu,
        load: point.load,
        mem_avail: point.mem_avail,
        gpu: point.gpu,
        vram: point.vram,
        disk_free: point.disk_free,
    }
}

fn log_fleet_events(events: &[FleetEvent]) {
    for event in events {
        match event {
            FleetEvent::StateChanged {
                node_id,
                from,
                to,
                at_ms,
            } => {
                tracing::debug!(
                    machine = node_id.as_str(),
                    from = from.as_str(),
                    to = to.as_str(),
                    at_ms,
                    "fleet node state transitioned"
                );
            }
            FleetEvent::NodeSuspect {
                node_id,
                phi,
                at_ms,
            } => {
                tracing::warn!(
                    machine = node_id.as_str(),
                    phi,
                    at_ms,
                    "fleet node crossed phi suspect threshold"
                );
            }
            FleetEvent::NodeOffline {
                node_id,
                phi,
                stranded_workloads,
            } => {
                tracing::warn!(
                    machine = node_id.as_str(),
                    phi,
                    stranded = stranded_workloads.len(),
                    "fleet node crossed phi offline threshold"
                );
            }
            FleetEvent::NodeRecovered {
                node_id,
                from,
                at_ms,
            } => {
                tracing::info!(
                    machine = node_id.as_str(),
                    from = from.as_str(),
                    at_ms,
                    "fleet node recovered"
                );
            }
            FleetEvent::DrainCompleted { node_id, at_ms } => {
                tracing::info!(
                    machine = node_id.as_str(),
                    at_ms,
                    "fleet node drain completed"
                );
            }
        }
    }
}
