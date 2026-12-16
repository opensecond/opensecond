import type { ProviderInstance, SwitchPage } from "@/api/types.ts";
import type { IconName } from "@/design-system/index.ts";
import antigravityLogo from "@/design-system/logos/antigravity.svg";
import braveLogo from "@/design-system/logos/brave.svg";
import chromeLogo from "@/design-system/logos/chrome.svg";
import claudeLogo from "@/design-system/logos/claude.svg";
import cursorLogo from "@/design-system/logos/cursor.svg";
import geminiLogo from "@/design-system/logos/gemini.svg";
import githubLogo from "@/design-system/logos/github.svg";
import gmailLogo from "@/design-system/logos/gmail.svg";
import calendarLogo from "@/design-system/logos/googlecalendar.svg";
import linearLogo from "@/design-system/logos/linear.svg";
import mistralLogo from "@/design-system/logos/mistral.svg";
import notionLogo from "@/design-system/logos/notion.svg";
import ollamaLogo from "@/design-system/logos/ollama.svg";
import openaiLogo from "@/design-system/logos/openai.svg";
import openrouterLogo from "@/design-system/logos/openrouter.svg";
import postgresLogo from "@/design-system/logos/postgres.svg";
import slackLogo from "@/design-system/logos/slack.svg";
import whatsappLogo from "@/design-system/logos/whatsapp.svg";
import type { ConnectionHubItem } from "@/features/settings/connectionsCatalog.ts";
import { MCP_PLUGIN_CATALOG, resolveMcpPluginLiveState } from "@/features/settings/pluginsCatalog.ts";

/** The Browse rail's categories, in order; a category shows only when something is in it. */
export const CATEGORIES = [
  { id: "ai", label: "AI assistants & agents" },
  { id: "mail", label: "Mail & chat" },
  { id: "calendar", label: "Calendar & notes" },
  { id: "files", label: "Files & docs" },
  { id: "money", label: "Money & shopping" },
  { id: "devices", label: "Home & devices" },
  { id: "health", label: "Health & fitness" },
  { id: "travel", label: "Travel & maps" },
  { id: "work", label: "Work & projects" },
  { id: "code", label: "Code & dev" },
  { id: "added", label: "MCP servers you added" },
] as const;
export type CategoryId = (typeof CATEGORIES)[number]["id"];

/** Canvas Connection Tile states. `attention` needs the person; `paused` is switched off. */
export type EntryState = "connected" | "attention" | "paused" | "available";

/**
 * What opening an entry does: its setup in Settings › Connections, the AI providers page, or (for an app the server
 * can't set up itself yet) asking the assistant in Main chat to find and add its MCP server.
 */
export type EntryAction = { kind: "plugin"; pluginId: string } | { kind: "ai" } | { kind: "ask" };

export interface Mark {
  logo?: string;
  mono?: boolean;
  icon?: IconName;
}

export interface DirectoryEntry {
  id: string;
  name: string;
  /** One line: what it does for you, or how it's connected. */
  detail: string;
  category: CategoryId;
  state: EntryState;
  /** Shown in the Needs you banner. */
  problem?: string;
  /** Connected AIs: the plan it uses ("Max"). */
  plan?: string;
  /** Connected, but may only read (canvas "Read only"). */
  readOnly?: boolean;
  /** In "Suggested for you" / "Requested by you". */
  suggested?: boolean;
  requested?: boolean;
  mark: Mark;
  action: EntryAction;
}

const BUILTIN: Record<string, { category: CategoryId; blurb: string; mark: Mark }> = {
  gmail: { category: "mail", blurb: "Reads and searches your inbox", mark: { logo: gmailLogo } },
  slack: { category: "mail", blurb: "Channels and mentions", mark: { logo: slackLogo } },
  whatsapp: { category: "mail", blurb: "Pings you when something needs you", mark: { logo: whatsappLogo } },
  calendar: { category: "calendar", blurb: "Meetings and reminders from your Mac", mark: { logo: calendarLogo } },
  chrome: { category: "devices", blurb: "Browses with your Chrome profiles", mark: { logo: chromeLogo } },
  mac: { category: "devices", blurb: "Works in the apps on your Mac", mark: { icon: "laptop" } },
  runners: { category: "devices", blurb: "Your other computers take on the work", mark: { icon: "server" } },
};

const MCP: Record<string, { category: CategoryId; blurb: string; mark: Mark }> = {
  github: { category: "code", blurb: "Repositories, issues and pull requests", mark: { logo: githubLogo, mono: true } },
  linear: { category: "work", blurb: "Issues and projects", mark: { logo: linearLogo, mono: true } },
  notion: { category: "calendar", blurb: "Your notes and wikis", mark: { logo: notionLogo, mono: true } },
  filesystem: { category: "files", blurb: "A folder on this computer", mark: { icon: "folder" } },
  postgres: { category: "code", blurb: "Reads a Postgres database", mark: { logo: postgresLogo } },
  "brave-search": { category: "work", blurb: "Searches the web", mark: { logo: braveLogo } },
  "bunyan-memory": { category: "calendar", blurb: "A long-term memory server", mark: { icon: "sparkles" } },
};

/** The AIs your assistant can hand work to. `driver` marks the ones the app can tell are connected. */
const AIS: readonly { id: string; name: string; blurb: string; mark: Mark; driver?: string }[] = [
  {
    id: "claude",
    name: "Claude",
    blurb: "Writes code and long documents",
    mark: { logo: claudeLogo },
    driver: "claude",
  },
  {
    id: "chatgpt",
    name: "ChatGPT",
    blurb: "Does deep research when a task needs it",
    mark: { logo: openaiLogo, mono: true },
    driver: "codex",
  },
  { id: "antigravity", name: "Antigravity", blurb: "Takes on big coding jobs that run for hours", mark: { logo: antigravityLogo } },
  { id: "gemini", name: "Gemini", blurb: "Searches and summarizes with your Google AI plan", mark: { logo: geminiLogo } },
  { id: "cursor", name: "Cursor", blurb: "Uses your Cursor plan for code", mark: { logo: cursorLogo, mono: true } },
  { id: "openrouter", name: "OpenRouter", blurb: "One key, hundreds of models", mark: { logo: openrouterLogo, mono: true } },
  { id: "mistral", name: "Mistral", blurb: "Fast European models", mark: { logo: mistralLogo, mono: true } },
  { id: "ollama", name: "Ollama", blurb: "Runs models on this computer", mark: { logo: ollamaLogo, mono: true } },
  { id: "codex", name: "Codex", blurb: "Fixes code in your projects, with your ChatGPT plan", mark: { logo: openaiLogo, mono: true } },
];

export interface DirectoryInput {
  hubItems: readonly ConnectionHubItem[];
  switches: SwitchPage;
  providers: readonly ProviderInstance[];
}

function hubState(item: ConnectionHubItem): EntryState {
  if (item.status === "connected") return "connected";
  return item.errorText ? "attention" : "available";
}

/** Everything the app can connect, with its live state: built-ins, the MCP catalog, servers you added, and AIs. */
export function buildDirectory({ hubItems, switches, providers }: DirectoryInput): DirectoryEntry[] {
  const entries: DirectoryEntry[] = [];

  for (const ai of AIS) {
    const live = ai.driver ? providers.find((p) => p.driver === ai.driver && p.enabled && p.health.auth === "authenticated") : undefined;
    const plan = live?.health.authDetail?.trim();
    entries.push({
      id: ai.id,
      name: ai.name,
      // Connected: the plan first, as on the canvas ("Max plan · writes code and long documents").
      detail:
        live && plan ? `${plan[0]!.toUpperCase()}${plan.slice(1)} plan · ${ai.blurb[0]!.toLowerCase()}${ai.blurb.slice(1)}` : ai.blurb,
      category: "ai",
      state: live ? "connected" : "available",
      ...(live && plan ? { plan: `${plan[0]!.toUpperCase()}${plan.slice(1)}` } : {}),
      mark: ai.mark,
      action: { kind: "ai" },
    });
  }

  for (const item of hubItems) {
    const meta = BUILTIN[item.id];
    if (!meta) continue;
    const state = hubState(item);
    entries.push({
      id: item.id,
      name: item.name,
      detail: state === "available" ? meta.blurb : item.detail,
      category: meta.category,
      state,
      ...(state === "attention" ? { problem: item.errorText ?? item.detail } : {}),
      mark: meta.mark,
      action: { kind: "plugin", pluginId: item.id },
    });
  }

  const matched = new Set<string>();
  for (const plugin of MCP_PLUGIN_CATALOG) {
    const meta = MCP[plugin.id];
    if (!meta) continue;
    const live = resolveMcpPluginLiveState(plugin, switches);
    if (live.server) matched.add(live.server.name);
    const state: EntryState =
      live.status === "connected"
        ? "connected"
        : live.status === "needs_attention"
          ? "attention"
          : live.status === "disabled"
            ? "paused"
            : "available";
    entries.push({
      id: plugin.id,
      name: plugin.name,
      detail: state === "paused" ? "Paused" : meta.blurb,
      category: meta.category,
      state,
      ...(state === "attention" ? { problem: live.server?.error ?? "It stopped answering." } : {}),
      mark: meta.mark,
      action: { kind: "plugin", pluginId: plugin.id },
    });
  }

  for (const server of switches.mcp) {
    if (server.fixed || matched.has(server.name)) continue;
    const state: EntryState =
      server.state === "failed" || server.state === "needs-auth"
        ? "attention"
        : server.on && server.state === "connected"
          ? "connected"
          : "paused";
    entries.push({
      id: `mcp:${server.name}`,
      name: server.name,
      detail: state === "paused" ? "Paused" : (server.note ?? "An MCP server you added"),
      category: "added",
      state,
      ...(state === "attention" ? { problem: server.error ?? "It needs you to sign in again." } : {}),
      mark: { icon: "plug" },
      action: { kind: "plugin", pluginId: "mcp" },
    });
  }

  return entries;
}

/** Yours: what is set up (connected, needing you, or paused), the ones that need you first. */
export function yoursOf(entries: readonly DirectoryEntry[]): DirectoryEntry[] {
  const rank = { attention: 0, connected: 1, paused: 2, available: 3 } as const;
  return entries.filter((e) => e.state !== "available").sort((a, b) => rank[a.state] - rank[b.state]);
}

/** Case-insensitive match on every word of `query` against an entry's name, detail and category. */
export function matchesEntry(entry: DirectoryEntry, query: string): boolean {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return true;
  const label = CATEGORIES.find((c) => c.id === entry.category)?.label ?? "";
  const hay = `${entry.name} ${entry.detail} ${label}`.toLowerCase();
  return words.every((w) => hay.includes(w));
}
