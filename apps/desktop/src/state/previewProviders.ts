import { ROOM_ICON_PALETTE } from "@/design-system/theme/brandColors.ts";
import type {
  AcpRegistryAgent,
  AcpRegistryPage,
  FailoverEventView,
  FailoverHistoryPage,
  FailoverHistoryQuery,
  ModeChoice,
  PickerInstance,
  PickerModel,
  PickerPage,
  PoolView,
  PoolWrite,
  PoolsPage,
  ProviderCreate,
  ProviderDescriptor,
  ProviderField,
  ProviderInstance,
  ProviderPreferences,
  ProvidersPage,
  ProviderWrite,
  RegistryInstallRequest,
  RegistryUpdateRequest,
} from "@/api/types.ts";

// Preview Mode's providers and model picker. Loaded on demand, so none of it is in the entry chunk.

const hue = (n: number): string => ROOM_ICON_PALETTE[n]?.deep ?? "";
const MODES = ["supervised", "auto-edits", "auto", "full"];
const LEVELS = ["Low", "Medium", "High", "Extra high", "Max"];
const lower = (s: string) => s.toLowerCase().replace(/\W+/g, "-");

const fld = (key: string, title: string, control: ProviderField["control"], extra?: Partial<ProviderField>): ProviderField => ({
  key,
  title,
  help: "",
  control,
  scope: "device",
  required: false,
  ...extra,
});

const drv = (
  driver: ProviderDescriptor["driver"],
  label: string,
  description: string,
  fields: ProviderField[],
  extra?: Partial<ProviderDescriptor>,
): ProviderDescriptor => ({ driver, label, description, featured: true, multiInstance: true, env: true, modes: MODES, fields, ...extra });

const CMD = fld("command", "Binary path", "path");
const ARGS = fld("args", "Launch arguments", "args");
const MODELS = fld("models", "Models", "list", { scope: "shared" });
const BASE = [CMD, ARGS, MODELS];

const DESCRIPTORS: ProviderDescriptor[] = [
  drv("claude", "Claude Code", "Claude Code.", [
    CMD,
    fld("configDir", "CLAUDE_CONFIG_DIR path", "path"),
    fld("email", "Login email", "text"),
    ARGS,
  ]),
  drv("codex", "Codex", "Codex.", BASE),
  drv("opencode", "OpenCode", "OpenCode.", BASE, { featured: false }),
  drv(
    "acp",
    "ACP agent",
    "ACP command.",
    [fld("command", "Executable", "path", { required: true }), fld("args", "Arguments", "args"), MODELS],
    { modelPrefixes: ["gemini-"] },
  ),
  drv("http", "API key", "API key or Bedrock.", [
    fld("endpoint", "Endpoint", "select", {
      required: true,
      options: [
        { value: "api", label: "API key" },
        { value: "bedrock", label: "AWS Bedrock" },
      ],
    }),
    fld("apiKey", "API key", "secret", { required: true, help: "Stored on the device only, never sent back." }),
    fld("baseUrl", "Base URL", "text", { visibleWhen: { key: "endpoint", anyOf: ["api"] } }),
    fld("region", "AWS region", "text", { required: true, visibleWhen: { key: "endpoint", anyOf: ["bedrock"] } }),
  ]),
];

/** Preview Mode: a mix of providers on two devices and the server. */
export function previewProvidersPage(now = Date.now()): ProvidersPage {
  const health = {
    installed: true,
    version: "2.1.341",
    auth: "authenticated",
    authDetail: "max",
    checkedAt: new Date(now - 120_000).toISOString(),
  };
  const thinking = ["low", "medium", "high"].map((value) => ({ value, label: value[0]!.toUpperCase() + value.slice(1) }));
  const acpModels: PickerModel[] = [
    {
      id: "gemini-4-neon",
      name: "Gemini 4 Neon",
      shortName: "4 Neon",
      isDefault: true,
      options: [{ kind: "select", id: "effort", label: "Thinking level", role: "reasoning", choices: thinking, default: "medium" }],
    },
    { id: "gemini-4-carbon", name: "Gemini 4 Carbon", shortName: "4 Carbon", isDefault: false },
  ];
  const familyFor = (driver: string, id: string) =>
    driver === "acp" ? `acp:${id}` : driver === "codex" ? "codex:~/.codex" : driver === "opencode" ? "opencode:local" : "claude";
  const at = (device: string, id: string, label: string, initials: string, more: Partial<ProviderInstance> = {}): ProviderInstance => {
    const driver = more.driver ?? "claude";
    const isAcp = driver === "acp";
    const isClaudeOrHttp = driver === "claude" || driver === "http";
    const models = more.models ?? (isAcp ? acpModels : isClaudeOrHttp ? claudeModels() : []);
    const available = more.available ?? (more.health?.auth !== "unauthenticated" && models.length > 0);
    return {
      id,
      driver,
      continuationFamily: more.continuationFamily ?? familyFor(driver, id),
      device,
      label,
      initials,
      enabled: true,
      order: 1,
      health,
      source: "runner",
      config: { configDir: `~/.claude-${id}` },
      models,
      available,
      modeChoices: more.modeChoices ?? (isAcp ? modes(2, ["supervised", "auto-edits", "full"]) : modes(2)),
      ...more,
    };
  };
  return {
    descriptors: DESCRIPTORS,
    instances: [
      at("server", "backup", "Server Claude", "SC", { source: "server", config: {}, used5h: 12, used7d: 28 }),
      at("Home (PC)", "primary", "Personal Claude", "PC", { accent: hue(5), used5h: 34, used7d: 48 }),
      at("Home (PC)", "team-max", "Team Max", "TM", {
        accent: hue(1),
        order: 2,
        groups: ["client"],
        groupsOnly: true,
        used5h: 96,
        used7d: 71,
        limitedUntil: new Date(now + 1_800_000).toISOString(),
        limitedWhy: "5h limit reached",
      }),
      at("Home (PC)", "team-max-4", "Team Max 4", "TM", { accent: hue(7), order: 3, groups: ["client"], optIn: true, enabled: false }),
      at("Home (PC)", "acp", "Gemini (agy)", "GA", {
        driver: "acp",
        accent: hue(4),
        order: null,
        health: { ...health, version: "agy 1.5.22", authDetail: "oauth-personal" },
        config: { command: "agy", args: ["acp", "--sandbox"], models: ["gemini-4-carbon"] },
        env: [
          { name: "GEMINI_API_KEY", sensitive: true, secret: { set: true, hint: "AIza••••" } },
          { name: "AGY_LOG", sensitive: false, value: "warn" },
        ],
      }),
      at("MacBook", "laptop", "Laptop Claude", "LC", {
        available: false,
        why: "Not signed in on MacBook",
        health: { ...health, auth: "unauthenticated", authDetail: "Run claude auth login", error: "claude auth status: not logged in" },
      }),
      at("MacBook", "bedrock", "Bedrock", "BR", {
        driver: "http",
        accent: hue(2),
        health: { installed: true, auth: "authenticated", authDetail: "us-east-1" },
        config: { endpoint: "bedrock", region: "us-east-1" },
        secrets: { apiKey: { set: true, hint: "sk-a••••" } },
      }),
      regInstance("Home (PC)", "autohand", "0.9.13", true, { accent: hue(6) }),
      at("Home (PC)", "codex-main", "Codex Primary", "CX", {
        driver: "codex",
        accent: hue(0),
        used5h: 22,
        used7d: 41,
        health: {
          installed: true,
          version: "0.14.0",
          auth: "authenticated",
          authDetail: "plus",
          checkedAt: new Date(now - 90_000).toISOString(),
        },
        config: { codexHome: "~/.codex", shadowHome: "~/.codex-primary" },
      }),
      at("Home (PC)", "codex-reserve", "Codex Reserve", "CR", {
        driver: "codex",
        accent: hue(3),
        order: 2,
        optIn: true,
        used5h: 5,
        used7d: 14,
        health: {
          installed: true,
          version: "0.14.0",
          auth: "authenticated",
          authDetail: "plus",
          checkedAt: new Date(now - 90_000).toISOString(),
        },
        config: { codexHome: "~/.codex", shadowHome: "~/.codex-reserve" },
      }),
    ],
    unreachable: ["Build box"],
    ceiling: "auto",
  };
}

const reg = (id: string, name: string, version: string, extra?: Partial<AcpRegistryAgent>): AcpRegistryAgent => ({
  id,
  name,
  version,
  description: name,
  distribution: "binary",
  integrity: "sha256",
  sha256: extra?.integrity ? null : "a".repeat(64),
  artifact: `${id}${extra?.distribution ? `@${version}` : ".tgz"}`,
  icon: extra?.integrity ? null : `https://cdn.agentclientprotocol.com/${id}.svg`,
  ...extra,
});

const PREVIEW_REGISTRY: AcpRegistryAgent[] = [
  reg("amp-acp", "Amp", "0.13.0", {
    authors: ["Sourcegraph"],
    license: "Apache-2.0",
    website: "https://ampcode.com",
    envNames: ["AMP_API_KEY"],
  }),
  reg("autohand", "Autohand", "0.9.14"),
  reg("demo-unverified", "Demo Unverified", "0.2.0", { integrity: "unverified" }),
  reg("auggie", "Auggie", "0.4.1", { distribution: "npx", integrity: "package" }),
];

export function previewRegistryPage(q?: string): AcpRegistryPage {
  const s = q?.trim().toLowerCase();
  const agents = s ? PREVIEW_REGISTRY.filter((a) => (a.id + a.name).toLowerCase().includes(s)) : PREVIEW_REGISTRY;
  return { agents, total: agents.length };
}

function regInstance(
  device: string,
  agentId: string,
  version: string,
  updateAvailable: boolean,
  more?: Partial<ProviderInstance>,
  sandbox = "auto",
): ProviderInstance {
  const a = PREVIEW_REGISTRY.find((x) => x.id === agentId);
  const label = more?.label || a?.name || agentId;
  return {
    id: agentId,
    driver: "acp",
    continuationFamily: `acp:${agentId}`,
    device,
    enabled: true,
    health: { installed: true, version, auth: "authenticated" },
    source: "runner",
    config: {},
    ...more,
    label,
    initials: initialsOf(label),
    registry: {
      agentId,
      installedVersion: version,
      latestVersion: a?.version ?? version,
      updateAvailable,
      distribution: a?.distribution ?? "binary",
      sha256: a?.sha256 ?? null,
      icon: a?.icon ?? null,
      sandbox,
    },
  };
}

export function previewInstallRegistry(device: string, r: RegistryInstallRequest): ProviderInstance {
  return regInstance(
    device,
    r.agentId,
    r.version,
    false,
    { id: r.id || r.agentId, accent: r.accent ?? undefined, label: r.label ?? undefined },
    r.sandbox ?? undefined,
  );
}

export function previewUpdateRegistry(i: ProviderInstance, r: RegistryUpdateRequest): ProviderInstance {
  const g = i.registry!;
  const ver = r.version ?? g.latestVersion ?? g.installedVersion;
  return {
    ...i,
    health: { ...i.health, version: ver },
    registry: { ...g, installedVersion: ver, updateAvailable: false, sandbox: r.sandbox ?? g.sandbox },
  };
}

const claudeModels = (): PickerModel[] =>
  ["Opus 5.5", "Sonnet 5.5", "Haiku 5.5"].map((short, i) => ({
    id: `claude-${lower(short)}`,
    name: `Claude ${short}`,
    shortName: short,
    isDefault: i === 1,
    options: [
      {
        kind: "select",
        id: "effort",
        label: "Effort",
        role: "reasoning",
        choices: LEVELS.map((label) => ({ value: label === "Extra high" ? "xhigh" : lower(label), label })),
        default: "high",
      },
    ],
  }));

const modes = (ceiling: number, offered = MODES): ModeChoice[] =>
  MODES.map((mode, i) => ({
    mode,
    label: ["Ask first", "Auto-accept edits", "Auto", "Full access"][i]!,
    allowed: i <= ceiling && offered.includes(mode),
    ...(i > ceiling
      ? { reason: "Above the owner's ceiling (Auto)." }
      : offered.includes(mode)
        ? {}
        : { reason: "This provider doesn't offer it." }),
  }));

/** Preview Mode: a room's model picker, with an ACP agent that reports thinking levels and a mode above the ceiling. */
export function previewPickerPage(): PickerPage {
  const claude = (id: string, device: string, label: string, initials: string, accent?: string, more?: Partial<PickerInstance>) => ({
    id,
    driver: "claude",
    device,
    label,
    initials,
    ...(accent ? { accent } : {}),
    auth: "authenticated",
    available: true,
    models: claudeModels(),
    modes: modes(2),
    ...more,
  });
  const thinking = ["low", "medium", "high"].map((value) => ({ value, label: value[0]!.toUpperCase() + value.slice(1) }));
  return {
    instances: [
      claude("primary", "Home (PC)", "Personal Claude", "PC", hue(5)),
      claude("team-max", "Home (PC)", "Team Max", "TM", hue(1)),
      {
        id: "acp",
        driver: "acp",
        device: "Home (PC)",
        label: "Gemini (agy)",
        initials: "GA",
        accent: hue(4),
        auth: "authenticated",
        available: true,
        models: [
          {
            id: "gemini-4-neon",
            name: "Gemini 4 Neon",
            shortName: "4 Neon",
            isDefault: true,
            options: [{ kind: "select", id: "effort", label: "Thinking level", role: "reasoning", choices: thinking, default: "medium" }],
          },
          { id: "gemini-4-carbon", name: "Gemini 4 Carbon", shortName: "4 Carbon", isDefault: false },
        ],
        modes: modes(2, ["supervised", "auto-edits", "full"]),
      },
      claude("backup", "server", "Server Claude", "SC"),
      claude("laptop", "MacBook", "Laptop Claude", "LC", undefined, {
        auth: "unauthenticated",
        available: false,
        why: "Not signed in on MacBook",
      }),
    ],
    pools: [
      {
        id: "claude-home",
        label: "Claude Home Pool",
        driver: "claude",
        continuationFamily: "claude",
        device: "Home (PC)",
        memberIds: ["primary", "team-max"],
        activeInstanceId: "primary",
      },
    ],
    favorites: [
      { instanceId: "primary", model: "claude-opus-5-5" },
      { instanceId: "acp", model: "gemini-4-neon" },
    ],
    modelOrder: {},
    hiddenModels: [],
    selection: { instanceId: "primary", model: "claude-sonnet-5-5", options: [{ id: "effort", value: "high" }], mode: "auto" },
    ceiling: "auto",
  };
}

/** Preview Mode: unified failover pools covering Claude transcript relinking and Codex shadow homes. */
export function previewPoolsPage(now = Date.now()): PoolsPage {
  const all = previewProvidersPage(now).instances;
  const mem = (d: string, id: string, order: number, more?: { groups?: string[]; groupsOnly?: boolean; optIn?: boolean }) => {
    const p = all.find((x) => x.device === d && x.id === id)!;
    return {
      instanceId: p.id,
      device: p.device,
      label: p.label,
      initials: p.initials,
      accent: p.accent,
      driver: p.driver,
      order,
      ...more,
      enabled: p.enabled,
      canWork: p.enabled && !p.limitedUntil && p.health.auth === "authenticated",
      limitedUntil: p.limitedUntil,
      limitedWhy: p.limitedWhy,
      used5h: p.used5h,
      used7d: p.used7d,
    };
  };
  const pool = (
    id: string,
    label: string,
    driver: PoolView["driver"],
    fam: string,
    dev: string,
    members: PoolView["members"],
    groups: string[] = [],
    cd = 3600,
  ): PoolView => ({
    id,
    label,
    continuationFamily: fam,
    driver,
    device: dev,
    groups,
    groupsOnly: false,
    enabled: true,
    defaultCooldownSecs: cd,
    relinkOnFailover: true,
    updatedAt: new Date(now - 300_000).toISOString(),
    members,
  });
  return {
    pools: [
      pool("claude-home", "Claude Home Pool", "claude", "claude", "Home (PC)", [
        mem("Home (PC)", "primary", 0),
        mem("Home (PC)", "team-max", 1, { groups: ["client"], groupsOnly: true }),
        mem("Home (PC)", "team-max-4", 2, { groups: ["client"], optIn: true }),
      ]),
      pool(
        "codex-shadow",
        "Codex Shadow Pool",
        "codex",
        "codex:~/.codex",
        "Home (PC)",
        [mem("Home (PC)", "codex-main", 0), mem("Home (PC)", "codex-reserve", 1, { optIn: true })],
        ["code"],
        1800,
      ),
      pool("server-claude", "Server Claude", "claude", "claude", "server", [mem("server", "backup", 0)]),
    ],
    unreachable: ["Build box"],
  };
}

export function previewSavePool(
  w: PoolWrite,
  existing: readonly PoolView[],
  instances: readonly ProviderInstance[],
  existingId?: string,
): PoolView {
  const slug =
    w.label
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "")
      .slice(0, 60) || "pool";
  let id = existingId ?? w.id ?? slug;
  if (!existingId && !w.id) for (let n = 2; existing.some((p) => p.id === id); n++) id = `${slug}-${n}`;
  const prev = existing.find((p) => p.id === existingId);
  return {
    id,
    label: w.label,
    continuationFamily: w.continuationFamily,
    driver: w.driver,
    device: w.device ?? null,
    groups: w.groups ?? [],
    groupsOnly: w.groupsOnly ?? false,
    enabled: w.enabled,
    defaultCooldownSecs: w.defaultCooldownSecs ?? 3600,
    relinkOnFailover: w.relinkOnFailover ?? true,
    updatedAt: new Date().toISOString(),
    members: (w.members ?? []).map((m) => {
      const s =
        instances.find((x) => x.id === m.instanceId && x.device === m.device) ??
        prev?.members.find((x) => x.instanceId === m.instanceId && x.device === m.device);
      const en = m.enabled ?? true;
      return {
        ...m,
        label: s?.label ?? m.instanceId,
        initials: s?.initials ?? initialsOf(m.instanceId),
        accent: s?.accent ?? null,
        driver: s?.driver ?? w.driver,
        enabled: en,
        canWork: en && !s?.limitedUntil,
        limitedUntil: s?.limitedUntil ?? null,
        limitedWhy: s?.limitedWhy ?? null,
        used5h: s?.used5h ?? null,
        used7d: s?.used7d ?? null,
      };
    }),
  };
}

/** Preview Mode: structured failover history across Claude relinks, Codex shared resumes, and resets. */
export function previewFailoverHistory(query: FailoverHistoryQuery = {}, now = Date.now()): FailoverHistoryPage {
  const rows: Array<
    [
      number,
      number,
      string,
      FailoverEventView["driver"],
      string,
      string,
      number,
      [string, string],
      [string, string] | null,
      FailoverEventView["outcome"],
      string,
      string,
      string?,
      number?,
    ]
  > = [
    [
      105,
      180_000,
      "claude-home",
      "claude",
      "claude",
      "Home (PC)",
      1,
      ["team-max", "Team Max"],
      ["primary", "Personal Claude"],
      "relinked",
      "5h limit",
      "Linked folders.",
      "sess-105",
    ],
    [
      104,
      900_000,
      "codex-shadow",
      "codex",
      "codex:~/.codex",
      "Home (PC)",
      2,
      ["codex-main", "Codex Primary"],
      ["codex-reserve", "Codex Reserve"],
      "resumed_shared",
      "Cooldown",
      "Shared CODEX_HOME.",
      "sess-104",
    ],
    [
      103,
      2_400_000,
      "claude-home",
      "claude",
      "claude",
      "Home (PC)",
      1,
      ["primary", "Personal Claude"],
      ["primary", "Personal Claude"],
      "manual_reset",
      "Start afresh",
      "Cleared continuity.",
      "sess-103",
    ],
    [
      102,
      5_400_000,
      "server-claude",
      "claude",
      "claude",
      "server",
      1,
      ["backup", "Server Claude"],
      null,
      "exhausted",
      "Pool limited",
      "Waiting for reset.",
      undefined,
      1_800_000,
    ],
    [
      101,
      10_800_000,
      "claude-home",
      "claude",
      "claude",
      "Home (PC)",
      2,
      ["team-max-4", "Team Max 4"],
      ["primary", "Personal Claude"],
      "started_afresh",
      "No transcript",
      "Fresh handover.",
      "sess-101",
    ],
  ];
  const all: FailoverEventView[] = rows.map(
    ([id, ago, poolId, driver, continuationFamily, device, roomId, from, to, outcome, reason, detail, sessionId, res]) => ({
      id,
      at: new Date(now - ago).toISOString(),
      poolId,
      continuationFamily,
      driver,
      device,
      roomId,
      fromInstance: from[0],
      fromLabel: from[1],
      toInstance: to ? to[0] : null,
      toLabel: to ? to[1] : null,
      reason,
      outcome,
      detail,
      ...(sessionId ? { sessionId } : {}),
      ...(res ? { resumeAt: new Date(now + res).toISOString() } : {}),
    }),
  );
  const filtered = all.filter(
    (e) =>
      (!query.pool || e.poolId === query.pool) &&
      (!query.device || e.device === query.device) &&
      (!query.instance || e.fromInstance === query.instance || e.toInstance === query.instance) &&
      (query.room == null || e.roomId === query.room) &&
      (query.before == null || e.id < query.before),
  );
  const limit = query.limit ?? 50;
  return { events: filtered.slice(0, limit), hasMore: filtered.length > limit };
}

/** Preview Mode: synced provider preferences. */
export function previewPreferences(): ProviderPreferences {
  const { favorites, selection } = previewPickerPage();
  return {
    favorites,
    modelOrder: { primary: ["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"] },
    hiddenModels: [],
    defaultChat: selection,
    defaultTasks: { instanceId: "codex-main", model: "gpt-5-codex", options: [], mode: "auto" },
  };
}

const initialsOf = (label: string) =>
  label
    .split(/\s+/)
    .map((w) => w[0] ?? "")
    .join("")
    .slice(0, 2)
    .toUpperCase();

/** Preview Mode: an instance as a runner would store `write`: the fields in `secretKeys` kept as a hint, never their text. */
export function previewWrite(base: ProviderInstance | ProviderCreate, write: ProviderWrite, secretKeys: string[]): ProviderInstance {
  const old = "health" in base ? base : null;
  const config = { ...old?.config };
  const secrets = { ...old?.secrets };
  for (const [k, v] of Object.entries(write.config ?? {})) {
    if (secretKeys.includes(k)) secrets[k] = v ? { set: true, hint: `${String(v).slice(0, 4)}••••` } : { set: false };
    else config[k] = v;
  }
  const label = write.label ?? base.label;
  const continuationFamily =
    old?.continuationFamily ??
    (base.driver === "acp"
      ? `acp:${base.id ?? "acp"}`
      : base.driver === "codex"
        ? "codex:~/.codex"
        : base.driver === "opencode"
          ? "opencode:local"
          : "claude");
  return {
    id: base.id ?? "",
    driver: base.driver,
    continuationFamily,
    device: base.device,
    initials: initialsOf(label ?? ""),
    enabled: true,
    health: { installed: true, auth: "unknown" },
    source: "runner",
    ...old,
    label: label ?? "",
    accent: write.accent === undefined ? old?.accent : write.accent || null,
    config,
    secrets,
    env: write.env
      ? write.env.map(({ name, value, sensitive }) =>
          sensitive
            ? {
                name,
                sensitive: true,
                secret: value ? { set: true, hint: "••••" } : (old?.env?.find((e) => e.name === name)?.secret ?? { set: false }),
              }
            : { name, sensitive: false, value: value ?? "" },
        )
      : old?.env,
  };
}
