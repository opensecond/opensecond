import type { ConnectionView, InboundMemoryConfig, SpaceView } from "@/api";

/** How the Apps screen groups its accounts: under each Space they're usable from, or under each app. */
export type AppsGrouping = "space" | "app";

export const APPS_GROUPINGS: readonly { value: AppsGrouping; label: string }[] = [
  { value: "space", label: "By Space" },
  { value: "app", label: "By app" },
];

export interface AppsSection {
  key: string;
  title: string;
  /** A Space's colour, when it has one. */
  accent?: string | null;
  connections: ConnectionView[];
}

/** An app's name from its connector (`github` → GitHub), for the "By app" headings. */
export function appName(connector: string): string {
  const known: Record<string, string> = {
    github: "GitHub",
    gitlab: "GitLab",
    gmail: "Gmail",
    gcal: "Google Calendar",
    gdrive: "Google Drive",
    slack: "Slack",
    notion: "Notion",
    linear: "Linear",
    whatsapp: "WhatsApp",
    chrome: "Chrome",
    mcp: "MCP",
  };
  const id = connector.toLowerCase();
  return known[id] ?? (id === "" ? "Other" : id.charAt(0).toUpperCase() + id.slice(1));
}

const byLabel = (a: ConnectionView, b: ConnectionView) =>
  a.label.localeCompare(b.label) || (a.account ?? "").localeCompare(b.account ?? "") || a.id.localeCompare(b.id);

/**
 * The accounts in sections. By Space: each Space in its own order with every account usable there (one bound to all
 * Spaces shows under each), then any account in no Space you have. By app: each app (its connector) with every account
 * of it, so two Slack workspaces sit together; apps by name. Empty sections are left out.
 */
export function groupConnections(
  connections: readonly ConnectionView[],
  spaces: readonly SpaceView[] | null | undefined,
  by: AppsGrouping,
): AppsSection[] {
  if (by === "app") {
    const apps = new Map<string, ConnectionView[]>();
    for (const c of connections) apps.set(c.connector, [...(apps.get(c.connector) ?? []), c]);
    return [...apps.entries()]
      .map(([connector, list]) => ({ key: `app:${connector}`, title: appName(connector), connections: [...list].sort(byLabel) }))
      .sort((a, b) => a.title.localeCompare(b.title));
  }
  const known = spaces ?? [];
  const sections: AppsSection[] = known.map((s) => ({
    key: `space:${s.id}`,
    title: s.name,
    accent: s.accent ?? null,
    connections: connections.filter((c) => c.allSpaces || c.spaces.includes(s.id)).sort(byLabel),
  }));
  const ids = new Set(known.map((s) => s.id));
  const elsewhere = connections.filter((c) => !c.allSpaces && !c.spaces.some((id) => ids.has(id))).sort(byLabel);
  if (elsewhere.length > 0)
    sections.push({ key: "space:none", title: known.length === 0 ? "Your apps" : "In no Space", connections: elsewhere });
  return sections.filter((s) => s.connections.length > 0);
}

/** A connection's state in words, and whether it waits on you (then it carries the warm dot). */
export function connectionStatus(c: Pick<ConnectionView, "state" | "auth">): { text: string; waits: boolean } {
  switch (c.state) {
    case "needs_you":
      return { text: c.auth === "expired" ? "Sign in again" : "Finish setting up", waits: true };
    case "paused":
      return { text: "Paused", waits: false };
    case "read_only":
      return { text: "Read only", waits: false };
    case "asleep":
      return { text: "Asleep", waits: false };
    default:
      return { text: "Connected", waits: false };
  }
}

/** The external memory config after turning one Space in or out of it (the switch itself left as it is). */
export function withSpaceShared(config: InboundMemoryConfig, space: number, shared: boolean): InboundMemoryConfig {
  const rest = config.allowedSpaces.filter((id) => id !== space);
  return { ...config, allowedSpaces: shared ? [...rest, space].sort((a, b) => a - b) : rest };
}

/** What a privacy switch says about itself: on a server without it, that it needs a newer OpenSecond. */
export function privacyLine(kind: "local" | "memory", value: boolean | null): string {
  if (value === null) return "Needs a newer OpenSecond on your computer";
  if (kind === "local")
    return value ? "What comes in from your apps is read on your computer only" : "Hosted models may read what comes in to route it";
  return value ? "Chosen Spaces' memory can be read by apps you let in" : "Off: no app outside reads your memory";
}
