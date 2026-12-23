import type { ClaudeAccount, Machine } from "@/api";
import type { IconName } from "@/ui";
import { percent } from "@/format/size";
import { parseInstant, relative, weekday } from "@/format/time";
import { contrast, mix } from "@/theme/colors";

// What a hut's card says (a hut is a computer the assistant works on, a machine of GET /api/machines): its kind, whether
// it is online or asleep and since when, its sessions and resources, and each of its accounts with how much of it is used.
// The desktop's Huts page says the same (apps/desktop/src/features/huts/).

/** What kind of computer a hut is: from the platform its runner reports, a server when its name says so. */
export type HutKind = "mac" | "linux" | "windows" | "server" | "cloud" | "computer";

const serverWords = ["server", "vps", "srv", "nas"];

export function hutKind(machine: Machine): HutKind {
  const platform = (machine.platform ?? "").toLowerCase();
  const named = `${machine.name} ${machine.host ?? ""}`.toLowerCase();
  if (platform === "darwin" || platform === "macos") return "mac";
  if (platform === "win32" || platform === "windows") return "windows";
  if (platform === "cloud") return "cloud";
  if (serverWords.some((w) => named.includes(w))) return "server";
  return platform === "linux" ? "linux" : "computer";
}

export const kindWord: Record<HutKind, string> = {
  mac: "Mac",
  linux: "Linux PC",
  windows: "Windows PC",
  server: "Server",
  cloud: "Cloud",
  computer: "Computer",
};

/** The kind's icon: a laptop for one with a battery, else a desktop's screen, a rack or a cloud. */
export function kindIcon(kind: HutKind, laptop: boolean): IconName {
  if (laptop && (kind === "mac" || kind === "linux" || kind === "windows")) return "laptop-outline";
  if (kind === "server") return "server-outline";
  if (kind === "cloud") return "cloud-outline";
  if (kind === "computer") return "hardware-chip-outline";
  return "desktop-outline";
}

/** Online: its runner reports. Quiet: none for a minute, still counted on. Asleep: none for two. Not yet: never. */
export type Presence = "online" | "quiet" | "asleep" | "notYet";

export function presenceOf(machine: Machine): Presence {
  if (machine.state === "ok" || machine.state === "warn" || machine.state === "low") return "online";
  if (machine.state === "stale") return "quiet";
  if (machine.state === "offline") return "asleep";
  return "notYet";
}

export const presenceWord: Record<Presence, string> = {
  online: "Online",
  quiet: "Quiet",
  asleep: "Asleep",
  notYet: "Not reported yet",
};

/** What an asleep hut's head says under its kind, quietly: being asleep isn't a fault. */
export const asleepNote = "Won't take new sessions until it wakes";

/** How long ago, short: "just now", "5 min ago", "2 h ago", "3 d ago". */
export function ago(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86_400) return `${Math.floor(s / 3600)} h ago`;
  return `${Math.floor(s / 86_400)} d ago`;
}

/** How long since its last report: from its last sample's time, else the age the server gave. */
function silentFor(machine: Machine, now: Date): number | null {
  const seen = parseInstant(machine.seen);
  return seen ? (now.getTime() - seen.getTime()) / 1000 : (machine.age ?? null);
}

/** The pill: "Online", "Asleep · 2 h ago". */
export function pillLine(machine: Machine, now: Date = new Date()): string {
  const presence = presenceOf(machine);
  const word = presenceWord[presence];
  if (presence === "online" || presence === "notYet") return word;
  const seconds = silentFor(machine, now);
  return seconds === null ? word : `${word} · ${ago(seconds)}`;
}

/** "2 open · 1 working · 2 queued", "None". */
export function sessionsLine(machine: Machine): string {
  const sessions = machine.sessions ?? [];
  const open = sessions.length;
  const working = sessions.filter((s) => s.running).length;
  const queued = machine.runner?.queued ?? 0;
  if (open === 0 && queued === 0) return "None";
  return [`${open} open`, working > 0 ? `${working} working` : null, queued > 0 ? `${queued} queued` : null].filter(Boolean).join(" · ");
}

const GB = 1024 ** 3;
/** A GPU busier than this share isn't idle. */
const idle = 0.03;

/** In whole numbers: "CPU 12% · RAM 18 / 64 GB · GPU idle"; null when its runner measures none of them. */
export function resourcesLine(machine: Machine): string | null {
  const parts: string[] = [];
  if (machine.cpu?.usage !== null && machine.cpu?.usage !== undefined) parts.push(`CPU ${percent(machine.cpu.usage)}`);
  if (machine.memory) {
    const total = machine.memory.total ?? 0;
    const available = machine.memory.available ?? 0;
    parts.push(`RAM ${Math.round((total - available) / GB)} / ${Math.round(total / GB)} GB`);
  }
  const gpus = machine.gpus ?? [];
  const utils = gpus.map((g) => g.util).filter((u): u is number => u !== null && u !== undefined);
  if (utils.length > 0) {
    const busiest = Math.max(...utils);
    const gpu = gpus.length > 1 ? "GPUs" : "GPU";
    parts.push(busiest < idle ? `${gpu} idle` : `${gpu} ${percent(busiest)}`);
  }
  return parts.length > 0 ? parts.join(" · ") : null;
}

/** How old an asleep hut's figures are: "as of 2 h ago"; null for a hut that is there, or an unknown age. */
export function asOf(machine: Machine, now: Date = new Date()): string | null {
  if (presenceOf(machine) !== "asleep") return null;
  const seconds = silentFor(machine, now);
  return seconds === null ? null : `as of ${ago(seconds)}`;
}

/** "Updated just now", "Updated 3 min ago". */
export function updatedLine(fetched: Date, now: Date = new Date()): string {
  const seconds = (now.getTime() - fetched.getTime()) / 1000;
  return seconds < 60 ? "Updated just now" : `Updated ${ago(seconds)}`;
}

/** The runner an account without one is kept on (the server's own word for it). */
const linuxRunner = "runner";

/** The accounts kept on the hut, in the server's order. */
export function accountsOn(accounts: readonly ClaudeAccount[] | null | undefined, machine: Machine): ClaudeAccount[] {
  return (accounts ?? []).filter((a) => (a.machine ?? linuxRunner) === machine.id);
}

/** fine: 70% used or less. low: over 70%. out: over 90%, or it can't take work now. unknown: its use isn't known. */
export type RoomTone = "fine" | "low" | "out" | "unknown";

/** One of an account's windows, as Settings' usage bars show it. */
export interface RoomWindow {
  label: "5-hour" | "Week";
  /** "42% used", or "not reported". */
  value: string;
  /** How much is used, 0…1, for its bar; null when it isn't reported. */
  share: number | null;
  tone: RoomTone;
  /** "resets 19:20 · in 2 h", "resets Tue 16:00 · in 3 days"; null when it isn't known or has passed. */
  resets: string | null;
}

export interface Room {
  /** On the row's right, when the account can't take work or has no figures: "Not logged in", "Off", "Out until 18:00", "Not checked yet". */
  value: string | null;
  /** The value's colour. */
  tone: RoomTone;
  /** Its 5-hour and week windows, when any use is known (none while it isn't logged in). */
  windows: RoomWindow[];
  /** Under them, on an asleep hut: "Checked 2 h ago". */
  detail: string;
}

const clock = (at: Date) => `${String(at.getHours()).padStart(2, "0")}:${String(at.getMinutes()).padStart(2, "0")}`;

/** Green to 70% used, amber over it, red over 90%, as Settings' usage bars. */
const usedTone = (used: number): RoomTone => (used > 90 ? "out" : used > 70 ? "low" : "fine");

/** "resets 19:20 · in 2 h" today, "resets Tue 16:00 · in 3 days" another day; null when it has passed. */
function resetsLine(at: Date | null, now: Date): string | null {
  if (!at || at <= now) return null;
  const day = at.toDateString() === now.toDateString() ? "" : `${weekday(at)} `;
  return `resets ${day}${clock(at)} · ${relative(at, now)}`;
}

/**
 * An account's use: each window's share used with when it resets, as Settings' usage bars. An unknown 5-hour use is
 * said as not reported, never read as 0% used; an account with no use known at all hasn't been checked yet. `asleep`:
 * its hut is asleep, so the row says how old the figures are.
 */
export function room(account: ClaudeAccount, now: Date = new Date(), asleep = false): Room {
  const h5 = account.used5h ?? null;
  const week = account.used7d ?? null;
  const window = (label: RoomWindow["label"], used: number | null, resets: ClaudeAccount["resets5h"]): RoomWindow => {
    const n = used === null ? null : Math.min(Math.max(used, 0), 100);
    return {
      label,
      value: n === null ? "not reported" : `${Math.round(n)}% used`,
      share: n === null ? null : n / 100,
      tone: n === null ? "unknown" : usedTone(n),
      resets: resetsLine(parseInstant(resets), now),
    };
  };
  const windows =
    (h5 === null && week === null) || account.loggedIn === false
      ? []
      : [window("5-hour", h5, account.resets5h), window("Week", week, account.resets7d)];
  const checked = parseInstant(account.checked);
  const detail = asleep && checked ? `Checked ${ago((now.getTime() - checked.getTime()) / 1000)}` : "";
  const said = (value: string | null, tone: RoomTone): Room => ({ value, tone, windows, detail });
  if (account.loggedIn === false) return said("Not logged in", "out");
  if (account.enabled === false) return said("Off", "out");
  const until = parseInstant(account.limitedUntil);
  if (until && until > now) return said(`Out until ${clock(until)}`, "out");
  if (h5 === null && week === null) return said("Not checked yet", "unknown");
  return said(null, usedTone(Math.max(h5 ?? 0, week ?? 0)));
}

/** Context used to identify which device in the list is the user's primary Home computer. */
export interface HomeDeviceContext {
  homeMachineId?: string | null;
  serverHost?: string | null;
  all?: readonly Machine[];
}

function normalizeHost(raw: string | null | undefined): string | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  if (!trimmed) return null;
  try {
    const parsed = trimmed.includes("://") ? new URL(trimmed) : new URL(`https://${trimmed}`);
    const host = parsed.hostname.toLowerCase();
    return host === "" || host.endsWith(".invalid") ? null : host;
  } catch {
    const bare = trimmed.split("/")[0]?.split(":")[0]?.toLowerCase() ?? "";
    return bare === "" || bare.endsWith(".invalid") ? null : bare;
  }
}

function directHomeMatch(machine: Machine, homeMachineId: string | null | undefined, host: string | null): boolean {
  if (homeMachineId && machine.id === homeMachineId) return true;
  const machineHost = normalizeHost(machine.host);
  return Boolean(host && machineHost && machineHost === host);
}

/** Whether `machine` is the primary Home computer for this workspace. */
export function isHomeDevice(machine: Machine, ctx: HomeDeviceContext): boolean {
  const host = normalizeHost(ctx.serverHost);
  if (directHomeMatch(machine, ctx.homeMachineId, host)) return true;
  const all = ctx.all;
  if (!all || all.length === 0) return false;
  if (all.some((m) => directHomeMatch(m, ctx.homeMachineId, host))) return false;
  const local = all.find((m) => m.id === "local" || m.id === "home");
  if (local) return machine.id === local.id;
  return all[0]?.id === machine.id;
}

/** Best human-readable display name for the user's Home computer. */
export function resolveHomeDeviceName(
  machines: readonly Machine[] | undefined,
  ctx: { homeMachineId?: string | null; serverHost?: string | null; cachedName?: string | null },
): string {
  const list = machines ?? [];
  const home = list.find((m) => isHomeDevice(m, { ...ctx, all: list }));
  if (home && home.name.trim() !== "") return home.name.trim();
  const cached = ctx.cachedName?.trim();
  if (cached) return cached;
  return normalizeHost(ctx.serverHost) ?? "Home";
}

/** The line over the cards: "2 devices · 1 asleep", "1 device". */
export function countLine(machines: readonly Machine[]): string {
  const asleep = machines.filter((m) => presenceOf(m) === "asleep").length;
  const devices = machines.length === 1 ? "1 device" : `${machines.length} devices`;
  return asleep === 0 ? devices : `${devices} · ${asleep} asleep`;
}

/** A soft tint of `ink` over `ground` for a pill, and `ink` taken darker (lighter on a dark ground) until it reads on it at 4.5:1. */
export function tinted(ink: string, ground: string): { fill: string; text: string } {
  const fill = mix(ink, ground, 0.15);
  const toward = contrast(fill, "#000000") > contrast(fill, "#FFFFFF") ? "#000000" : "#FFFFFF";
  let text = ink;
  for (let share = 0.05; contrast(text, fill) < 4.5 && share <= 1; share += 0.05) text = mix(toward, ink, share);
  return { fill, text };
}

/** A bar's track on `ground`, and its outline: the muted ink mixed in until the edge stands out at 3:1. */
export function track(muted: string, ground: string): { fill: string; line: string } {
  let line = mix(muted, ground, 0.5);
  for (let share = 0.55; contrast(line, ground) < 3 && share <= 1; share += 0.05) line = mix(muted, ground, share);
  return { fill: mix(muted, ground, 0.12), line };
}
