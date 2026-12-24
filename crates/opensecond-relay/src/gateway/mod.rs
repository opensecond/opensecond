//! The relay's gateway (ADR 0007, section 3, as amended by ADR 0008, section 7; the protocol is
//! `docs/relay.md`): machines' uplinks on `/v1/uplink`, and devices' sealed connections on
//! `/v1/sealed/<machine id>`, carried to the machine as yamux streams on its uplink.
//!
//! - [`Gateway`] holds the machines connected to this process, their budgets, the box's
//!   buffer budget and the failed-handshake counts.
//! - `uplink` runs a machine's handshake and then its yamux session, in one task per machine.
//! - `device` runs a device connection: the relay copies its bytes both ways without reading
//!   them, and limits what it can see (connections, marks, tickets and bytes).
//! - [`Authoriser`] says which machines may connect: an [`AllowList`], or the directory.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use opensecond_identity::{AccountId, MachineId, PublicKey, RelayDomain, UnixMillis};
use tokio::sync::{Notify, Semaphore, mpsc, oneshot, watch};
use tokio::time::Instant;

mod authoriser;
mod budget;
mod device;
pub(crate) mod io;
mod limit;
pub mod metrics;
pub mod screen_signal;
pub(crate) mod upgrade;
mod uplink;
pub mod wire;

pub use authoriser::{
    AllowList, AllowListError, Authoriser, BoxFuture, DirectoryAuthoriser, Verdict,
};
pub use budget::{DeviceLimits, MachineBudget, Refused};
pub use limit::{ClientAddr, FailedHandshakes, Rate};
pub use metrics::Metrics;
pub use upgrade::RELAY_ERROR;
pub(crate) use upgrade::{GatewayRoute, refusal, route};

use budget::Slot;
use wire::{MarkKind, UplinkClose};

/// The protocol's timings (relay.md); tests shorten them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timings {
    /// Each step of the uplink's handshake, and a device's first message.
    pub handshake: Duration,
    /// How far a machine's clock may be from the relay's.
    pub clock_skew: Duration,
    /// How often the machine pings (the welcome's `ping`), and the relay pings devices.
    pub ping: Duration,
    /// Either side closes after this long without a frame.
    pub silence: Duration,
    /// A device connection must be marked this long after its stream opens.
    pub mark: Duration,
    /// A `pairing` connection's life, from its mark until a `device` mark.
    pub pairing: Duration,
    /// A connection that carries no byte of the session for this long is closed (`idle`).
    pub idle: Duration,
    /// How long the box's buffers may stay full before a connection is closed (`full`).
    pub full: Duration,
    /// The window `drain` gives machines and devices.
    pub drain_within: Duration,
    /// After a handover starts, what is left is closed (`moving`) this long after.
    pub moving_after: Duration,
    /// How often the connected machines are checked again against the authoriser.
    pub recheck: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            handshake: Duration::from_secs(10),
            clock_skew: Duration::from_mins(5),
            ping: Duration::from_secs(20),
            silence: Duration::from_secs(60),
            mark: Duration::from_secs(15),
            pairing: Duration::from_secs(150),
            idle: Duration::from_mins(5),
            full: Duration::from_secs(5),
            drain_within: Duration::from_secs(10),
            moving_after: Duration::from_mins(3),
            recheck: Duration::from_secs(30),
        }
    }
}

/// The gateway's settings.
#[derive(Clone, Debug)]
pub struct GatewayConfig {
    /// The relay domain: auth statements and tickets name it, and relay URLs are on it.
    pub relay_domain: RelayDomain,
    /// The device connections' limits.
    pub limits: DeviceLimits,
    /// The protocol's timings.
    pub timings: Timings,
    /// Machines connected per account, for accounts the directory names.
    pub account_cap: u32,
    /// Uplink connections per machine id: 6 a minute.
    pub uplink_rate: Rate,
    /// Failed handshakes per client address: 100 a minute, bursts of 1,000.
    pub failed_per_address: Rate,
    /// The same per IPv6 /48: 1,000 a minute, bursts of 10,000.
    pub failed_per_net48: Rate,
    /// Whether failed handshakes are counted (the load test turns it off).
    pub count_failed_handshakes: bool,
    /// Bytes held in copy buffers per machine: 4 MiB.
    pub machine_buffer: usize,
    /// Bytes held in copy buffers on the box.
    pub box_buffer: usize,
}

impl GatewayConfig {
    /// relay.md's values for the relay at `relay_domain`, with `box_buffer` bytes of copy
    /// buffers on the box.
    #[must_use]
    pub fn new(relay_domain: RelayDomain, box_buffer: usize) -> Self {
        Self {
            relay_domain,
            limits: DeviceLimits::default(),
            timings: Timings::default(),
            account_cap: 5,
            uplink_rate: Rate::per_minute(6, 6),
            failed_per_address: Rate::per_minute(100, 1_000),
            failed_per_net48: Rate::per_minute(1_000, 10_000),
            count_failed_handshakes: true,
            machine_buffer: 4 * 1024 * 1024,
            box_buffer,
        }
    }
}

/// The stream window, each way (fixed, relay.md's "yamux"); the longest binary message the
/// relay writes; the longest message it reads (a longer one closes with 1009).
pub use opensecond_api::relay::{MAX_MESSAGE, MAX_WRITE, STREAM_WINDOW};

/// What the gateway asks a machine's task.
#[derive(Debug)]
enum Command {
    /// Open a stream for a device connection.
    Open(oneshot::Sender<Option<OpenStream>>),
    /// Send `drain`.
    Drain(u32),
    /// Close the uplink.
    Close(UplinkClose),
}

/// A stream opened for a device connection, and the machine's mark for it as it comes.
#[derive(Debug)]
struct OpenStream {
    stream: io::SharedStream,
    mark: watch::Receiver<Option<MarkKind>>,
}

/// A machine connected to this process.
#[derive(Clone, Debug)]
struct Machine {
    generation: u64,
    key: PublicKey,
    account: Option<AccountId>,
    commands: mpsc::Sender<Command>,
    budget: Arc<MachineBudget>,
    buffer: Arc<Semaphore>,
    bytes: Arc<AtomicU64>,
}

/// The gateway: the machines connected to this process, and what they share.
pub struct Gateway {
    config: GatewayConfig,
    authoriser: Arc<dyn Authoriser>,
    metrics: Arc<Metrics>,
    machines: Mutex<HashMap<MachineId, Machine>>,
    /// Budgets outlive an uplink while they hold retired tickets or open connections.
    budgets: Mutex<HashMap<MachineId, Arc<MachineBudget>>>,
    accounts: Mutex<HashMap<AccountId, u32>>,
    uplink_rate: limit::Limiter<MachineId>,
    failed: FailedHandshakes,
    box_buffer: Arc<Semaphore>,
    generation: AtomicU64,
    /// Woken when a machine connects, for device connections held during a handover.
    arrived: Notify,
    /// Until when device connections for absent machines are held (a handover's window).
    hold_until: Mutex<Option<Instant>>,
    /// `drain`'s window, once a handover starts.
    drain: watch::Sender<Option<u32>>,
    /// Set when what is left must close with `moving`.
    moving: watch::Sender<bool>,
}

impl std::fmt::Debug for Gateway {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gateway")
            .field("relay_domain", &self.config.relay_domain)
            .field("machines", &self.metrics.machines())
            .finish_non_exhaustive()
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The relay's clock, as statements and tickets carry it.
fn now_millis() -> UnixMillis {
    UnixMillis::try_from(std::time::SystemTime::now()).unwrap_or(UnixMillis::MAX)
}

/// The first 8 characters of a machine's id, which is all the logs name.
fn id_prefix(id: &MachineId) -> String {
    id.to_string().chars().take(8).collect()
}

impl Gateway {
    /// A gateway with `config`, asking `authoriser`, counting into `metrics`. It starts the
    /// tasks that act on revocations and recheck connected machines.
    pub fn start(
        config: GatewayConfig,
        authoriser: Arc<dyn Authoriser>,
        metrics: Arc<Metrics>,
    ) -> Arc<Self> {
        let permits = config.box_buffer.min(Semaphore::MAX_PERMITS);
        let gateway = Arc::new(Self {
            uplink_rate: limit::Limiter::new(config.uplink_rate),
            failed: FailedHandshakes::new(
                config.failed_per_address,
                config.failed_per_net48,
                config.count_failed_handshakes,
            ),
            box_buffer: Arc::new(Semaphore::new(permits)),
            config,
            authoriser,
            metrics,
            machines: Mutex::default(),
            budgets: Mutex::default(),
            accounts: Mutex::default(),
            generation: AtomicU64::new(1),
            arrived: Notify::new(),
            hold_until: Mutex::default(),
            drain: watch::Sender::new(None),
            moving: watch::Sender::new(false),
        });
        tokio::spawn(revocations(Arc::downgrade(&gateway)));
        tokio::spawn(housekeeping(Arc::downgrade(&gateway)));
        gateway
    }

    /// The gateway's settings.
    #[must_use]
    pub fn config(&self) -> &GatewayConfig {
        &self.config
    }

    /// The gateway's metrics.
    #[must_use]
    pub fn metrics(&self) -> &Arc<Metrics> {
        &self.metrics
    }

    /// Machines connected to this process.
    #[must_use]
    pub fn connected(&self) -> usize {
        locked(&self.machines).len()
    }

    /// Whether `addr` may make another handshake, or how long it waits.
    pub(crate) fn may_handshake(&self, addr: ClientAddr) -> Result<(), Duration> {
        self.failed.check(addr)
    }

    /// Counts a failed handshake for `addr`.
    pub(crate) fn failed_handshake(&self, addr: ClientAddr) {
        self.failed.count(addr);
    }

    /// Serves one HTTP/3 WebTransport bidirectional stream for `id` using the same admission,
    /// ticket verification, unmarked-byte cap, buffer budgets, marks, drains, and metrics as
    /// WebSocket device connections.
    pub(crate) async fn run_webtransport_stream(
        self: &Arc<Self>,
        id: MachineId,
        send: quinn::SendStream,
        recv: quinn::RecvStream,
        client: ClientAddr,
    ) {
        device::run_webtransport(Arc::clone(self), send, recv, id, client).await;
    }

    /// Holds device connections for machines that haven't arrived, for `window` from now: the
    /// new process of a handover calls this before it accepts.
    pub fn hold_for(&self, window: Duration) {
        *locked(&self.hold_until) = Some(Instant::now() + window);
    }

    /// Moves everything away: every machine and device connection is sent `drain`, and what
    /// is left after `window` (the timings' `moving_after` on a planned handover, the shutdown
    /// grace on a stop) is closed with `moving`. Resolves when nothing is left, or then.
    pub async fn hand_over(&self, window: Duration) {
        let within = u32::try_from(self.config.timings.drain_within.as_secs()).unwrap_or(10);
        self.drain.send_replace(Some(within));
        let machines: Vec<Machine> = locked(&self.machines).values().cloned().collect();
        tracing::info!(machines = machines.len(), within, "handing over: draining");
        for machine in machines {
            drop(machine.commands.try_send(Command::Drain(within)));
        }
        let deadline = Instant::now() + window;
        while Instant::now() < deadline && (self.connected() > 0 || self.open_devices() > 0) {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        self.moving.send_replace(true);
        let machines: Vec<Machine> = locked(&self.machines).values().cloned().collect();
        for machine in machines {
            drop(
                machine
                    .commands
                    .try_send(Command::Close(UplinkClose::moving())),
            );
        }
        let settle = Instant::now() + Duration::from_secs(2);
        while Instant::now() < settle && self.connected() > 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn open_devices(&self) -> usize {
        let budgets: Vec<Arc<MachineBudget>> = locked(&self.budgets).values().cloned().collect();
        budgets.iter().map(|budget| budget.open() as usize).sum()
    }

    /// The budget of `id`, made if it has none.
    fn budget(&self, id: MachineId) -> Arc<MachineBudget> {
        Arc::clone(
            locked(&self.budgets)
                .entry(id)
                .or_insert_with(|| Arc::new(MachineBudget::new(self.config.limits))),
        )
    }

    /// The machine `id`, if it is connected; during a handover's hold, waits for it.
    async fn machine(&self, id: &MachineId) -> Option<Machine> {
        loop {
            let notified = self.arrived.notified();
            if let Some(machine) = locked(&self.machines).get(id).cloned() {
                return Some(machine);
            }
            let hold = (*locked(&self.hold_until))?;
            if Instant::now() >= hold {
                return None;
            }
            if tokio::time::timeout_at(hold, notified).await.is_err() {
                return locked(&self.machines).get(id).cloned();
            }
        }
    }

    /// Records `machine` as `id`'s connection, and closes the one it replaces with 4409.
    fn insert(&self, id: MachineId, machine: Machine) {
        let replaced = locked(&self.machines).insert(id, machine);
        if let Some(old) = replaced {
            drop(old.commands.try_send(Command::Close(UplinkClose::new(
                opensecond_api::relay::CloseCode::Replaced,
                "replaced",
            ))));
        } else {
            self.authoriser.presence(id, true);
        }
        self.arrived.notify_waiters();
    }

    /// Forgets `id`'s connection of `generation`, if it is still the one held.
    fn remove(&self, id: MachineId, generation: u64) {
        let mut machines = locked(&self.machines);
        if machines
            .get(&id)
            .is_some_and(|machine| machine.generation == generation)
        {
            let machine = machines.remove(&id);
            drop(machines);
            if let Some(account) = machine.and_then(|machine| machine.account) {
                let mut accounts = locked(&self.accounts);
                if let Some(count) = accounts.get_mut(&account) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        accounts.remove(&account);
                    }
                }
            }
            self.authoriser.presence(id, false);
        }
    }

    /// Counts `id` against `account`'s cap, unless it is already connected (a replacement).
    fn admit_account(&self, id: &MachineId, account: &AccountId) -> bool {
        let replacing = locked(&self.machines)
            .get(id)
            .is_some_and(|machine| machine.account.as_ref() == Some(account));
        if replacing {
            return true;
        }
        let mut accounts = locked(&self.accounts);
        let count = accounts.entry(account.clone()).or_default();
        if *count >= self.config.account_cap {
            return false;
        }
        *count += 1;
        true
    }

    /// Gives back `account`'s count taken by [`Gateway::admit_account`] for a handshake that
    /// didn't complete.
    fn release_account(&self, account: &AccountId) {
        let mut accounts = locked(&self.accounts);
        if let Some(count) = accounts.get_mut(account) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                accounts.remove(account);
            }
        }
    }

    fn next_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::Relaxed)
    }

    fn close_machine(&self, id: &MachineId, close: UplinkClose) {
        let machine = locked(&self.machines).get(id).cloned();
        if let Some(machine) = machine {
            drop(machine.commands.try_send(Command::Close(close)));
        }
    }
}

/// Closes revoked machines with 4403: the authoriser's pushes, and a recheck of every
/// connected machine on the timings' `recheck`.
async fn revocations(gateway: std::sync::Weak<Gateway>) {
    let (mut revoked, recheck) = match gateway.upgrade() {
        Some(gateway) => (gateway.authoriser.revoked(), gateway.config.timings.recheck),
        None => return,
    };
    let mut tick = tokio::time::interval(recheck);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tick.tick().await;
    let mut pushes = true;
    loop {
        tokio::select! {
            id = revoked.recv(), if pushes => {
                let Some(gateway) = gateway.upgrade() else { return };
                match id {
                    Ok(id) => {
                        tracing::info!(machine = %id_prefix(&id), "revoked: closing its uplink");
                        gateway.close_machine(&id, UplinkClose::new(opensecond_api::relay::CloseCode::NotAllowed, "revoked"));
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    // No more pushes: the recheck still runs.
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => pushes = false,
                }
            }
            _ = tick.tick() => {
                let Some(gateway) = gateway.upgrade() else { return };
                let ids: Vec<MachineId> = locked(&gateway.machines).keys().copied().collect();
                if ids.is_empty() {
                    continue;
                }
                for id in gateway.authoriser.recheck(ids).await {
                    tracing::info!(machine = %id_prefix(&id), "no longer allowed: closing its uplink");
                    gateway.close_machine(&id, UplinkClose::new(opensecond_api::relay::CloseCode::NotAllowed, "revoked"));
                }
            }
        }
    }
}

/// Drops counts and budgets that have run out, once a minute.
async fn housekeeping(gateway: std::sync::Weak<Gateway>) {
    let mut tick = tokio::time::interval(Duration::from_mins(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let Some(gateway) = gateway.upgrade() else {
            return;
        };
        gateway.failed.prune();
        gateway.uplink_rate.prune();
        let now = now_millis();
        let connected: std::collections::HashSet<MachineId> =
            locked(&gateway.machines).keys().copied().collect();
        locked(&gateway.budgets).retain(|id, budget| connected.contains(id) || budget.prune(now));
    }
}
