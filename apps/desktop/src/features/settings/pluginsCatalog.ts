import type { SwitchPage } from "@/api/types.ts";
import type { BadgeTone, IconName } from "@/design-system/index.ts";
import type { ConnectionHubItem, ConnectionId } from "./connectionsCatalog.ts";

export const CANONICAL_BUILTIN_IDS = ["whatsapp", "gmail", "slack", "calendar", "chrome", "mac", "runners"] as const;
export type CanonicalBuiltinId = (typeof CANONICAL_BUILTIN_IDS)[number];

export const CANONICAL_MCP_IDS = [
  "github",
  "linear",
  "notion",
  "filesystem",
  "postgres",
  "brave-search",
  "bunyan-memory",
  "custom-mcp",
] as const;
export type CanonicalMcpPluginId = (typeof CANONICAL_MCP_IDS)[number];

export type CanonicalPluginId = CanonicalBuiltinId | CanonicalMcpPluginId;
export type PluginCategoryFilter = "all" | "builtin" | "mcp";

export interface McpEnvRequirement {
  name: string;
  label: string;
  placeholder: string;
  secret: boolean;
  optional?: boolean;
}

export interface CustomMcpConfigInput {
  serverKey?: string;
  transport?: "stdio" | "http";
  command?: string;
  args?: string;
  url?: string;
  envVarName?: string;
  directoryPath?: string;
}

export interface McpPluginCatalogEntry {
  id: CanonicalMcpPluginId;
  category: "mcp";
  name: string;
  icon: IconName;
  unlocks: string;
  transport: "stdio" | "http";
  packageOrEndpoint: string;
  keywords: readonly string[];
  matchNames: readonly string[];
  envChecklist: readonly McpEnvRequirement[];
  defaultServerKey: string;
  buildConfigSnippet: (opts?: CustomMcpConfigInput) => Record<string, unknown>;
  buildSetupPrompt: (opts?: CustomMcpConfigInput) => string;
}

export type SwitchMcpServer = SwitchPage["mcp"][number];

export interface McpPluginLiveState {
  status: "connected" | "needs_attention" | "disabled" | "available";
  statusLabel: "Connected" | "Needs attention" | "Disabled" | "Installable";
  badgeTone: BadgeTone;
  server: SwitchMcpServer | null;
}

function cleanKey(raw: string | undefined, fallback: string): string {
  const cleaned = (raw ?? "")
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return cleaned || fallback;
}

function splitArgs(raw: string | undefined, fallback: string[]): string[] {
  const trimmed = (raw ?? "").trim();
  if (!trimmed) return fallback;
  return trimmed.split(/\s+/).filter(Boolean);
}

function cleanEnvName(raw: string | undefined): string {
  return (raw ?? "")
    .trim()
    .toUpperCase()
    .replace(/[^A-Z0-9_]+/g, "_");
}

function buildStdioSnippet(key: string, command: string, args: readonly string[], envNames: readonly string[]): Record<string, unknown> {
  const env = envNames.length > 0 ? Object.fromEntries(envNames.map((name) => [name, `\${${name}}`])) : undefined;
  return {
    mcpServers: {
      [key]: {
        type: "stdio",
        command,
        args: [...args],
        ...(env ? { env } : {}),
      },
    },
  };
}

function buildHttpSnippet(key: string, url: string, authEnvName?: string): Record<string, unknown> {
  const cleanAuth = cleanEnvName(authEnvName);
  return {
    mcpServers: {
      [key]: {
        type: "http",
        url: url.trim() || "https://mcp.example.com/mcp",
        ...(cleanAuth ? { headers: { Authorization: `Bearer \${${cleanAuth}}` } } : {}),
      },
    },
  };
}

function buildGuidedMcpPrompt(
  pluginName: string,
  serverKey: string,
  snippet: Record<string, unknown>,
  envNames: readonly string[],
): string {
  const jsonText = JSON.stringify(snippet, null, 2);
  const secretClause =
    envNames.length > 0
      ? ` Also create a one-time secret_link for ${envNames.join(", ")} so I can store the required secret(s) privately without pasting them in chat.`
      : "";
  return `Please add the ${pluginName} MCP server ("${serverKey}") to my Home MCP config using this mcpServers entry (never paste secrets in chat):${secretClause}\n\n\`\`\`json\n${jsonText}\n\`\`\``;
}

export const MCP_PLUGIN_CATALOG: readonly McpPluginCatalogEntry[] = [
  {
    id: "github",
    category: "mcp",
    name: "GitHub",
    icon: "git-branch",
    unlocks: "Inspect repositories, issues, pull requests, diffs, and CI checks directly from your assistant.",
    transport: "stdio",
    packageOrEndpoint: "@modelcontextprotocol/server-github",
    keywords: ["github", "git", "repos", "pull requests", "issues", "code", "mcp"],
    matchNames: ["github", "github-mcp", "server-github"],
    envChecklist: [
      {
        name: "GITHUB_PERSONAL_ACCESS_TOKEN",
        label: "GitHub Personal Access Token",
        placeholder: "<your-github-token>",
        secret: true,
      },
    ],
    defaultServerKey: "github",
    buildConfigSnippet: () =>
      buildStdioSnippet("github", "npx", ["-y", "@modelcontextprotocol/server-github"], ["GITHUB_PERSONAL_ACCESS_TOKEN"]),
    buildSetupPrompt: () =>
      buildGuidedMcpPrompt(
        "GitHub",
        "github",
        buildStdioSnippet("github", "npx", ["-y", "@modelcontextprotocol/server-github"], ["GITHUB_PERSONAL_ACCESS_TOKEN"]),
        ["GITHUB_PERSONAL_ACCESS_TOKEN"],
      ),
  },
  {
    id: "linear",
    category: "mcp",
    name: "Linear",
    icon: "folder-kanban",
    unlocks: "Search issues, update sprint statuses, read project roadmaps, and triage tickets in Linear.",
    transport: "http",
    packageOrEndpoint: "https://mcp.linear.app/mcp",
    keywords: ["linear", "issues", "tickets", "sprint", "roadmap", "mcp"],
    matchNames: ["linear", "linear-mcp"],
    envChecklist: [
      {
        name: "LINEAR_API_KEY",
        label: "Linear API key (if not using OAuth)",
        placeholder: "<your-linear-api-key>",
        secret: true,
        optional: true,
      },
    ],
    defaultServerKey: "linear",
    buildConfigSnippet: (opts) => buildHttpSnippet("linear", opts?.url ?? "https://mcp.linear.app/mcp", opts?.envVarName),
    buildSetupPrompt: (opts) =>
      buildGuidedMcpPrompt(
        "Linear",
        "linear",
        buildHttpSnippet("linear", opts?.url ?? "https://mcp.linear.app/mcp", opts?.envVarName),
        opts?.envVarName ? [cleanEnvName(opts.envVarName)] : ["LINEAR_API_KEY"],
      ),
  },
  {
    id: "notion",
    category: "mcp",
    name: "Notion",
    icon: "file-text",
    unlocks: "Read and search Notion docs, wikis, meeting notes, and databases across your workspace.",
    transport: "stdio",
    packageOrEndpoint: "@notionhq/notion-mcp-server",
    keywords: ["notion", "docs", "wiki", "notes", "database", "mcp"],
    matchNames: ["notion", "notion-mcp"],
    envChecklist: [
      {
        name: "NOTION_TOKEN",
        label: "Notion internal integration token",
        placeholder: "<your-notion-token>",
        secret: true,
      },
    ],
    defaultServerKey: "notion",
    buildConfigSnippet: () => buildStdioSnippet("notion", "npx", ["-y", "@notionhq/notion-mcp-server"], ["NOTION_TOKEN"]),
    buildSetupPrompt: () =>
      buildGuidedMcpPrompt(
        "Notion",
        "notion",
        buildStdioSnippet("notion", "npx", ["-y", "@notionhq/notion-mcp-server"], ["NOTION_TOKEN"]),
        ["NOTION_TOKEN"],
      ),
  },
  {
    id: "filesystem",
    category: "mcp",
    name: "Filesystem",
    icon: "folder-open",
    unlocks: "Grant scoped read/write access to specific local folders on your Home or Runner.",
    transport: "stdio",
    packageOrEndpoint: "@modelcontextprotocol/server-filesystem",
    keywords: ["filesystem", "files", "folders", "local", "directory", "disk", "mcp"],
    matchNames: ["filesystem", "fs", "server-filesystem"],
    envChecklist: [],
    defaultServerKey: "filesystem",
    buildConfigSnippet: (opts) => {
      const dir = opts?.directoryPath?.trim() || "/path/to/workspace";
      return buildStdioSnippet("filesystem", "npx", ["-y", "@modelcontextprotocol/server-filesystem", dir], []);
    },
    buildSetupPrompt: (opts) => {
      const dir = opts?.directoryPath?.trim() || "/path/to/workspace";
      return buildGuidedMcpPrompt(
        "Filesystem",
        "filesystem",
        buildStdioSnippet("filesystem", "npx", ["-y", "@modelcontextprotocol/server-filesystem", dir], []),
        [],
      );
    },
  },
  {
    id: "postgres",
    category: "mcp",
    name: "PostgreSQL",
    icon: "server",
    unlocks: "Inspect schemas and run read-only SQL queries against a configured PostgreSQL database.",
    transport: "stdio",
    packageOrEndpoint: "@modelcontextprotocol/server-postgres",
    keywords: ["postgres", "postgresql", "sql", "database", "db", "schema", "mcp"],
    matchNames: ["postgres", "postgresql", "server-postgres"],
    envChecklist: [
      {
        name: "POSTGRES_URL",
        label: "PostgreSQL connection string (read-only recommended)",
        placeholder: "postgresql://localhost:5432/example_db",
        secret: true,
      },
    ],
    defaultServerKey: "postgres",
    buildConfigSnippet: () =>
      buildStdioSnippet("postgres", "npx", ["-y", "@modelcontextprotocol/server-postgres", "${POSTGRES_URL}"], ["POSTGRES_URL"]),
    buildSetupPrompt: () =>
      buildGuidedMcpPrompt(
        "PostgreSQL",
        "postgres",
        buildStdioSnippet("postgres", "npx", ["-y", "@modelcontextprotocol/server-postgres", "${POSTGRES_URL}"], ["POSTGRES_URL"]),
        ["POSTGRES_URL"],
      ),
  },
  {
    id: "brave-search",
    category: "mcp",
    name: "Brave Search",
    icon: "search",
    unlocks: "Perform fast web and news searches via Brave Search API from any channel or thread.",
    transport: "stdio",
    packageOrEndpoint: "@modelcontextprotocol/server-brave-search",
    keywords: ["brave", "search", "web", "internet", "mcp"],
    matchNames: ["brave-search", "brave"],
    envChecklist: [
      {
        name: "BRAVE_API_KEY",
        label: "Brave Search API key",
        placeholder: "<your-brave-api-key>",
        secret: true,
      },
    ],
    defaultServerKey: "brave-search",
    buildConfigSnippet: () =>
      buildStdioSnippet("brave-search", "npx", ["-y", "@modelcontextprotocol/server-brave-search"], ["BRAVE_API_KEY"]),
    buildSetupPrompt: () =>
      buildGuidedMcpPrompt(
        "Brave Search",
        "brave-search",
        buildStdioSnippet("brave-search", "npx", ["-y", "@modelcontextprotocol/server-brave-search"], ["BRAVE_API_KEY"]),
        ["BRAVE_API_KEY"],
      ),
  },
  {
    id: "bunyan-memory",
    category: "mcp",
    name: "Bunyan Memory",
    icon: "layers",
    unlocks: "Connect structured long-term project memory and semantic knowledge graphs via MCP.",
    transport: "http",
    packageOrEndpoint: "http://127.0.0.1:8080/mcp",
    keywords: ["bunyan", "memory", "knowledge", "graph", "semantic", "mcp"],
    matchNames: ["bunyan-memory", "bunyan"],
    envChecklist: [
      {
        name: "BUNYAN_MEMORY_TOKEN",
        label: "Optional bearer token for remote Bunyan Memory",
        placeholder: "<optional-bearer-token>",
        secret: true,
        optional: true,
      },
    ],
    defaultServerKey: "bunyan-memory",
    buildConfigSnippet: (opts) => buildHttpSnippet("bunyan-memory", opts?.url ?? "http://127.0.0.1:8080/mcp", opts?.envVarName),
    buildSetupPrompt: (opts) =>
      buildGuidedMcpPrompt(
        "Bunyan Memory",
        "bunyan-memory",
        buildHttpSnippet("bunyan-memory", opts?.url ?? "http://127.0.0.1:8080/mcp", opts?.envVarName),
        opts?.envVarName ? [cleanEnvName(opts.envVarName)] : [],
      ),
  },
  {
    id: "custom-mcp",
    category: "mcp",
    name: "Custom MCP Server",
    icon: "plug",
    unlocks: "Register any local stdio command or remote Streamable HTTP MCP server with custom env secrets.",
    transport: "stdio",
    packageOrEndpoint: "Custom stdio / HTTP MCP",
    keywords: ["custom", "mcp", "stdio", "http", "endpoint", "json", "server"],
    matchNames: [],
    envChecklist: [
      {
        name: "CUSTOM_MCP_TOKEN",
        label: "Optional API token or environment secret",
        placeholder: "<optional-secret-value>",
        secret: true,
        optional: true,
      },
    ],
    defaultServerKey: "custom-server",
    buildConfigSnippet: (opts) => {
      const serverKey = cleanKey(opts?.serverKey, "custom-server");
      const transport = opts?.transport ?? "stdio";
      const envName = cleanEnvName(opts?.envVarName);
      if (transport === "http") {
        return buildHttpSnippet(serverKey, opts?.url ?? "https://mcp.example.com/mcp", envName || undefined);
      }
      const command = opts?.command?.trim() || "npx";
      const args = splitArgs(opts?.args, ["-y", "@example/mcp-server"]);
      return buildStdioSnippet(serverKey, command, args, envName ? [envName] : []);
    },
    buildSetupPrompt: (opts) => {
      const serverKey = cleanKey(opts?.serverKey, "custom-server");
      const transport = opts?.transport ?? "stdio";
      const envName = cleanEnvName(opts?.envVarName);
      const snippet =
        transport === "http"
          ? buildHttpSnippet(serverKey, opts?.url ?? "https://mcp.example.com/mcp", envName || undefined)
          : buildStdioSnippet(
              serverKey,
              opts?.command?.trim() || "npx",
              splitArgs(opts?.args, ["-y", "@example/mcp-server"]),
              envName ? [envName] : [],
            );
      return buildGuidedMcpPrompt("Custom MCP", serverKey, snippet, envName ? [envName] : []);
    },
  },
];

export const BUILTIN_SEARCH_KEYWORDS: Record<ConnectionId, readonly string[]> = {
  whatsapp: ["whatsapp", "wa", "qr", "phone", "messaging", "dm", "groups", "built-in"],
  gmail: ["gmail", "google", "email", "mail", "inbox", "oauth", "messaging", "built-in"],
  slack: ["slack", "workspace", "socket", "dm", "channels", "messaging", "built-in"],
  calendar: ["calendar", "reminders", "events", "schedule", "meetings", "macos", "built-in"],
  chrome: ["chrome", "browser", "extension", "tabs", "web", "profile", "built-in"],
  mac: ["mac", "hands", "macos", "helper", "desktop", "lock", "apps", "built-in"],
  runners: ["runner", "runners", "worker", "machines", "ssh", "pair", "sessions", "built-in"],
  mcp: ["mcp", "tools", "servers", "skills", "switches", "reconnect", "built-in"],
};

const CANONICAL_BUILTIN_SET = new Set<string>(CANONICAL_BUILTIN_IDS);
const CANONICAL_MCP_SET = new Set<string>(CANONICAL_MCP_IDS);

/** Normalizes a raw plugin identifier from a deep link or query parameter. */
export function normalizePluginId(raw?: string | null): string | null {
  if (!raw) return null;
  const cleaned = raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_-]/g, "");
  return cleaned || null;
}

export function isCanonicalBuiltinId(id: string): id is CanonicalBuiltinId {
  return CANONICAL_BUILTIN_SET.has(id);
}

export function isCanonicalMcpPluginId(id: string): id is CanonicalMcpPluginId {
  return CANONICAL_MCP_SET.has(id);
}

export function findMcpCatalogEntry(id: string): McpPluginCatalogEntry | undefined {
  const normalized = normalizePluginId(id);
  if (!normalized) return undefined;
  return MCP_PLUGIN_CATALOG.find((entry) => entry.id === normalized);
}

/** Resolves live status for a curated MCP plugin from `GET /api/switches`. */
export function resolveMcpPluginLiveState(entry: McpPluginCatalogEntry, switches: SwitchPage | null | undefined): McpPluginLiveState {
  const servers = switches?.mcp ?? [];
  const matched =
    entry.matchNames.length === 0
      ? null
      : (servers.find((srv) => {
          const name = srv.name.trim().toLowerCase();
          return entry.matchNames.some((candidate) => name === candidate || name.includes(candidate));
        }) ?? null);

  if (!matched) {
    return { status: "available", statusLabel: "Installable", badgeTone: "info", server: null };
  }
  if (matched.state === "failed" || matched.state === "needs-auth") {
    return { status: "needs_attention", statusLabel: "Needs attention", badgeTone: "warn", server: matched };
  }
  if (matched.state === "connected" && matched.on) {
    return { status: "connected", statusLabel: "Connected", badgeTone: "success", server: matched };
  }
  return { status: "disabled", statusLabel: "Disabled", badgeTone: "neutral", server: matched };
}

/** Tokenized case-insensitive search matcher across arbitrary descriptive fields. */
export function matchesSearchQuery(query: string, fields: readonly (string | undefined | null)[]): boolean {
  const tokens = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (tokens.length === 0) return true;
  const haystack = fields
    .filter((f): f is string => typeof f === "string" && f.length > 0)
    .join(" ")
    .toLowerCase();
  return tokens.every((token) => haystack.includes(token));
}

export function filterConnectionsByQuery(items: readonly ConnectionHubItem[], query: string): ConnectionHubItem[] {
  if (!query.trim()) return [...items];
  return items.filter((item) =>
    matchesSearchQuery(query, [item.id, item.name, item.unlocks, item.detail, ...BUILTIN_SEARCH_KEYWORDS[item.id]]),
  );
}

export function filterMcpPluginsByQuery(entries: readonly McpPluginCatalogEntry[], query: string): McpPluginCatalogEntry[] {
  if (!query.trim()) return [...entries];
  return entries.filter((entry) =>
    matchesSearchQuery(query, [entry.id, entry.name, entry.unlocks, entry.packageOrEndpoint, entry.transport, ...entry.keywords]),
  );
}
