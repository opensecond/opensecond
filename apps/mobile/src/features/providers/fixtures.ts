/**
 * A providers page shaped like a real one, with neutral demo labels: the server's own account, a Home PC with three
 * Claude logins (one off) and the ACP agent, and a MacBook that didn't answer. The tests read it.
 */

import type {
  AcpRegistryAgent,
  AcpRegistryPage,
  FailoverHistoryPage,
  PoolsPage,
  ProviderInstance,
  ProviderPreferences,
  ProvidersPage,
} from "@/api";

const checked = "2026-12-10T10:00:00Z";

function instance(over: Partial<ProviderInstance> & Pick<ProviderInstance, "id" | "device" | "label" | "initials">): ProviderInstance {
  const driver = over.driver ?? "claude";
  const continuationFamily = over.continuationFamily ?? (driver === "claude" || driver === "http" ? "claude" : `${driver}:${over.id}`);
  return {
    driver,
    continuationFamily,
    enabled: true,
    health: { installed: true, version: "2.1.341", auth: "authenticated", authDetail: "max", checkedAt: checked },
    source: "runner",
    ...over,
  };
}

export const demoProviders: ProvidersPage = {
  descriptors: [
    { driver: "claude", label: "Claude Code", description: "", multiInstance: true, featured: true, fields: [], env: false, modes: [] },
    {
      driver: "acp",
      label: "ACP agent",
      description: "",
      multiInstance: false,
      featured: true,
      fields: [],
      env: false,
      modes: [],
      modelPrefixes: ["gemini-"],
    },
    { driver: "http", label: "Claude API", description: "", multiInstance: true, featured: false, fields: [], env: false, modes: [] },
  ],
  instances: [
    instance({ id: "personal", device: "server", label: "Personal Claude", initials: "PC", accent: "#C2410C", source: "server" }),
    instance({ id: "personal", device: "Home (PC)", label: "Personal Claude", initials: "PC", accent: "#C2410C", order: 1 }),
    instance({
      id: "team",
      device: "Home (PC)",
      label: "Team Max",
      initials: "TM",
      accent: "#F59E0B",
      order: 2,
      groups: ["client"],
      groupsOnly: true,
    }),
    instance({ id: "team4", device: "Home (PC)", label: "Team Max 4", initials: "TM", enabled: false, order: 3 }),
    instance({
      id: "acp",
      driver: "acp",
      device: "Home (PC)",
      label: "Gemini (agy)",
      initials: "AG",
      accent: "#1D4ED8",
      health: { installed: true, version: "1.5.22", auth: "authenticated", authDetail: "oauth", checkedAt: "2026-12-10T10:02:00Z" },
    }),
  ],
  unreachable: ["MacBook"],
};

export const demoRegistryAgent: AcpRegistryAgent = {
  id: "amp-acp",
  name: "Amp",
  version: "0.13.0",
  description: "Amp coding agent over ACP.",
  authors: ["Sourcegraph"],
  license: "Apache-2.0",
  website: "https://ampcode.com",
  repository: "https://github.com/example/amp-acp",
  icon: "https://cdn.agentclientprotocol.com/registry/v1/latest/amp-acp.svg",
  distribution: "binary",
  integrity: "sha256",
  sha256: "aa".repeat(32),
  artifact: "https://downloads.example.test/amp-0.13.0.tar.gz",
  envNames: ["AMP_API_KEY"],
};

export const demoRegistryPackageAgent: AcpRegistryAgent = {
  id: "pkg-acp",
  name: "Package Agent",
  version: "1.4.2",
  description: "Pinned npm ACP agent.",
  authors: ["Example Org"],
  license: "MIT",
  website: "https://example.test/pkg-agent",
  distribution: "npx",
  integrity: "package",
  artifact: "pkg-acp@1.4.2",
  envNames: [],
};

export const demoRegistryUnverifiedAgent: AcpRegistryAgent = {
  id: "raw-bin-acp",
  name: "Raw Binary Agent",
  version: "0.4.0",
  description: "Binary without SHA-256 checksum.",
  distribution: "binary",
  integrity: "unverified",
  sha256: null,
  artifact: "https://downloads.example.test/raw-bin-0.4.0.tar.gz",
  envNames: [],
};

export const demoRegistryPage: AcpRegistryPage = {
  agents: [demoRegistryAgent, demoRegistryPackageAgent, demoRegistryUnverifiedAgent],
  total: 3,
  cachedAt: checked,
  stale: false,
  sandboxAvailable: "bwrap",
};

export const demoRegistryInstance: ProviderInstance = instance({
  id: "amp-acp",
  driver: "acp",
  device: "Home (PC)",
  label: "Amp",
  initials: "AM",
  accent: "#0E7490",
  health: { installed: true, version: "0.12.0", auth: "unknown", checkedAt: checked },
  registry: {
    agentId: "amp-acp",
    installedVersion: "0.12.0",
    latestVersion: "0.13.0",
    updateAvailable: true,
    distribution: "binary",
    sha256: "bb".repeat(32),
    icon: "https://cdn.agentclientprotocol.com/registry/v1/latest/amp-acp.svg",
    sandbox: "auto",
  },
});

export const demoPools: PoolsPage = {
  pools: [
    {
      id: "home-claude",
      label: "Home Claude",
      continuationFamily: "claude",
      driver: "claude",
      device: "Home (PC)",
      groups: [],
      groupsOnly: false,
      enabled: true,
      defaultCooldownSecs: 3600,
      relinkOnFailover: true,
      updatedAt: "2026-12-10T10:00:00Z",
      members: [
        {
          instanceId: "personal",
          device: "Home (PC)",
          label: "Personal Claude",
          initials: "PC",
          accent: "#C2410C",
          driver: "claude",
          order: 0,
          enabled: true,
          canWork: true,
          used5h: 22,
          used7d: 45,
        },
        {
          instanceId: "team",
          device: "Home (PC)",
          label: "Team Max",
          initials: "TM",
          accent: "#F59E0B",
          driver: "claude",
          order: 1,
          groups: ["client"],
          groupsOnly: true,
          enabled: true,
          canWork: true,
          used5h: 10,
          used7d: 18,
        },
      ],
    },
  ],
};

export const demoFailoverHistory: FailoverHistoryPage = {
  events: [
    {
      id: 10,
      at: "2026-12-10T10:02:00Z",
      poolId: "home-claude",
      continuationFamily: "claude",
      driver: "claude",
      device: "Home (PC)",
      roomId: 1,
      fromInstance: "personal",
      fromLabel: "Personal Claude",
      toInstance: "team",
      toLabel: "Team Max",
      reason: "hit its five-hour limit",
      outcome: "relinked",
      detail: "Relinked transcript to Team Max",
    },
    {
      id: 9,
      at: "2026-12-09T18:30:00Z",
      poolId: "home-claude",
      continuationFamily: "claude",
      driver: "claude",
      device: "Home (PC)",
      sessionId: "sess-demo-9",
      fromInstance: "team",
      fromLabel: "Team Max",
      toInstance: null,
      toLabel: null,
      reason: "all pool members limited",
      outcome: "exhausted",
      resumeAt: "2026-12-09T19:30:00Z",
    },
  ],
  hasMore: false,
};

export const demoPreferences: ProviderPreferences = {
  favorites: [{ instanceId: "personal", model: "claude-opus-5-5" }],
  modelOrder: { personal: ["claude-opus-5-5", "claude-sonnet-5-5"] },
  hiddenModels: [],
  defaultChat: { instanceId: "personal", model: "claude-opus-5-5", options: [{ id: "effort", value: "high" }], mode: "auto" },
  defaultTasks: { instanceId: "personal", model: "claude-sonnet-5-5", options: [] },
};
