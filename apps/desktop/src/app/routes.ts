import type { OpenSecondState } from "@/api/types.ts";
import { COMPOSER_TEXT_MAX, LINK_SCHEME } from "@/api/wire.ts";
import { getDesktopKernel } from "@/plugins/kernelRef.ts";

export type SettingsPane =
  | "ember"
  | "appearance"
  | "devices"
  | "extensions"
  | "connections"
  | "sharing"
  | "privacy"
  | "advanced"
  | "account"
  | "chrome"
  | "aboutYou"
  | "credentials"
  | "agents"
  | "activity"
  | "updates"
  /** Where OpenSecond lives: this computer, the cloud, or a server you rent or bring (W8.4). */
  | "where";

export type DesktopRoute =
  | { kind: "room"; roomId: number }
  /** Full-screen new thread composer with remembered project/device/worktree and draft model/effort. */
  | { kind: "newThread"; spaceId?: number; agentId?: string }
  /** `agentId` keeps a page inside that external agent's Space: only what is its own. */
  | { kind: "approvals"; agentId?: string }
  | { kind: "approval"; approvalId: number; agentId?: string }
  | { kind: "people" }
  | { kind: "person"; personId: string }
  /** Work › Memory: what OpenSecond knows, what waits for a check, and the habits it is trying (W3.4). */
  | { kind: "memory" }
  /** Every teammate, what each one knows and may do, and adding one (W4.2). */
  | { kind: "teammates" }
  /** Apps › one app's setup: what it may do and its sign-in (W7.2); `ai`, `gmail`, `chrome` and `whatsapp` have their own flows (W8). */
  | { kind: "appConnect"; app: string }
  /** Apps › Accounts: an app used from several accounts, and AI plan usage (W7.3). */
  | { kind: "appAccounts" }
  /** Apps › Spaces › one Space: its accounts, what belongs to it, and the privacy wall (W7.4). */
  | { kind: "space"; spaceId?: number }
  | { kind: "machines" }
  | { kind: "environment"; environmentId?: string }
  | { kind: "jobs" }
  | { kind: "job"; jobId: string }
  | { kind: "scheduled" }
  | { kind: "nodeDetails"; roomId: number }
  | { kind: "settings"; pane?: SettingsPane; pluginId?: string; agentId?: string }
  | { kind: "connections" }
  | { kind: "calendar" }
  | { kind: "diary" }
  | { kind: "note" }
  | { kind: "browser" }
  | { kind: "onboarding" }
  | { kind: "connect" }
  | { kind: "gallery" }
  /** Developer Mode's Lab: gate receipts, scoreboard, breakage queue and replay. */
  | { kind: "lab" }
  /** Dynamic full-screen view registered by an extension via `ClientKernel`. */
  | { kind: "extension"; routeId: string; params?: Record<string, string> };

export type RouteKind = DesktopRoute["kind"];

export interface RouteMeta {
  kind: RouteKind;
  label: string;
  phase: 1 | 2 | 3 | 4;
  summary: string;
}

export const PHASE_ROUTE_META: Record<RouteKind, RouteMeta> = {
  room: { kind: "room", label: "Chat Room", phase: 2, summary: "Flagship streaming chat, chronicle spine, quoting, pinning, and queue." },
  newThread: {
    kind: "newThread",
    label: "New thread",
    phase: 2,
    summary: "Start a new thread with a chosen project, device, and model.",
  },
  connect: {
    kind: "connect",
    label: "Connect Device",
    phase: 1,
    summary: "Local background service, remote device pairing, and credentials vault.",
  },
  gallery: { kind: "gallery", label: "Design System", phase: 1, summary: "Live design tokens and primitive component gallery." },
  lab: {
    kind: "lab",
    label: "Lab",
    phase: 4,
    summary: "Developer Mode: the math behind each gate, the scoreboard, labels and a 7-day replay.",
  },
  approvals: { kind: "approvals", label: "Approvals", phase: 3, summary: "Pending and past action approval requests across agents." },
  approval: {
    kind: "approval",
    label: "Approval Detail",
    phase: 3,
    summary: "Cryptographic payload inspection with Approve/Reject controls.",
  },
  people: { kind: "people", label: "People", phase: 4, summary: "Searchable directory of people, 'now' cards, linked chats, and facts." },
  person: { kind: "person", label: "People", phase: 4, summary: "Shared context, recent rooms, and remembered facts." },
  memory: { kind: "memory", label: "Memory", phase: 4, summary: "What OpenSecond knows, what waits for a check, and what it is learning." },
  teammates: { kind: "teammates", label: "Teammates", phase: 4, summary: "Who works with you, what each one knows, and what it may do." },
  appConnect: { kind: "appConnect", label: "Connect", phase: 4, summary: "What an app may do, and signing in to it." },
  appAccounts: { kind: "appAccounts", label: "Accounts", phase: 4, summary: "Apps used from several accounts, and AI plan usage." },
  space: { kind: "space", label: "Spaces", phase: 4, summary: "A Space's accounts, what belongs to it, and its privacy wall." },
  machines: {
    kind: "machines",
    label: "Devices",
    phase: 4,
    summary: "Your Home device status, connected computers, hardware telemetry, and device pairing.",
  },
  environment: {
    kind: "environment",
    label: "Connection Diagnostics",
    phase: 4,
    summary: "Health probes, connection details, and troubleshooting actions.",
  },
  jobs: {
    kind: "jobs",
    label: "Activity",
    phase: 4,
    summary: "Execution plane: live sessions, workers, background services, and schedules across your devices.",
  },
  job: { kind: "job", label: "Job Detail", phase: 4, summary: "Command, logs, ports, and lifecycle controls for a background job." },
  scheduled: {
    kind: "scheduled",
    label: "Scheduled",
    phase: 4,
    summary: "Check-ins, watches, and recurring schedules inside Activity.",
  },
  nodeDetails: { kind: "nodeDetails", label: "Node Details", phase: 4, summary: "Distilled room card and sideways node links." },
  settings: { kind: "settings", label: "Settings", phase: 4, summary: "Appearance, devices, agents, accounts, connections, and updates." },
  connections: {
    kind: "connections",
    label: "Apps",
    phase: 4,
    summary: "Everything your assistant can reach, and what it may do there.",
  },
  calendar: { kind: "calendar", label: "Calendar", phase: 4, summary: "Day, week, and month view of calendar events and task deadlines." },
  diary: { kind: "diary", label: "Diary", phase: 4, summary: "Daily notes and assistant journal entries." },
  note: { kind: "note", label: "Quick Note", phase: 4, summary: "Fast distraction-free note capture saved directly to the diary." },
  browser: {
    kind: "browser",
    label: "Live Browser",
    phase: 4,
    summary: "Remote browser viewport with live frames and Take Over controls.",
  },
  onboarding: {
    kind: "onboarding",
    label: "Setup Wizard",
    phase: 4,
    summary: "Guided setup for your Home device, remote pairing, model provider, and mobile reach.",
  },
  extension: {
    kind: "extension",
    label: "Extension",
    phase: 4,
    summary: "Dynamic view contributed by an installed extension.",
  },
};

export function routeKey(route: DesktopRoute): string {
  switch (route.kind) {
    case "room":
      return `room:${route.roomId}`;
    case "newThread":
      return `newThread${route.spaceId != null ? `:${route.spaceId}` : ""}${route.agentId ? `:${route.agentId}` : ""}`;
    case "approvals":
      return route.agentId ? `${route.kind}:${route.agentId}` : route.kind;
    case "approval":
      return `approval:${route.approvalId}`;
    case "person":
      return `person:${route.personId}`;
    case "environment":
      return route.environmentId ? `environment:${route.environmentId}` : "environment";
    case "job":
      return `job:${route.jobId}`;
    case "appConnect":
      return `appConnect:${route.app}`;
    case "space":
      return route.spaceId ? `space:${route.spaceId}` : "space";
    case "nodeDetails":
      return `nodeDetails:${route.roomId}`;
    case "settings":
      if (route.pane && (route.pluginId ?? route.agentId)) return `settings:${route.pane}:${route.pluginId ?? route.agentId}`;
      return route.pane ? `settings:${route.pane}` : "settings";
    case "extension": {
      const entries = route.params ? Object.entries(route.params).sort(([a], [b]) => a.localeCompare(b)) : [];
      const suffix = entries.length > 0 ? `:${entries.map(([k, v]) => `${k}=${v}`).join("&")}` : "";
      return `extension:${route.routeId}${suffix}`;
    }
    default:
      return route.kind;
  }
}

export function sameRoute(a: DesktopRoute, b: DesktopRoute): boolean {
  return routeKey(a) === routeKey(b);
}

export function routeTitle(route: DesktopRoute, state?: OpenSecondState | null): string {
  if (route.kind === "room") {
    const found = state?.rooms?.find((r) => r.id === route.roomId);
    if (found) return found.name;
    return route.roomId === 1 ? (state?.emberName?.name ?? "OpenSecond") : `Room #${route.roomId}`;
  }
  if (route.kind === "settings" && route.pane === "connections") {
    return "Connections";
  }
  if (route.kind === "extension") {
    const k = getDesktopKernel();
    return (
      k?.resolveRoute(route.routeId)?.declaration.title ??
      k
        ?.listPlugins()
        .find((e) => e.enabled && e.manifest.routes?.some((r) => r.routeId === route.routeId))
        ?.manifest.routes?.find((r) => r.routeId === route.routeId)?.title ??
      (route.routeId || PHASE_ROUTE_META.extension.label)
    );
  }
  return PHASE_ROUTE_META[route.kind].label;
}

export interface ParsedDeepLink {
  route: DesktopRoute;
  draftText?: string;
  /**
   * A teammate to import (`opensecond://import/teammate/<slug>`): the link opens the Import teammate window over
   * wherever you are, so `route` (the Apps page) is only where a plain navigation would land.
   */
  importTeammate?: string;
}

/** A teammate's name in an import link or code: lowercase words joined by single hyphens, as the website writes them. */
export const TEAMMATE_SLUG_RE = /^[a-z0-9]+(-[a-z0-9]+)*$/;
const TEAMMATE_SLUG_MAX = 80;

/** The import code someone pastes, as text: `opensecond:teammate/<slug>`. */
export function teammateImportCode(slug: string): string {
  return `opensecond:teammate/${slug}`;
}

/** The link that opens the Import teammate window: `opensecond://import/teammate/<slug>`. */
export function teammateImportLink(slug: string): string {
  return `opensecond://import/teammate/${slug}`;
}

function cleanTeammateSlug(raw: string | undefined): string | null {
  if (!raw) return null;
  let decoded = raw;
  try {
    decoded = decodeURIComponent(raw);
  } catch {
    return null;
  }
  const slug = decoded.trim().toLowerCase();
  return slug.length <= TEAMMATE_SLUG_MAX && TEAMMATE_SLUG_RE.test(slug) ? slug : null;
}

/**
 * Reads a teammate from what someone pasted or opened: an import code (`opensecond:teammate/<slug>`), an import link
 * (`opensecond://import/teammate/<slug>`), or, when `allowBareSlug` is set, the bare name (`product-friend`). Spaces
 * around it, a trailing slash, and a query or fragment are ignored; anything else that isn't a teammate is `null`.
 */
export function parseTeammateImport(text: string, options?: { allowBareSlug?: boolean }): string | null {
  const trimmed = text.trim().replace(/^["'<]+|[>"']+$/g, "");
  if (!trimmed) return null;
  const withoutTail = (trimmed.split(/[?#]/)[0] ?? "").replace(/\/+$/, "");
  const lower = withoutTail.toLowerCase();
  for (const prefix of ["opensecond://import/teammate/", "opensecond:teammate/", "opensecond:import/teammate/"]) {
    if (lower.startsWith(prefix)) {
      const rest = withoutTail.slice(prefix.length);
      return rest.includes("/") ? null : cleanTeammateSlug(rest);
    }
  }
  return options?.allowBareSlug && !lower.includes(":") && !lower.includes("/") ? cleanTeammateSlug(withoutTail) : null;
}

const SETTINGS_PANES: ReadonlySet<SettingsPane> = new Set<SettingsPane>([
  "ember",
  "appearance",
  "devices",
  "connections",
  "sharing",
  "privacy",
  "advanced",
  "account",
  "chrome",
  "aboutYou",
  "credentials",
  "agents",
  "activity",
  "updates",
  "where",
]);

function parsePositiveInt(raw: string | undefined): number | null {
  if (!raw) return null;
  const cleaned = raw.trim().replace(/^T-/i, "");
  if (!/^\d+$/.test(cleaned)) return null;
  const n = Number.parseInt(cleaned, 10);
  return Number.isSafeInteger(n) && n > 0 ? n : null;
}

function normalizeDeepLinkPluginId(raw: string | undefined): string | undefined {
  if (!raw) return undefined;
  let decoded = raw;
  try {
    decoded = decodeURIComponent(raw);
  } catch {
    decoded = raw;
  }
  const cleaned = decoded
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_-]/g, "");
  return cleaned || undefined;
}

function resolveExtensionAliasDeepLink(rawUrl: string, searchParams?: URLSearchParams): ParsedDeepLink | null {
  const kernel = getDesktopKernel();
  if (!kernel || typeof kernel.resolveRouteByAlias !== "function") return null;
  const match = kernel.resolveRouteByAlias(rawUrl);
  if (!match) return null;
  const merged: Record<string, string> = { ...match.params };
  if (searchParams) {
    for (const [k, v] of searchParams.entries()) {
      if (!(k in merged) && v.trim() !== "") merged[k] = v;
    }
  }
  const params = Object.keys(merged).length > 0 ? merged : undefined;
  return {
    route: {
      kind: "extension",
      routeId: match.routeId,
      ...(params ? { params } : {}),
    },
  };
}

/** Parses `opensecond://...` deep links for Core routes and delegates extension aliases via `ClientKernel`. */
export function parseDeepLink(rawUrl: string): ParsedDeepLink | null {
  if (!rawUrl || !rawUrl.toLowerCase().startsWith(LINK_SCHEME)) return null;
  const withoutHash = rawUrl.split("#")[0] ?? rawUrl;
  let parsed: URL;
  try {
    parsed = new URL(withoutHash);
  } catch {
    return null;
  }

  const host = parsed.hostname.toLowerCase();
  const segments = parsed.pathname
    .split("/")
    .map((s) => s.trim())
    .filter(Boolean);

  if (segments.length > 2) return resolveExtensionAliasDeepLink(withoutHash, parsed.searchParams);

  switch (host) {
    case "chat": {
      const rawText = parsed.searchParams.get("text");
      const rawRoom = parsed.searchParams.get("room") ?? segments[0];
      const parsedRoom = rawRoom ? Number.parseInt(rawRoom, 10) : 1;
      const roomId = Number.isFinite(parsedRoom) && parsedRoom > 0 ? parsedRoom : 1;
      const draftText = rawText ? rawText.slice(0, COMPOSER_TEXT_MAX) : undefined;
      return { route: { kind: "room", roomId }, ...(draftText ? { draftText } : {}) };
    }
    case "devices":
    case "machines":
    case "huts":
      return { route: { kind: "machines" } };
    case "settings": {
      if (segments[0]?.toLowerCase() === "plugins") {
        const pluginId = normalizeDeepLinkPluginId(segments[1]);
        return pluginId
          ? { route: { kind: "settings", pane: "connections", pluginId } }
          : { route: { kind: "settings", pane: "connections" } };
      }
      const candidate = segments[0] as SettingsPane | undefined;
      return candidate && SETTINGS_PANES.has(candidate)
        ? { route: { kind: "settings", pane: candidate } }
        : { route: { kind: "settings" } };
    }
    case "apps":
    case "connections":
    case "plugins":
    case "plugin": {
      // One app's setup still lives in Settings › Connections; the directory is its own page.
      const pluginId = normalizeDeepLinkPluginId(segments[0]);
      return pluginId ? { route: { kind: "settings", pane: "connections", pluginId } } : { route: { kind: "connections" } };
    }
    case "scheduled":
      return { route: { kind: "scheduled" } };
    case "approvals":
      return { route: { kind: "approvals" } };
    case "approval": {
      const id = parsePositiveInt(segments[0]);
      return id ? { route: { kind: "approval", approvalId: id } } : { route: { kind: "approvals" } };
    }
    case "browser":
      return { route: { kind: "browser" } };
    case "calendar":
      return { route: { kind: "calendar" } };
    case "dark":
      // The Dark room isn't shown in the app; old links land in Main chat.
      return { route: { kind: "room", roomId: 1 } };
    case "diary":
      return { route: { kind: "diary" } };
    case "note":
      return { route: { kind: "note" } };
    case "people":
      return { route: { kind: "people" } };
    case "memory":
      return { route: { kind: "memory" } };
    case "teammates":
    case "agents":
      return { route: { kind: "teammates" } };
    case "connect-app": {
      const app = normalizeDeepLinkPluginId(segments[0]);
      return app ? { route: { kind: "appConnect", app } } : { route: { kind: "connections" } };
    }
    case "accounts":
      return { route: { kind: "appAccounts" } };
    case "space":
    case "spaces": {
      const id = parsePositiveInt(segments[0]);
      return { route: id ? { kind: "space", spaceId: id } : { kind: "space" } };
    }
    case "person": {
      const id = segments[0];
      return id ? { route: { kind: "person", personId: decodeURIComponent(id) } } : { route: { kind: "people" } };
    }
    case "jobs":
    case "working":
    case "activity":
      return { route: { kind: "jobs" } };
    case "job": {
      const id = segments[0];
      return id ? { route: { kind: "job", jobId: decodeURIComponent(id) } } : { route: { kind: "jobs" } };
    }
    case "environments":
    case "environment": {
      const id = segments[0];
      return id ? { route: { kind: "environment", environmentId: decodeURIComponent(id) } } : { route: { kind: "environment" } };
    }
    case "node":
    case "nodedetails": {
      const id = parsePositiveInt(segments[0]) ?? 1;
      return { route: { kind: "nodeDetails", roomId: id } };
    }
    case "onboarding":
    case "setup":
      return { route: { kind: "onboarding" } };
    case "connect":
      return { route: { kind: "connect" } };
    case "gallery":
      return { route: { kind: "gallery" } };
    case "lab":
      return { route: { kind: "lab" } };
    case "import": {
      // opensecond://import/teammate/<slug>: the website's Import. It carries the teammate's name and nothing else.
      if (segments[0]?.toLowerCase() !== "teammate") return null;
      const slug = cleanTeammateSlug(segments[1]);
      return slug ? { route: { kind: "connections" }, importTeammate: slug } : null;
    }
    default:
      return resolveExtensionAliasDeepLink(withoutHash, parsed.searchParams);
  }
}
