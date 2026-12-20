import type { ConnectionView, InboundMemoryConfig, SpaceView } from "@/api";
import type { IconName } from "@/ui";

/** How the Apps screen groups its accounts: under each Space they're usable from, or under each app. */
export type AppsGrouping = "space" | "app";

export const APPS_GROUPINGS: readonly { value: AppsGrouping; label: string }[] = [
  { value: "space", label: "By space" },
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

/** What the Apps page shows: your own accounts, or the place to find and add more (and share memory out). */
export type AppsView = "yours" | "browse";

/** The glyph in an app's tile (the app has no brand logos): what the app is for, or what kind of connection it is. */
export function connectorIcon(connector: string, kind?: ConnectionView["kind"]): IconName {
  const known: Record<string, IconName> = {
    github: "git-branch-outline",
    gitlab: "git-branch-outline",
    gmail: "at",
    gcal: "today-outline",
    gdrive: "folder-outline",
    slack: "hash",
    notion: "document-text-outline",
    linear: "checkbox-outline",
    whatsapp: "chatbubble-outline",
    imessage: "chatbubble-outline",
    chrome: "globe-outline",
    mcp: "cube-outline",
  };
  const id = connector.toLowerCase();
  if (known[id]) return known[id];
  if (kind === "ai") return "sparkles-outline";
  if (kind === "device") return "desktop-outline";
  if (kind === "mcp") return "cube-outline";
  return "grid-outline";
}

/** The dot at an app's right: the sun while an account waits on you, green while one works, else a quiet grey. */
export type AppDot = "waits" | "ok" | "quiet";

export function appDot(connections: readonly Pick<ConnectionView, "state" | "auth">[]): AppDot {
  if (connections.some((c) => connectionStatus(c).waits)) return "waits";
  if (connections.some((c) => c.state === "connected" || c.state === "read_only")) return "ok";
  return "quiet";
}

/**
 * An app's line under its name: one account says who it is signed in as (and its state, unless it simply works); more
 * than one say how they stand together.
 */
export function appLine(connections: readonly ConnectionView[]): string {
  if (connections.length === 1) {
    const [only] = connections;
    const status = connectionStatus(only!).text;
    return [only!.account, status === "Connected" ? null : status].filter(Boolean).join(" · ") || status;
  }
  const waiting = connections.filter((c) => connectionStatus(c).waits).length;
  if (waiting > 0) return `${waiting} of ${connections.length} ${waiting === 1 ? "waits" : "wait"} on you`;
  const states = [...new Set(connections.map((c) => connectionStatus(c).text))];
  return states.length === 1 ? `All ${states[0]!.toLowerCase()}` : states.join(" · ");
}

/** The muted count after an app's name: "· 2 accounts", or nothing for one. */
export function accountsNote(count: number): string | null {
  return count > 1 ? `· ${count} accounts` : null;
}

/** The connectors that carry private chats: the privacy wall names the ones you have. */
const PRIVATE_CHATS = ["whatsapp", "imessage", "signal", "telegram", "sms"];

/** The privacy wall's title: the private-chat apps you connected ("WhatsApp / iMessage"), else private chats at large. */
export function privateChatsTitle(connections: readonly Pick<ConnectionView, "connector">[]): string {
  const names = PRIVATE_CHATS.filter((id) => connections.some((c) => c.connector.toLowerCase() === id)).map((id) =>
    id === "imessage" ? "iMessage" : id === "sms" ? "SMS" : appName(id),
  );
  return names.length > 0 ? names.join(" / ") : "Private chats";
}

/** The privacy wall's tag beside the lock: Local only while it is on. */
export function localOnlyTag(value: boolean | null): string {
  if (value === null) return "Not on this server";
  return value ? "Local only" : "Hosted models may read";
}

/** The apps whose name or an account matches what you typed (every word, any order). */
export function matchApps(sections: readonly AppsSection[], query: string): AppsSection[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return [...sections];
  return sections.filter((s) => {
    const text = [s.title, ...s.connections.flatMap((c) => [c.label, c.account ?? ""])].join(" ").toLowerCase();
    return words.every((w) => text.includes(w));
  });
}
