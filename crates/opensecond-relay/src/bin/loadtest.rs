//! `opensecond-relay-loadtest`: simulated machines and devices against a running relay, run by
//! hand (not in CI), to check ADR 0007's capacity targets (section 3):
//!
//! - memory: idle machines' cost in the relay's resident memory plus the kernel's socket
//!   memory, read from `/proc` when the relay runs on the same box (`--relay-pid`);
//! - a restart: how long every machine takes to be welcomed again;
//! - latency: the round trip of device messages through the relay to an echoing machine and
//!   back, at a set rate.
//!
//! The machines' keys come from `--seed`, so `ids` prints the allow list the relay needs
//! (`OPENSECOND_RELAY_MACHINES`) before `run`. Run the relay with
//! `OPENSECOND_RELAY_NO_HANDSHAKE_LIMIT=true`, and raise `nofile` on both ends past twice the
//! machine count.
#![expect(
    clippy::print_stdout,
    reason = "a command-line tool: its report is its output"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::Context as _;
use clap::{Parser, Subcommand};
use futures_util::SinkExt as _;
use futures_util::io::{AsyncReadExt as _, AsyncWriteExt as _};
use opensecond_identity::{RelayDomain, SecretKey};
use opensecond_relay::gateway::wire::MarkKind;
use opensecond_relay::sim::{self, Handshake, Received, SimMachine};
use tokio::sync::Semaphore;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;

/// Load tests for the relay.
#[derive(Debug, Parser)]
#[command(name = "opensecond-relay-loadtest", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Print the ids of the simulated machines, one per line: the relay's allow list.
    Ids {
        /// How many machines.
        #[arg(long, default_value = "1000")]
        machines: u32,
        /// Where their keys come from.
        #[arg(long, default_value = "1")]
        seed: u32,
    },
    /// Connect the machines, measure, then send device messages and measure their latency.
    Run(Run),
}

#[derive(Debug, clap::Args)]
struct Run {
    /// The relay, `ws://host:port` or `wss://host:port`.
    #[arg(long, default_value = "ws://127.0.0.1:18980")]
    relay: String,
    /// The relay domain the machines sign for.
    #[arg(long)]
    domain: RelayDomain,
    /// How many machines.
    #[arg(long, default_value = "1000")]
    machines: u32,
    /// Where their keys come from (as for `ids`).
    #[arg(long, default_value = "1")]
    seed: u32,
    /// Seconds over which the machines connect.
    #[arg(long, default_value = "10")]
    ramp: u64,
    /// Handshakes at once.
    #[arg(long, default_value = "256")]
    concurrency: usize,
    /// The relay's process id, to read its memory (same box only).
    #[arg(long)]
    relay_pid: Option<u32>,
    /// Seconds the machines stay idle before memory is read.
    #[arg(long, default_value = "10")]
    settle: u64,
    /// Device connections for the latency test (0: none).
    #[arg(long, default_value = "50")]
    devices: usize,
    /// Device messages a second, across all of them.
    #[arg(long, default_value = "1000")]
    rate: u32,
    /// Seconds of device messages.
    #[arg(long, default_value = "20")]
    duration: u64,
    /// A CA certificate (PEM) to trust for `wss://`, beside the web PKI's roots.
    #[arg(long)]
    ca: Option<std::path::PathBuf>,
}

fn machine_key(seed: u32, n: u32) -> SecretKey {
    let mut bytes = [0; 32];
    bytes[..4].copy_from_slice(&seed.to_be_bytes());
    bytes[4..8].copy_from_slice(&n.to_be_bytes());
    bytes[8] = 0xe7;
    SecretKey::from_bytes(&bytes)
}

fn tls(ca: Option<&std::path::Path>) -> anyhow::Result<Arc<rustls::ClientConfig>> {
    use rustls::pki_types::CertificateDer;
    use rustls::pki_types::pem::PemObject as _;
    let mut roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    if let Some(ca) = ca {
        for cert in CertificateDer::pem_file_iter(ca).context("cannot read the CA")? {
            roots.add(cert.context("not a certificate")?)?;
        }
    }
    #[expect(
        deprecated,
        reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

/// Resident memory of `pid`, and the kernel's TCP socket memory, in bytes.
fn memory(pid: u32) -> Option<(u64, u64)> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let rss_kib: u64 = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse()
        .ok()?;
    let sockstat = std::fs::read_to_string("/proc/net/sockstat").ok()?;
    let pages: u64 = sockstat
        .lines()
        .filter(|line| line.starts_with("TCP:") || line.starts_with("TCP6:"))
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            while let Some(word) = words.next() {
                if word == "mem" {
                    return words.next()?.parse::<u64>().ok();
                }
            }
            None
        })
        .sum();
    Some((rss_kib * 1024, pages * 4096))
}

/// Echoes a stream back to the device until it ends.
async fn echo(mut stream: yamux::Stream) {
    let mut buffer = vec![0; 16 * 1024];
    loop {
        match stream.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if stream.write_all(&buffer[..n]).await.is_err() {
                    break;
                }
            }
        }
    }
    drop(stream.close().await);
}

/// The p-th percentile of sorted `values`.
fn percentile(values: &[Duration], p: f64) -> Duration {
    if values.is_empty() {
        return Duration::ZERO;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "an index into a list of measurements"
    )]
    let index = ((values.len() - 1) as f64 * p).round() as usize;
    values[index.min(values.len() - 1)]
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Ids { machines, seed } => {
            for n in 0..machines {
                println!("{}", machine_key(seed, n).machine_id());
            }
            Ok(())
        }
        Command::Run(run) => run_test(run).await,
    }
}

async fn run_test(run: Run) -> anyhow::Result<()> {
    let tls = tls(run.ca.as_deref())?;
    let uplink = format!("{}/v1/uplink", run.relay.trim_end_matches('/'));
    let before = run.relay_pid.and_then(memory);
    let started = Instant::now();
    let gate = Arc::new(Semaphore::new(run.concurrency.max(1)));
    let welcomed = Arc::new(AtomicUsize::new(0));
    let refused = Arc::new(AtomicUsize::new(0));
    let spacing = Duration::from_secs(run.ramp) / run.machines.max(1);
    let mut dials = Vec::new();
    for n in 0..run.machines {
        let gate = Arc::clone(&gate);
        let uplink = uplink.clone();
        let domain = run.domain.clone();
        let tls = Arc::clone(&tls);
        let welcomed = Arc::clone(&welcomed);
        let refused = Arc::clone(&refused);
        dials.push(tokio::spawn(async move {
            tokio::time::sleep(spacing * n).await;
            let _permit = gate.acquire().await.ok()?;
            let key = machine_key(run.seed, n);
            match sim::dial(&uplink, &domain, &key, "Load test", Some(tls)).await {
                Ok(Handshake::Welcome(machine)) => {
                    welcomed.fetch_add(1, Ordering::Relaxed);
                    Some(machine)
                }
                Ok(Handshake::Closed(code, reason)) => {
                    refused.fetch_add(1, Ordering::Relaxed);
                    eprintln_once(&format!("refused: {code} {reason}"));
                    None
                }
                Err(error) => {
                    refused.fetch_add(1, Ordering::Relaxed);
                    eprintln_once(&format!("cannot dial: {error}"));
                    None
                }
            }
        }));
    }
    let mut machines = Vec::new();
    for dial in dials {
        if let Ok(Some(machine)) = dial.await {
            machines.push(machine);
        }
    }
    let connect_time = started.elapsed();
    println!(
        "machines: {} welcomed, {} refused, in {:.1} s",
        welcomed.load(Ordering::Relaxed),
        refused.load(Ordering::Relaxed),
        connect_time.as_secs_f64()
    );

    // Keep-alives, and an echo for every stream, marked `device` as it opens.
    let mut handles = Vec::with_capacity(machines.len());
    for mut machine in machines {
        let mut streams = std::mem::replace(&mut machine.streams, tokio::sync::mpsc::channel(1).1);
        let machine = Arc::new(machine);
        let marker = Arc::clone(&machine);
        tokio::spawn(async move {
            while let Some(stream) = streams.recv().await {
                marker.mark(stream.id().val(), MarkKind::Device).await;
                tokio::spawn(echo(stream));
            }
        });
        let pinger = Arc::clone(&machine);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(20));
            loop {
                tick.tick().await;
                pinger.ping().await;
            }
        });
        handles.push(machine);
    }

    tokio::time::sleep(Duration::from_secs(run.settle)).await;
    if let (Some(pid), Some((rss_before, sock_before))) = (run.relay_pid, before)
        && let Some((rss, sock)) = memory(pid)
    {
        let count = handles.len().max(1) as u64;
        let total = (rss + sock).saturating_sub(rss_before + sock_before);
        println!(
            "memory: relay resident {} MiB, kernel TCP {} MiB; {} KiB per idle machine over the start",
            rss / (1 << 20),
            sock / (1 << 20),
            total / count / 1024
        );
    }

    if run.devices > 0 && !handles.is_empty() {
        latency(&run, &handles, &tls).await?;
    }
    Ok(())
}

/// Reports the first few failures, not thousands of them.
fn eprintln_once(message: &str) {
    static SAID: AtomicU64 = AtomicU64::new(0);
    if SAID.fetch_add(1, Ordering::Relaxed) < 5 {
        println!("{message}");
    }
}

async fn latency(
    run: &Run,
    machines: &[Arc<SimMachine>],
    tls: &Arc<rustls::ClientConfig>,
) -> anyhow::Result<()> {
    let mut devices = Vec::new();
    for n in 0..run.devices {
        let machine = &machines[n % machines.len()];
        let url = format!(
            "{}/v1/sealed/{}",
            run.relay.trim_end_matches('/'),
            machine.id
        );
        devices.push(sim::open(&url, Some(Arc::clone(tls))).await?);
    }
    let count = u32::try_from(devices.len()).unwrap_or(u32::MAX);
    let per_device = (f64::from(run.rate) / f64::from(count)).max(0.1);
    let every = Duration::from_secs_f64(1.0 / per_device);
    let until = Instant::now() + Duration::from_secs(run.duration);
    let mut tasks = Vec::new();
    for mut device in devices {
        tasks.push(tokio::spawn(async move {
            let mut times = Vec::new();
            let mut tick = tokio::time::interval(every);
            while Instant::now() < until {
                tick.tick().await;
                let sent = Instant::now();
                if device.send(Message::binary(vec![0x5a; 64])).await.is_err() {
                    break;
                }
                let mut got = 0;
                while got < 64 {
                    match sim::receive(&mut device, Duration::from_secs(5)).await {
                        Some(Received::Bytes(bytes)) => got += bytes.len(),
                        _ => return times,
                    }
                }
                times.push(sent.elapsed());
            }
            times
        }));
    }
    let mut times = Vec::new();
    for task in tasks {
        times.extend(task.await.unwrap_or_default());
    }
    times.sort();
    println!(
        "latency: {} round trips through the relay and an echoing machine; p50 {:.2} ms, p99 {:.2} ms, max {:.2} ms",
        times.len(),
        percentile(&times, 0.5).as_secs_f64() * 1e3,
        percentile(&times, 0.99).as_secs_f64() * 1e3,
        times.last().copied().unwrap_or_default().as_secs_f64() * 1e3,
    );
    Ok(())
}
