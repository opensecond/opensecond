import { useState } from "react";
import type { ClaudeAccount, GpuProcess, Machine } from "@/api/types.ts";
import { Badge, Card, CardBody, CardHeader, ProgressBar, cn, Icon } from "@/design-system/index.ts";
import { HutSparkline } from "./HutSparkline.tsx";

function isFiniteNum(value: number | null | undefined): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

function formatBytesGb(bytes: number): string {
  if (!Number.isFinite(bytes)) return "—";
  return `${(Math.max(0, bytes) / (1024 * 1024 * 1024)).toFixed(1)} GB`;
}

function formatUsagePct(value: number | null | undefined): number | null {
  if (!isFiniteNum(value)) return null;
  return Math.max(0, Math.min(100, Math.round(value)));
}

function formatRelativeAgo(seen: string | null | undefined, ageSec: number | null | undefined): string {
  let seconds: number | null = isFiniteNum(ageSec) ? Math.max(0, Math.round(ageSec)) : null;
  if (seconds === null && seen) {
    const ms = new Date(seen).getTime();
    if (Number.isFinite(ms)) {
      seconds = Math.max(0, Math.round((Date.now() - ms) / 1000));
    }
  }
  if (seconds === null) return "unknown";
  if (seconds < 60) return "just now";
  if (seconds < 3600) return `${Math.floor(seconds / 60)} min ago`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)} h ago`;
  return `${Math.floor(seconds / 86400)} d ago`;
}

function formatResetTime(iso: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime()) || d.getTime() <= Date.now()) return "";
  const sameDay = d.toDateString() === new Date().toDateString();
  return sameDay
    ? `resets ${d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })}`
    : `resets ${d.toLocaleDateString(undefined, { weekday: "short", hour: "numeric" })}`;
}

function formatGpuProcessLabel(proc: GpuProcess, idx: number): string {
  const name = proc.name?.trim();
  const hasPid = isFiniteNum(proc.pid);
  const base = name ? (hasPid ? `${name} (pid ${proc.pid})` : name) : hasPid ? `pid ${proc.pid}` : `Process ${idx + 1}`;
  const unit = proc.unit?.trim();
  return unit ? `${base} · ${unit}` : base;
}

function hutKindInfo(machine: Machine): { label: string; icon: "laptop" | "server" | "desktop" } {
  const plat = (machine.platform ?? "").toLowerCase();
  const host = `${machine.name} ${machine.host ?? ""}`.toLowerCase();
  if (machine.battery)
    return { label: plat.includes("darwin") ? "Mac" : plat.includes("win") ? "Windows PC" : "Linux Laptop", icon: "laptop" };
  if (host.includes("server") || host.includes("vps") || host.includes("srv") || host.includes("nas") || host.includes("archive")) {
    return { label: "Server", icon: "server" };
  }
  if (plat.includes("darwin")) return { label: "Mac", icon: "desktop" };
  if (plat.includes("win")) return { label: "Windows PC", icon: "desktop" };
  if (plat.includes("linux")) return { label: "Linux PC", icon: "desktop" };
  return { label: "Computer", icon: "desktop" };
}

function quotaTone(pct: number | null | undefined): "success" | "warn" | "danger" {
  if (!isFiniteNum(pct)) return "success";
  if (pct > 90) return "danger";
  if (pct > 70) return "warn";
  return "success";
}

function metricTone(ratio: number): "info" | "warn" | "danger" {
  if (ratio >= 0.9) return "danger";
  if (ratio >= 0.75) return "warn";
  return "info";
}

export interface HutCardProps {
  machine: Machine;
  accounts: readonly ClaudeAccount[];
  isHome?: boolean;
  defaultDetailsOpen?: boolean;
  onOpenSession?: (sessionId: string) => void;
}

/** Live device telemetry card with CPU/RAM/GPU/Disk/Battery, quotas, and 24h history toggle. */
export function HutCard({ machine, accounts, isHome = false, defaultDetailsOpen = false, onOpenSession }: HutCardProps) {
  const [detailsOpen, setDetailsOpen] = useState(defaultDetailsOpen);
  const [showSparkline, setShowSparkline] = useState(true);

  const warnings = machine.warnings ?? [];
  const gpus = machine.gpus ?? [];
  const disks = machine.disks ?? [];
  const sessions = machine.sessions ?? [];
  const history = machine.history ?? [];
  const notPlaceable = machine.placeable === false;

  const kind = hutKindInfo(machine);
  const ago = formatRelativeAgo(machine.seen, machine.age);
  const presence =
    machine.state === "offline"
      ? { label: ago !== "unknown" ? `Asleep · ${ago}` : "Asleep", tone: "neutral" as const, asleep: true }
      : machine.state === "stale"
        ? { label: ago !== "unknown" ? `Quiet · ${ago}` : "Quiet", tone: "warn" as const, asleep: false }
        : machine.state === "unknown"
          ? { label: "Not reported yet", tone: "neutral" as const, asleep: false }
          : { label: "Online", tone: "success" as const, asleep: false };

  const workingSessions = sessions.filter((s) => s.running).length;
  const openSessions = isFiniteNum(machine.runner?.open) ? machine.runner.open : sessions.length;
  const queuedSessions = isFiniteNum(machine.runner?.queued) ? machine.runner.queued : 0;

  const cpu = machine.cpu;
  const cpuCores = cpu && isFiniteNum(cpu.cores) && cpu.cores > 0 ? cpu.cores : null;
  const cpuLoad1 = cpu && isFiniteNum(cpu.load1) ? cpu.load1 : null;
  const cpuUsage = cpu && isFiniteNum(cpu.usage) ? cpu.usage : null;
  const cpuRatio =
    cpuUsage !== null
      ? Math.max(0, Math.min(1, cpuUsage))
      : cpuLoad1 !== null && cpuCores !== null
        ? Math.max(0, Math.min(1, cpuLoad1 / cpuCores))
        : null;
  const showCpuCard = cpuCores !== null || cpuLoad1 !== null || cpuRatio !== null;

  const mem = machine.memory;
  const memTotal = mem && isFiniteNum(mem.total) && mem.total > 0 ? mem.total : null;
  const memAvail = mem && isFiniteNum(mem.available) ? Math.max(0, mem.available) : null;
  const memUsed =
    memTotal !== null && memAvail !== null ? Math.max(0, memTotal - memAvail) : mem && isFiniteNum(mem.used) ? Math.max(0, mem.used) : null;
  const memRatio = memTotal !== null && memUsed !== null ? Math.max(0, Math.min(1, memUsed / memTotal)) : null;
  const memPressure = mem?.pressure?.trim() || null;
  const memSubtextParts = [
    memAvail !== null ? `${formatBytesGb(memAvail)} free` : null,
    memPressure ? `pressure ${memPressure}` : null,
  ].filter((part): part is string => part !== null);
  const showMemoryCard = memTotal !== null || memAvail !== null || memUsed !== null || memPressure !== null;

  const primaryDisk = disks[0];
  const diskPath = primaryDisk?.path?.trim() || null;
  const diskTotal = primaryDisk && isFiniteNum(primaryDisk.total) && primaryDisk.total > 0 ? primaryDisk.total : null;
  const diskFree = primaryDisk && isFiniteNum(primaryDisk.free) ? Math.max(0, primaryDisk.free) : null;
  const diskRatio = diskTotal !== null && diskFree !== null ? Math.max(0, Math.min(1, (diskTotal - diskFree) / diskTotal)) : null;
  const showDiskCard = Boolean(primaryDisk) && (diskPath !== null || diskTotal !== null || diskFree !== null);

  const batteryParts = [
    isFiniteNum(machine.battery?.percent) ? `${Math.round(machine.battery.percent)}%` : null,
    machine.battery?.plugged ? "plugged in" : machine.battery?.state?.trim() || null,
  ].filter((part): part is string => part !== null);

  const secondaryDisks = disks.slice(1);
  const runnerRss = isFiniteNum(machine.runner?.rss) ? Math.max(0, machine.runner.rss) : null;
  const runnerCap = machine.runner?.cap ?? null;
  const runnerCapMax = runnerCap && isFiniteNum(runnerCap.max) && runnerCap.max > 0 ? runnerCap.max : null;
  const runnerCapUsed = runnerCap && isFiniteNum(runnerCap.used) ? Math.max(0, runnerCap.used) : runnerRss;
  const showRunnerCard = runnerRss !== null || runnerCapMax !== null;
  const hasDetailsContent = history.length > 1 || gpus.length > 0 || secondaryDisks.length > 0 || showRunnerCard || sessions.length > 0;

  return (
    <Card data-testid={`hut-card-${machine.id}`}>
      <CardHeader className="pb-3">
        <div className="flex min-w-0 items-center gap-3">
          <div className="flex h-10 w-10 shrink-0 items-center justify-center rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] text-[var(--eh-text-muted)]">
            {kind.icon === "laptop" ? (
              <Icon name="laptop" className="h-5 w-5" />
            ) : kind.icon === "server" ? (
              <Icon name="server" className="h-5 w-5" />
            ) : (
              <Icon name="monitor" className="h-5 w-5" />
            )}
          </div>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="truncate text-body font-semibold text-[var(--eh-text)]">{machine.name}</h2>
              {isHome && (
                <Badge tone="accent" data-testid={`device-home-badge-${machine.id}`}>
                  Home
                </Badge>
              )}
              <Badge tone={presence.tone} dot>
                {presence.label}
              </Badge>
            </div>
            <div className="truncate text-caption text-[var(--eh-text-muted)]">
              {kind.label}
              {machine.host && machine.host !== machine.name ? ` · ${machine.host}` : ""}
              {presence.asleep ? " · Won't take new sessions until awake" : ""}
            </div>
          </div>
        </div>

        <div className="flex shrink-0 items-center gap-2 text-caption tabular-nums text-[var(--eh-text-muted)]">
          {openSessions > 0 ? (
            <span>
              {openSessions} open{workingSessions > 0 ? ` · ${workingSessions} working` : ""}
              {queuedSessions > 0 ? ` · ${queuedSessions} queued` : ""}
            </span>
          ) : (
            <span>No sessions</span>
          )}
        </div>
      </CardHeader>

      <CardBody className="flex flex-col gap-3.5 pt-0">
        {/* Live Warnings (suppressed when Asleep) */}
        {!presence.asleep && (notPlaceable || warnings.length > 0) && (
          <div className="flex flex-col gap-1.5">
            {notPlaceable && (
              <div className="flex items-center gap-2 rounded-[var(--eh-radius-md)] bg-[var(--eh-danger-soft)] px-3 py-1.5 text-caption text-[var(--eh-danger-text)]">
                <Icon name="triangle-alert" className="h-3.5 w-3.5 shrink-0" />
                <span>Not taking new sessions: {machine.skipWhy?.trim() || "unreachable"}</span>
              </div>
            )}
            {warnings.map((w, i) => (
              <div
                key={i}
                className={cn(
                  "flex items-center gap-2 rounded-[var(--eh-radius-md)] px-3 py-1.5 text-caption",
                  w.level === "warn"
                    ? "bg-[var(--eh-warn-soft)] text-[var(--eh-warn-text)]"
                    : "bg-[var(--eh-danger-soft)] text-[var(--eh-danger-text)]",
                )}
              >
                <Icon name="triangle-alert" className="h-3.5 w-3.5 shrink-0" />
                <span>{w.text}</span>
              </div>
            ))}
          </div>
        )}

        {/* Compact Summary Telemetry Strip */}
        {(showCpuCard || showMemoryCard || showDiskCard) && (
          <div className={cn("grid grid-cols-1 gap-2.5 sm:grid-cols-3", presence.asleep && "opacity-65")}>
            {showCpuCard && (
              <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-2.5">
                <div className="mb-1 flex items-center justify-between text-caption">
                  <span className="font-medium text-[var(--eh-text-muted)]">
                    {cpuCores !== null ? `CPU (${Number.isInteger(cpuCores) ? cpuCores : cpuCores.toFixed(1)} cores)` : "CPU"}
                  </span>
                  {cpuRatio !== null && (
                    <span className="tabular-nums font-semibold text-[var(--eh-text)]">{Math.round(cpuRatio * 100)}%</span>
                  )}
                </div>
                {cpuRatio !== null && <ProgressBar value={cpuRatio * 100} size="sm" tone={metricTone(cpuRatio)} />}
                {cpuLoad1 !== null && (
                  <div className="mt-1 text-micro tabular-nums text-[var(--eh-text-faint)]">Load {cpuLoad1.toFixed(1)}</div>
                )}
              </div>
            )}

            {showMemoryCard && (
              <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-2.5">
                <div className="mb-1 flex items-center justify-between text-caption">
                  <span className="font-medium text-[var(--eh-text-muted)]">RAM</span>
                  {(memUsed !== null || memTotal !== null) && (
                    <span className="tabular-nums font-semibold text-[var(--eh-text)]">
                      {memUsed !== null && memTotal !== null
                        ? `${formatBytesGb(memUsed)} / ${formatBytesGb(memTotal)}`
                        : memTotal !== null
                          ? `${formatBytesGb(memTotal)} total`
                          : `${formatBytesGb(memUsed!)} used`}
                    </span>
                  )}
                </div>
                {memRatio !== null && (
                  <ProgressBar
                    value={memRatio * 100}
                    size="sm"
                    tone={memPressure === "critical" ? "danger" : memPressure === "warn" ? "warn" : metricTone(memRatio)}
                  />
                )}
                {memSubtextParts.length > 0 && (
                  <div className="mt-1 text-micro tabular-nums text-[var(--eh-text-faint)]">{memSubtextParts.join(" · ")}</div>
                )}
              </div>
            )}

            {showDiskCard && (
              <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-2.5">
                <div className="mb-1 flex items-center justify-between text-caption">
                  <span className="font-medium text-[var(--eh-text-muted)]">{diskPath ? `Disk (${diskPath})` : "Disk"}</span>
                  {diskFree !== null && (
                    <span className="tabular-nums font-semibold text-[var(--eh-text)]">{formatBytesGb(diskFree)} free</span>
                  )}
                </div>
                {diskRatio !== null && <ProgressBar value={diskRatio * 100} size="sm" tone="info" />}
                {diskTotal !== null && (
                  <div className="mt-1 text-micro tabular-nums text-[var(--eh-text-faint)]">of {formatBytesGb(diskTotal)} total</div>
                )}
              </div>
            )}
          </div>
        )}

        {/* Account Quota Bars */}
        {accounts.length > 0 && (
          <div className="flex flex-col gap-2 rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3">
            <div className="text-micro font-semibold uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">Accounts on this device</div>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              {accounts.map((acct) => {
                const used5hPct = formatUsagePct(acct.used5h);
                const used7dPct = formatUsagePct(acct.used7d);
                return (
                  <div
                    key={acct.id}
                    className="flex flex-col gap-1.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] p-2.5"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <div className="min-w-0">
                        <div className="truncate text-caption font-semibold text-[var(--eh-text)]">{acct.name}</div>
                        {acct.email && <div className="truncate text-micro text-[var(--eh-text-faint)]">{acct.email}</div>}
                      </div>
                      {acct.loggedIn === false ? (
                        <Badge tone="danger">Not logged in</Badge>
                      ) : acct.enabled === false ? (
                        <Badge tone="danger">Off</Badge>
                      ) : null}
                    </div>
                    {used5hPct !== null && (
                      <ProgressBar
                        value={used5hPct}
                        size="sm"
                        tone={quotaTone(used5hPct)}
                        label={`5-hour ${formatResetTime(acct.resets5h)}`}
                        showValue
                      />
                    )}
                    {used7dPct !== null && (
                      <ProgressBar
                        value={used7dPct}
                        size="sm"
                        tone={quotaTone(used7dPct)}
                        label={`Week ${formatResetTime(acct.resets7d)}`}
                        showValue
                      />
                    )}
                  </div>
                );
              })}
            </div>
          </div>
        )}

        {/* Expandable Hardware, GPU Processes, Battery & 24h Sparkline */}
        <div>
          <button
            type="button"
            onClick={() => setDetailsOpen((v) => !v)}
            className="flex w-full items-center justify-between rounded-[var(--eh-radius-row)] px-2 py-1.5 text-left text-caption font-medium text-[var(--eh-text-muted)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
          >
            <span className="flex items-center gap-1.5">
              {detailsOpen ? <Icon name="chevron-down" className="h-3.5 w-3.5" /> : <Icon name="chevron-right" className="h-3.5 w-3.5" />}
              <span>Details · GPUs, battery, sessions &amp; 24h history</span>
            </span>
            {machine.battery && batteryParts.length > 0 && (
              <span className="inline-flex items-center gap-1 text-caption tabular-nums">
                <Icon name="battery-charging" className="h-3.5 w-3.5" />
                {batteryParts.join(" ")}
              </span>
            )}
          </button>

          {detailsOpen && (
            <div className="mt-2.5 flex flex-col gap-3 border-t border-[var(--eh-border-subtle)] pt-3">
              {history.length > 1 && (
                <div className="flex flex-col gap-2">
                  <div className="flex justify-end">
                    <button
                      type="button"
                      onClick={() => setShowSparkline((v) => !v)}
                      className="text-caption font-medium text-[var(--eh-text)] hover:underline"
                    >
                      {showSparkline ? "Hide 24h sparkline" : "Show 24h sparkline"}
                    </button>
                  </div>
                  {showSparkline && <HutSparkline history={history} memTotalBytes={memTotal} cpuCores={cpuCores} />}
                </div>
              )}

              {/* GPUs & Holding Processes */}
              {gpus.map((gpu, gpuIdx) => {
                const gpuNameRaw = gpu.name?.trim() || (isFiniteNum(gpu.index) ? `GPU ${gpu.index}` : `GPU ${gpuIdx}`);
                const displayName = gpuNameRaw.replace(/^NVIDIA GeForce\s+/i, "").replace(/^NVIDIA\s+/i, "");
                const gpuStats = [
                  isFiniteNum(gpu.util) ? `${Math.round(Math.max(0, Math.min(1, gpu.util)) * 100)}% busy` : "Idle",
                  isFiniteNum(gpu.temp) ? `${Math.round(gpu.temp)}°C` : null,
                  isFiniteNum(gpu.power) ? `${Math.round(gpu.power)} W` : null,
                ]
                  .filter((part): part is string => part !== null)
                  .join(" · ");
                const gpuMemTotal = isFiniteNum(gpu.memTotal) && gpu.memTotal > 0 ? gpu.memTotal : null;
                const gpuMemUsed = isFiniteNum(gpu.memUsed) ? Math.max(0, gpu.memUsed) : null;
                const vramRatio =
                  gpuMemTotal !== null && gpuMemUsed !== null ? Math.max(0, Math.min(100, (gpuMemUsed / gpuMemTotal) * 100)) : null;
                const procs = gpu.procs ?? [];

                return (
                  <div
                    key={gpu.index ?? gpuIdx}
                    className="flex flex-col gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex items-center gap-2 text-caption font-semibold text-[var(--eh-text)]">
                        <Icon name="cpu" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />
                        <span>{displayName}</span>
                        {gpu.shared && <Badge tone="neutral">Unified</Badge>}
                      </div>
                      <span className="text-caption tabular-nums text-[var(--eh-text-muted)]">{gpuStats}</span>
                    </div>
                    {vramRatio !== null && gpuMemUsed !== null && gpuMemTotal !== null ? (
                      <ProgressBar
                        value={vramRatio}
                        size="sm"
                        tone={metricTone(vramRatio / 100)}
                        label={`${gpu.shared ? "Unified" : "VRAM"} ${formatBytesGb(gpuMemUsed)} / ${formatBytesGb(gpuMemTotal)}`}
                        showValue
                      />
                    ) : gpuMemUsed !== null || gpuMemTotal !== null ? (
                      <div className="text-caption tabular-nums text-[var(--eh-text-muted)]">
                        {gpu.shared ? "Unified" : "VRAM"}{" "}
                        {gpuMemUsed !== null ? `${formatBytesGb(gpuMemUsed)} used` : `${formatBytesGb(gpuMemTotal!)} total`}
                      </div>
                    ) : null}
                    {procs.length > 0 && (
                      <div className="flex flex-col gap-1 border-t border-[var(--eh-border-subtle)] pt-1.5">
                        <div className="text-micro font-semibold text-[var(--eh-text-faint)]">Holding VRAM</div>
                        {procs.map((proc, procIdx) => (
                          <div
                            key={proc.pid ?? `proc-${procIdx}`}
                            className="flex items-center justify-between gap-2 text-caption text-[var(--eh-text-muted)]"
                          >
                            <span className="truncate font-mono">{formatGpuProcessLabel(proc, procIdx)}</span>
                            {isFiniteNum(proc.mem) && <span className="shrink-0 tabular-nums">{formatBytesGb(proc.mem)}</span>}
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                );
              })}

              {/* Disks & Battery & Runner Cap */}
              {(secondaryDisks.length > 0 || showRunnerCard) && (
                <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                  {secondaryDisks.map((disk, idx) => {
                    const secPath = disk.path?.trim() || `Disk ${idx + 2}`;
                    const secFree = isFiniteNum(disk.free) ? Math.max(0, disk.free) : null;
                    const secTotal = isFiniteNum(disk.total) && disk.total > 0 ? disk.total : null;
                    const secSummary =
                      secFree !== null && secTotal !== null
                        ? `${formatBytesGb(secFree)} free of ${formatBytesGb(secTotal)}`
                        : secFree !== null
                          ? `${formatBytesGb(secFree)} free`
                          : secTotal !== null
                            ? `${formatBytesGb(secTotal)} total`
                            : null;
                    return (
                      <div
                        key={disk.path ?? `disk-${idx + 1}`}
                        className="flex items-center justify-between rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-3 py-2 text-caption"
                      >
                        <span className="flex items-center gap-1.5 font-mono text-[var(--eh-text)]">
                          <Icon name="hard-drive" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />
                          {secPath}
                        </span>
                        {secSummary && <span className="tabular-nums text-[var(--eh-text-muted)]">{secSummary}</span>}
                      </div>
                    );
                  })}

                  {showRunnerCard && (
                    <div className="flex flex-col gap-1 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-3 py-2 text-caption">
                      {runnerRss !== null && (
                        <div className="flex items-center justify-between">
                          <span className="font-medium text-[var(--eh-text)]">Worker memory</span>
                          <span className="tabular-nums text-[var(--eh-text-muted)]">{formatBytesGb(runnerRss)}</span>
                        </div>
                      )}
                      {runnerCapMax !== null && runnerCapUsed !== null ? (
                        <ProgressBar
                          value={Math.max(0, Math.min(100, (runnerCapUsed / runnerCapMax) * 100))}
                          size="sm"
                          tone="info"
                          label={`Cap ${formatBytesGb(runnerCapMax)}${runnerCap?.by ? ` · ${runnerCap.by}` : ""}`}
                        />
                      ) : runnerCapMax !== null ? (
                        <div className="text-caption tabular-nums text-[var(--eh-text-muted)]">
                          Cap {formatBytesGb(runnerCapMax)}
                          {runnerCap?.by ? ` · ${runnerCap.by}` : ""}
                        </div>
                      ) : null}
                    </div>
                  )}
                </div>
              )}

              {/* Active Sessions */}
              {sessions.length > 0 && (
                <div className="flex flex-col gap-1">
                  <div className="text-micro font-semibold uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">
                    Sessions here · {sessions.length}
                  </div>
                  {sessions.map((sess) => {
                    const used5hPct = formatUsagePct(sess.used5h);
                    const subtitle = [
                      sess.running ? "Running" : sess.status?.trim() || null,
                      sess.doing?.trim() || null,
                      (sess.accountName ?? sess.account)?.trim() || null,
                    ]
                      .filter((part): part is string => part !== null)
                      .join(" · ");

                    const rowContent = (
                      <>
                        <div className="min-w-0">
                          <div className="truncate font-medium text-[var(--eh-text)]">{sess.title?.trim() || sess.id}</div>
                          {subtitle && <div className="truncate text-micro text-[var(--eh-text-muted)]">{subtitle}</div>}
                        </div>
                        <div className="flex shrink-0 items-center gap-1.5">
                          {used5hPct !== null && <Badge tone="neutral">{used5hPct}% 5h</Badge>}
                          {onOpenSession && (
                            <Icon name="chevron-right" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
                          )}
                        </div>
                      </>
                    );

                    return onOpenSession ? (
                      <button
                        key={sess.id}
                        type="button"
                        data-testid={`hut-session-${sess.id}`}
                        onClick={() => onOpenSession(sess.id)}
                        className="flex w-full items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-2.5 py-1.5 text-left text-caption transition-colors hover:bg-[var(--eh-hover)] focus-visible:outline-2 focus-visible:outline-[var(--eh-text)]"
                      >
                        {rowContent}
                      </button>
                    ) : (
                      <div
                        key={sess.id}
                        className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-2.5 py-1.5 text-caption"
                      >
                        {rowContent}
                      </div>
                    );
                  })}
                </div>
              )}

              {!hasDetailsContent && <div className="text-caption text-[var(--eh-text-faint)]">No additional telemetry reported yet.</div>}
            </div>
          )}
        </div>
      </CardBody>
    </Card>
  );
}
