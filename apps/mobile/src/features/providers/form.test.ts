import { describe, expect, it } from "vitest";
import type { ProviderDescriptor, ProviderInstance } from "@/api";
import { demoProviders } from "./fixtures";
import {
  addDevices,
  canAdd,
  createBody,
  derivedId,
  descriptorGrid,
  draftId,
  draftOf,
  editable,
  envProblems,
  envRowOf,
  fieldVisible,
  idProblem,
  missingFields,
  newDraft,
  newEnvRow,
  secretLine,
  slugOf,
  takenIds,
  visibleFields,
  writeBody,
} from "./form";

const http: ProviderDescriptor = {
  driver: "http",
  label: "Claude API",
  multiInstance: true,
  description: "Claude Code paid per token.",
  featured: false,
  env: true,
  modes: ["supervised", "auto-edits", "auto", "full"],
  fields: [
    {
      key: "endpoint",
      title: "Endpoint",
      help: "Where requests go.",
      control: "select",
      options: [
        { value: "api", label: "Anthropic API" },
        { value: "bedrock", label: "AWS Bedrock" },
      ],
      scope: "shared",
      required: true,
    },
    { key: "apiKey", title: "API key", help: "Your key.", control: "secret", scope: "device", required: true },
    {
      key: "baseUrl",
      title: "Base URL",
      help: "A proxy, if any.",
      control: "text",
      scope: "shared",
      required: false,
      visibleWhen: { key: "endpoint", anyOf: ["api"] },
    },
    {
      key: "region",
      title: "Region",
      help: "The AWS region.",
      control: "text",
      scope: "shared",
      required: true,
      visibleWhen: { key: "endpoint", anyOf: ["bedrock"] },
    },
  ],
};

const acp: ProviderDescriptor = {
  driver: "acp",
  label: "Local ACP command",
  description: "",
  multiInstance: false,
  featured: true,
  env: true,
  modes: [],
  fields: [
    { key: "command", title: "Command", help: "The agent's program.", control: "path", scope: "device", required: true },
    { key: "args", title: "Arguments", help: "One per row.", control: "args", scope: "device", required: false },
    { key: "models", title: "Models", help: "Model ids.", control: "list", scope: "shared", required: false },
  ],
};

const claude: ProviderDescriptor = {
  driver: "claude",
  label: "Claude Code",
  description: "",
  multiInstance: true,
  featured: true,
  fields: [],
  env: false,
  modes: [],
};

const stored: ProviderInstance = {
  id: "work-api",
  driver: "http",
  device: "Home (PC)",
  label: "Work API",
  initials: "WA",
  accent: "#1d4ed8",
  enabled: true,
  health: { installed: true, auth: "authenticated" },
  source: "runner",
  config: { endpoint: "api", baseUrl: "" },
  secrets: { apiKey: { set: true, hint: "sk-a••••" } },
  env: [
    { name: "HTTPS_PROXY", sensitive: false, value: "http://proxy.local:3128" },
    { name: "TEAM_TOKEN", sensitive: true, secret: { set: true, hint: "••••" } },
  ],
};

describe("the instance id", () => {
  it("is made from the label: lowercase, other characters one '-', none at the ends", () => {
    expect(slugOf("Personal Claude")).toBe("personal-claude");
    expect(slugOf("  Team Max (2)!  ")).toBe("team-max-2");
    expect(slugOf("Ünïcode only")).toBe("n-code-only");
    expect(slugOf("x".repeat(80))).toHaveLength(64);
  });

  it("gets _2, _3… while the device already has it", () => {
    const taken = new Set(["personal-claude", "personal-claude_2"]);
    expect(derivedId("Personal Claude", new Set(), "claude")).toBe("personal-claude");
    expect(derivedId("Personal Claude", taken, "claude")).toBe("personal-claude_3");
    expect(derivedId("Personal Claude", new Set(["personal-claude"]), "claude")).toBe("personal-claude_2");
  });

  it("falls back to the driver's name for a label with no letter or digit, and stays within 64", () => {
    expect(derivedId("!!!", new Set(), "acp")).toBe("acp");
    const long = "y".repeat(70);
    const id = derivedId(long, new Set(["y".repeat(64)]), "claude");
    expect(id).toHaveLength(64);
    expect(id.endsWith("_2")).toBe(true);
  });

  it("is only checked against the device it goes on", () => {
    expect([...takenIds(demoProviders, "Home (PC)")].sort()).toEqual(["acp", "personal", "team", "team4"]);
    const draft = { ...newDraft(claude), label: "Personal" };
    expect(draftId(draft, takenIds(demoProviders, "Home (PC)"), "claude")).toBe("personal_2");
    expect(draftId(draft, takenIds(demoProviders, "MacBook"), "claude")).toBe("personal");
    expect(draftId({ ...draft, id: "mine" }, takenIds(demoProviders, "Home (PC)"), "claude")).toBe("mine");
  });

  it("says what's wrong with one typed", () => {
    const taken = new Set(["team"]);
    expect(idProblem("ok_id-2", taken, "Home (PC)")).toBeNull();
    expect(idProblem("", taken, "Home (PC)")).toMatch(/needs an id/);
    expect(idProblem("-lead", taken, "Home (PC)")).toMatch(/Letters, digits/);
    expect(idProblem("has space", taken, "Home (PC)")).toMatch(/Letters, digits/);
    expect(idProblem("team", taken, "Home (PC)")).toBe("Home (PC) already has a provider with this id.");
  });
});

describe("the wizard's first step", () => {
  it("offers the runners with instances, never the server's own", () => {
    expect(addDevices(demoProviders)).toEqual(["Home (PC)"]);
  });

  it("offers every runner the server lists, even one with no instances yet", () => {
    expect(addDevices({ ...demoProviders, devices: ["Laptop", "server"] })).toEqual(["Laptop", "Home (PC)"]);
  });

  it("shows the featured drivers first and keeps the rest for Show more", () => {
    const grid = descriptorGrid([http, acp, claude]);
    expect(grid.featured.map((d) => d.driver)).toEqual(["acp", "claude"]);
    expect(grid.more.map((d) => d.driver)).toEqual(["http"]);
    expect(descriptorGrid([http]).featured.map((d) => d.driver)).toEqual(["http"]);
  });

  it("greys a single-instance driver the device already has", () => {
    expect(canAdd(acp, demoProviders, "Home (PC)")).toBe(false);
    expect(canAdd(acp, demoProviders, "MacBook")).toBe(true);
    expect(canAdd(claude, demoProviders, "Home (PC)")).toBe(true);
  });
});

describe("the config form", () => {
  it("shows a field only while its visibleWhen holds", () => {
    const draft = newDraft(http);
    expect(draft.config.endpoint).toBe("api");
    expect(visibleFields(http, draft.config).map((f) => f.key)).toEqual(["endpoint", "apiKey", "baseUrl"]);
    expect(visibleFields(http, { endpoint: "bedrock" }).map((f) => f.key)).toEqual(["endpoint", "apiKey", "region"]);
    expect(fieldVisible(http.fields![3]!, {})).toBe(false);
  });

  it("names the required fields still empty, the hidden ones left out", () => {
    const draft = newDraft(http);
    expect(missingFields(http, draft)).toEqual(["API key"]);
    const bedrock = { ...draft, config: { endpoint: "bedrock" }, secrets: { apiKey: "sk-new" } };
    expect(missingFields(http, bedrock)).toEqual(["Region"]);
    expect(missingFields(acp, { ...newDraft(acp), config: { command: "  " } })).toEqual(["Command"]);
    expect(missingFields(acp, { ...newDraft(acp), config: { command: "/usr/bin/agent" } })).toEqual([]);
  });

  it("counts a stored secret as set unless it is being removed", () => {
    const draft = draftOf(http, stored);
    expect(missingFields(http, draft, stored)).toEqual([]);
    expect(missingFields(http, { ...draft, clearSecrets: ["apiKey"] }, stored)).toEqual(["API key"]);
  });

  it("checks the environment's names and new sensitive values", () => {
    expect(envProblems([{ ...newEnvRow(), name: "GOOD_NAME", value: "x" }])).toEqual([]);
    expect(envProblems([{ ...newEnvRow(), name: "1BAD", value: "x" }])[0]).toMatch(/1BAD/);
    expect(envProblems([{ ...newEnvRow(), name: "NEW_ONE" }])).toEqual(["NEW_ONE needs a value."]);
    expect(envProblems([{ ...newEnvRow(), name: "" }])).toEqual(["Every variable needs a name."]);
    const twice = [
      { ...newEnvRow(), name: "A", value: "1", sensitive: false },
      { ...newEnvRow(), name: "A", value: "2", sensitive: false },
    ];
    expect(envProblems(twice)).toEqual(["A is listed twice."]);
    expect(newEnvRow().sensitive).toBe(true);
  });
});

describe("secrets are write-only", () => {
  it("never fills a secret in from the server, and shows only whether one is set", () => {
    const draft = draftOf(http, stored);
    expect(draft.secrets).toEqual({});
    expect(draft.config).not.toHaveProperty("apiKey");
    expect(JSON.stringify(draft)).not.toContain("sk-a");
    expect(secretLine(stored.secrets?.apiKey)).toBe("Set · sk-a••••");
    expect(secretLine({ set: true })).toBe("Set");
    expect(secretLine(undefined)).toBe("Not set");
  });

  it("keeps a sensitive variable's stored value out of the form", () => {
    const row = envRowOf(stored.env![1]!);
    expect(row).toMatchObject({ name: "TEAM_TOKEN", value: "", sensitive: true, stored: { set: true } });
    expect(envRowOf(stored.env![0]!).value).toBe("http://proxy.local:3128");
  });

  it("sends nothing for a secret left alone, the new text for one typed, and '' to remove it", () => {
    const draft = draftOf(http, stored);
    expect(writeBody(http, draft, stored)).toEqual({});
    expect(writeBody(http, { ...draft, secrets: { apiKey: "sk-new-key" } }, stored)).toEqual({ config: { apiKey: "sk-new-key" } });
    expect(writeBody(http, { ...draft, clearSecrets: ["apiKey"] }, stored)).toEqual({ config: { apiKey: "" } });
  });

  it("keeps a sensitive variable by sending it with no value", () => {
    const draft = draftOf(http, stored);
    const renamed = { ...draft, env: draft.env.map((r) => (r.name === "HTTPS_PROXY" ? { ...r, value: "http://other:1" } : r)) };
    expect(writeBody(http, renamed, stored).env).toEqual([
      { name: "HTTPS_PROXY", value: "http://other:1", sensitive: false },
      { name: "TEAM_TOKEN", sensitive: true },
    ]);
  });
});

describe("what the forms send", () => {
  it("adds a provider with its showing fields, typed secrets and environment", () => {
    const draft = {
      ...newDraft(http),
      label: " Work API ",
      accent: "#c2410c",
      config: { endpoint: "api", baseUrl: "", region: "eu-west-1" },
      secrets: { apiKey: "sk-test" },
      env: [{ ...newEnvRow(), name: "TEAM_TOKEN", value: "t0ken" }],
    };
    expect(createBody(http, draft, "Home (PC)", "work-api")).toEqual({
      device: "Home (PC)",
      id: "work-api",
      driver: "http",
      label: "Work API",
      accent: "#C2410C",
      config: { endpoint: "api", apiKey: "sk-test" },
      env: [{ name: "TEAM_TOKEN", value: "t0ken", sensitive: true }],
    });
  });

  it("sends list rows trimmed of empty ones", () => {
    const draft = { ...newDraft(acp), config: { command: "/opt/agent", args: ["--acp", ""], models: [] } };
    expect(createBody(acp, draft, "Home (PC)", "acp").config).toEqual({ command: "/opt/agent", args: ["--acp"] });
  });

  it("writes only what changed: a label, an accent cleared, a field emptied", () => {
    const draft = draftOf(http, stored);
    expect(writeBody(http, { ...draft, label: "Team API" }, stored)).toEqual({ label: "Team API" });
    expect(writeBody(http, { ...draft, accent: "" }, stored)).toEqual({ accent: "" });
    expect(writeBody(http, { ...draft, config: { ...draft.config, baseUrl: "https://proxy" } }, stored)).toEqual({
      config: { baseUrl: "https://proxy" },
    });
    const switched = { ...draft, config: { ...draft.config, endpoint: "bedrock", region: "us-east-1" } };
    expect(writeBody(http, switched, stored)).toEqual({ config: { endpoint: "bedrock", region: "us-east-1" } });
  });

  it("leaves the server's own instances read-only", () => {
    expect(editable({ source: "server" })).toBe(false);
    expect(editable({ source: "runner" })).toBe(true);
  });
});
