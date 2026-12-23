import type { CatalogEntry, CatalogPage, ConnectionKind, ConnectionView } from "@/api";
import { appId, appName, isKnownApp } from "./knownApps";
import { appLine, connectionStatus } from "./model";

/** Browse's categories in the server's order, with its names for them. */
const CATEGORIES: readonly (readonly [id: string, label: string])[] = [
  ["mail_calendar", "Mail and calendar"],
  ["messaging", "Messaging"],
  ["code_dev", "Code and development"],
  ["docs_storage", "Docs and storage"],
  ["analytics_ops", "Analytics and operations"],
  ["ai_models", "AI models"],
  ["devices", "Devices"],
  ["mcp", "MCP servers"],
];
const OTHER = "other";

/** An app's line in Browse, short enough for one line of a phone, by the id the server's catalog gives it. */
const TAGLINES: Readonly<Record<string, string>> = {
  gmail: "Reads and searches your inbox",
  "google-calendar": "Your meetings and free time",
  outlook: "Microsoft 365 mail and calendar",
  imap: "iCloud, Fastmail or any mailbox",
  slack: "Channels, threads and mentions",
  whatsapp: "Your assistant's own number",
  github: "Issues, pull requests and reviews",
  linear: "Issues, cycles and projects",
  figma: "Designs, components and styles",
  supabase: "Tables, logs and edge functions",
  vercel: "Deployments and build logs",
  "google-drive": "Docs, Sheets and files",
  notion: "Your notes and wikis",
  posthog: "Trends, funnels and feature flags",
  stripe: "Payments, invoices and customers",
  sentry: "Errors, issues and releases",
  cloudflare: "Workers, KV, R2 and D1",
  claude: "Writes code and long documents",
  codex: "Fixes code with your ChatGPT plan",
  acp: "Big coding jobs, with Gemini",
  "openai-compatible": "Any model, with your own key",
  "hugging-face": "Models, datasets and Spaces",
  chrome: "Browses with your Chrome profiles",
  hands: "Works in the apps on your Mac",
  mcp: "Any MCP server, by its address",
};

const entry = (id: string, category: string, kind: ConnectionKind, tags: string): CatalogEntry => ({
  id,
  title: appName(id),
  description: TAGLINES[id] ?? "",
  kind,
  category,
  tags: tags.split(" "),
  authModes: [],
  capabilities: [],
  actionGroups: [],
  source: "builtin",
  starterPrompts: [],
  connected: false,
  connectionIds: [],
});

/** The catalog the app carries, the same apps as the server's: what Browse shows offline or with an older server. */
export const CARRIED_CATALOG: CatalogPage = (() => {
  const entries = [
    entry("gmail", "mail_calendar", "app", "email mail inbox google"),
    entry("google-calendar", "mail_calendar", "app", "calendar meetings events schedule google"),
    entry("outlook", "mail_calendar", "app", "email mail calendar microsoft office"),
    entry("imap", "mail_calendar", "app", "email mail inbox icloud fastmail"),
    entry("slack", "messaging", "app", "chat messages channels team"),
    entry("whatsapp", "messaging", "app", "chat messages phone groups"),
    entry("github", "code_dev", "app", "code repositories issues reviews"),
    entry("linear", "code_dev", "mcp", "issues tickets projects roadmap sprint"),
    entry("figma", "code_dev", "mcp", "design mockups prototypes ui"),
    entry("supabase", "code_dev", "mcp", "database postgres sql backend"),
    entry("vercel", "code_dev", "mcp", "deployments hosting builds frontend"),
    entry("google-drive", "docs_storage", "app", "files documents folders google storage"),
    entry("notion", "docs_storage", "mcp", "docs wiki notes pages"),
    entry("posthog", "analytics_ops", "mcp", "analytics metrics funnels product"),
    entry("stripe", "analytics_ops", "mcp", "payments revenue billing invoices"),
    entry("sentry", "analytics_ops", "mcp", "errors crashes monitoring alerts"),
    entry("cloudflare", "analytics_ops", "mcp", "workers dns edge hosting"),
    entry("claude", "ai_models", "ai", "ai model coding anthropic agent"),
    entry("codex", "ai_models", "ai", "ai model coding openai chatgpt agent"),
    entry("acp", "ai_models", "ai", "ai model gemini google agent"),
    entry("openai-compatible", "ai_models", "ai", "ai model api local self-hosted"),
    entry("hugging-face", "ai_models", "mcp", "models datasets ml research"),
    entry("chrome", "devices", "device", "browser web pages"),
    entry("hands", "devices", "device", "mac computer apps screen reminders"),
    entry("mcp", "mcp", "mcp", "tools server custom integration"),
  ];
  const count = (id: string) => entries.filter((e) => e.category === id).length;
  return { space: 1, entries, categories: CATEGORIES.map(([id, label]) => ({ id, label, count: count(id) })) };
})();

/** Added, waiting on you to finish it, there to add, or not known yet (your accounts haven't been read). */
export type BrowseState = "added" | "waits" | "available" | "unknown";

/** One app in Browse. */
export interface BrowseApp {
  id: string;
  name: string;
  line: string;
  kind: ConnectionKind;
  state: BrowseState;
  /** Lowercase words it is found by. */
  words: readonly string[];
}

export interface BrowseSection {
  key: string;
  title: string;
  apps: BrowseApp[];
}

/** The catalog entry an account belongs to: by the server's word, by its app, or by an MCP server's own name. */
function entryOf(c: ConnectionView, entries: readonly CatalogEntry[]): CatalogEntry | undefined {
  const named = entries.find((e) => e.connectionIds.includes(c.id));
  if (named) return named;
  if (c.kind !== "mcp" && c.connector !== "mcp") return entries.find((e) => appId(e.id) === appId(c.connector));
  const server = c.id.replace(/^mcp:/, "").toLowerCase();
  return (
    entries.find((e) => e.kind === "mcp" && e.id !== "mcp" && (server === e.id || server.startsWith(`${e.id}-`))) ??
    entries.find((e) => e.id === "mcp")
  );
}

/** The app an account shows as: an MCP server named after an app we know ("mcp:linear") wears that app's logo. */
export function connectionApp(c: Pick<ConnectionView, "id" | "connector">): string {
  if (appId(c.connector) !== "mcp") return c.connector;
  const server = c.id.replace(/^mcp:/, "");
  return isKnownApp(server) ? server : c.connector;
}

const CATEGORY_OF_KIND: Readonly<Record<ConnectionKind, string>> = { app: OTHER, mcp: "mcp", ai: "ai_models", device: "devices" };

const wordsOf = (...texts: (string | null | undefined)[]) =>
  texts
    .filter(Boolean)
    .join(" ")
    .toLowerCase()
    .split(/[^\p{L}\p{N}]+/u)
    .filter(Boolean);

/**
 * Everything Browse lists, by category: the server's catalog (or the one the app carries), each app marked by the accounts
 * you have of it, and any app of yours the catalog doesn't list, so nothing you added is missing. `connections` is
 * undefined until your accounts are read.
 */
export function browseSections(
  catalog: CatalogPage | null | undefined,
  connections: readonly ConnectionView[] | undefined,
): BrowseSection[] {
  const { entries, categories } = catalog && catalog.entries.length > 0 ? catalog : CARRIED_CATALOG;
  const accounts = new Map<string, ConnectionView[]>();
  const extra = new Map<string, ConnectionView[]>();
  for (const c of connections ?? []) {
    const found = entryOf(c, entries);
    const [map, key] = found ? [accounts, found.id] : [extra, appId(c.connector)];
    map.set(key, [...(map.get(key) ?? []), c]);
  }

  const labels = new Map([...CATEGORIES, ...categories.map((c) => [c.id, c.label] as const)]);
  const sections = new Map<string, BrowseSection>([...labels].map(([id, title]) => [id, { key: id, title, apps: [] }]));
  sections.set(OTHER, { key: OTHER, title: "Other apps", apps: [] });
  const put = (category: string, app: BrowseApp) => (sections.get(category) ?? sections.get(OTHER)!).apps.push(app);

  for (const e of entries) {
    const mine = accounts.get(e.id) ?? [];
    const waits = mine.some((c) => connectionStatus(c).waits);
    const name = isKnownApp(e.id) ? appName(e.id) : e.title;
    put(e.category, {
      id: e.id,
      name,
      line: waits ? appLine(mine) : (TAGLINES[e.id] ?? e.description),
      kind: e.kind,
      state: waits ? "waits" : mine.length > 0 || e.connected ? "added" : connections === undefined ? "unknown" : "available",
      words: wordsOf(
        name,
        e.title,
        e.id,
        e.description,
        labels.get(e.category),
        ...(e.tags ?? []),
        ...mine.flatMap((c) => [c.label, c.account]),
      ),
    });
  }
  for (const [id, mine] of extra) {
    const kind = mine[0]!.kind;
    const category = CATEGORY_OF_KIND[kind] ?? OTHER;
    put(category, {
      id,
      name: appName(id),
      line: appLine(mine),
      kind,
      state: mine.some((c) => connectionStatus(c).waits) ? "waits" : "added",
      words: wordsOf(appName(id), id, labels.get(category), ...mine.flatMap((c) => [c.label, c.account])),
    });
  }
  return [...sections.values()].filter((s) => s.apps.length > 0);
}

/** How many apps the sections hold. */
export const appCount = (sections: readonly BrowseSection[]) => sections.reduce((n, s) => n + s.apps.length, 0);

/** The apps every word you typed finds, at the start of a word of theirs ("cal" finds Google Calendar). */
export function searchBrowse(sections: readonly BrowseSection[], query: string): BrowseSection[] {
  const typed = wordsOf(query);
  if (typed.length === 0) return [...sections];
  return sections
    .map((s) => ({ ...s, apps: s.apps.filter((a) => typed.every((t) => a.words.some((w) => w.startsWith(t)))) }))
    .filter((s) => s.apps.length > 0);
}
