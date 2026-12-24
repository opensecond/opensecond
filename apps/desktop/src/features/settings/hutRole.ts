import type { Machine, RunnerRow } from "@/api/types.ts";
import type { BadgeTone } from "@/design-system/index.ts";
import type { HutStatusSnapshot } from "@/shared/ipc.ts";
import type { ConnectionMode } from "@/state/workspaceStore.ts";

export type MachineRoleKind = "central_hut" | "central_hut_and_runner" | "remote_client";

export interface MachineRoleSummary {
  kind: MachineRoleKind;
  badge: string;
  tone: BadgeTone;
  headline: string;
  description: string;
  endpointDisplay: string;
  localHutRunning: boolean;
}

function isLoopbackHost(host?: string | null): boolean {
  const normalized = host?.trim().toLowerCase();
  if (!normalized) return false;
  return normalized === "127.0.0.1" || normalized === "localhost" || normalized === "::1" || normalized === "[::1]";
}

/** Returns true when `url` points at a loopback interface on this computer. */
export function isLoopbackUrl(url?: string | null): boolean {
  const trimmed = url?.trim();
  if (!trimmed) return false;
  try {
    const parsed = new URL(trimmed);
    return isLoopbackHost(parsed.hostname);
  } catch {
    return false;
  }
}

/** Extracts a concise host:port label from a Home device URL. */
export function formatHutHost(url?: string | null): string {
  const trimmed = url?.trim();
  if (!trimmed) return "remote device";
  try {
    return new URL(trimmed).host || trimmed;
  } catch {
    return trimmed.replace(/^https?:\/\//i, "").replace(/\/+$/, "") || "remote device";
  }
}

/** Returns true when the connected Home device also has a local coding worker attached on this computer. */
export function hasLocalRunnerConnection(runners: readonly RunnerRow[] = [], machines: readonly Machine[] = []): boolean {
  const runnerMatch = runners.some((runner) => {
    if (!runner.connected) return false;
    const name = runner.name.trim().toLowerCase();
    const place = (runner.place ?? "").trim().toLowerCase();
    return name === "runner" || name === "local" || place.includes("this computer") || place.includes("local");
  });
  if (runnerMatch) return true;

  return machines.some((machine) => {
    if (machine.state === "offline" || machine.runner === null) return false;
    const id = machine.id.trim().toLowerCase();
    return isLoopbackHost(machine.host) || id === "runner" || id === "local";
  });
}

/** Picks the single device that hosts the Home workspace so exactly one card carries the Home badge. */
export function resolveHomeDeviceId(
  machines: readonly Machine[] = [],
  runners: readonly RunnerRow[] = [],
  endpoint?: string | null,
): string | null {
  if (machines.length === 0) return null;

  let endpointHost = "";
  if (endpoint?.trim()) {
    try {
      endpointHost = new URL(endpoint).hostname.trim().toLowerCase();
    } catch {
      endpointHost = endpoint.trim().toLowerCase();
    }
  }

  const byEndpoint = endpointHost
    ? machines.find((m) => (m.host ?? "").trim().toLowerCase() === endpointHost || m.name.trim().toLowerCase() === endpointHost)
    : undefined;
  if (byEndpoint) return byEndpoint.id;

  const byLoopback = machines.find((m) => isLoopbackHost(m.host));
  if (byLoopback) return byLoopback.id;

  const byLocalId = machines.find((m) => {
    const id = m.id.trim().toLowerCase();
    return id === "home" || id === "local" || id === "runner" || id === "hub" || id === "main";
  });
  if (byLocalId) return byLocalId.id;

  const localRunner = runners.find((r) => {
    const place = (r.place ?? "").trim().toLowerCase();
    const name = r.name.trim().toLowerCase();
    return place.includes("this computer") || place.includes("local") || name === "local" || name === "runner";
  });
  if (localRunner) {
    const matched = machines.find((m) => m.id === localRunner.name || m.name === localRunner.name);
    if (matched) return matched.id;
  }

  return machines[0]?.id ?? null;
}

/** Returns true when only a single local device exists with no remote endpoint or fallback failover configured. */
export function isSingleLocalDevice(input: {
  connectionMode: ConnectionMode;
  activeUrl: string | null;
  primaryUrl: string | null;
  fallbackUrl?: string | null;
  hutStatus: HutStatusSnapshot | null;
  machines?: readonly Machine[];
  runners?: readonly RunnerRow[];
}): boolean {
  if (input.fallbackUrl?.trim()) return false;
  const endpoint = input.activeUrl ?? input.primaryUrl ?? (input.hutStatus?.running ? input.hutStatus.url : null);
  const localSidecarMatchesEndpoint = Boolean(input.hutStatus?.running && input.hutStatus.url && input.hutStatus.url === endpoint);
  const isRemote = Boolean(endpoint) && !isLoopbackUrl(endpoint) && !localSidecarMatchesEndpoint;
  if (isRemote) return false;
  if ((input.machines?.length ?? 0) > 1) return false;
  if ((input.runners?.length ?? 0) > 1) return false;
  return true;
}

/** Classifies whether this desktop app runs the user's Home device (with or without local worker) or connects remotely. */
export function resolveMachineRole(input: {
  connectionMode: ConnectionMode;
  activeUrl: string | null;
  primaryUrl: string | null;
  hutStatus: HutStatusSnapshot | null;
  runners?: readonly RunnerRow[];
  machines?: readonly Machine[];
}): MachineRoleSummary {
  const endpoint = input.activeUrl ?? input.primaryUrl ?? (input.hutStatus?.running ? input.hutStatus.url : null);
  const localSidecarMatchesEndpoint = Boolean(input.hutStatus?.running && input.hutStatus.url && input.hutStatus.url === endpoint);
  const isRemote = Boolean(endpoint) && !isLoopbackUrl(endpoint) && !localSidecarMatchesEndpoint;

  if (isRemote && endpoint) {
    const host = formatHutHost(endpoint);
    return {
      kind: "remote_client",
      badge: `Connected to ${host}`,
      tone: "info",
      headline: `Connected to ${host}`,
      description:
        "This app connects to your Home device on another computer. Your channels, memory, and threads live there; pair this device if you also want coding sessions to run locally.",
      endpointDisplay: endpoint,
      localHutRunning: Boolean(input.hutStatus?.running),
    };
  }

  const localRunner = hasLocalRunnerConnection(input.runners, input.machines);
  const endpointDisplay = endpoint ?? (input.connectionMode === "preview" ? "http://127.0.0.1:18990 (Preview)" : "http://127.0.0.1:18990");

  if (localRunner) {
    return {
      kind: "central_hut_and_runner",
      badge: "Home",
      tone: "success",
      headline: "This computer is your Home device",
      description:
        "Your channels, memory, threads, and local coding sessions run on this device. Companion phones and other computers connect here.",
      endpointDisplay,
      localHutRunning: Boolean(input.hutStatus?.running),
    };
  }

  return {
    kind: "central_hut",
    badge: "Home",
    tone: input.hutStatus?.running || input.connectionMode === "live" ? "success" : "accent",
    headline: "This computer is your Home device",
    description:
      "Your workspace, memory, tasks, and local agent turns run on this computer. Pair companion phones or add another device whenever you need more compute.",
    endpointDisplay,
    localHutRunning: Boolean(input.hutStatus?.running),
  };
}
