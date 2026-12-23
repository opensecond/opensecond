import { describe, expect, it } from "vitest";
import { driverOfModel, instanceById, instanceForModel, runsOnAcp } from "./catalog";
import { demoProviders as page } from "./fixtures";

describe("which provider a model runs on", () => {
  it("goes by the descriptors' model prefixes", () => {
    expect(driverOfModel("gemini-pro-orchestrator-neon", page.descriptors)).toBe("acp");
    expect(driverOfModel("gemini-4-neon", page.descriptors, "claude")).toBe("acp");
    expect(driverOfModel("claude-opus-5-5", page.descriptors)).toBe("claude");
    expect(runsOnAcp("gemini-4-neon", page.descriptors)).toBe(true);
    expect(runsOnAcp("claude-sonnet-5-5", page.descriptors)).toBe(false);
  });

  it("reads the option's provider when no prefix says, or before the descriptors are read", () => {
    expect(driverOfModel("orchestrator-neon", page.descriptors, "gemini")).toBe("acp");
    expect(driverOfModel("gemini-4-neon", undefined, "gemini")).toBe("acp");
    expect(driverOfModel("gemini-4-neon", null, "claude")).toBe("claude");
    expect(driverOfModel("codex-1", [], "codex")).toBe("codex");
  });

  it("runs a model nothing names on Claude Code, as the server's choices default to", () => {
    expect(driverOfModel("gemini-4-neon", undefined)).toBe("claude");
    expect(
      driverOfModel("", [
        {
          driver: "acp",
          label: "ACP",
          description: "",
          multiInstance: false,
          featured: false,
          fields: [],
          env: false,
          modes: [],
          modelPrefixes: [""],
        },
      ]),
    ).toBe("claude");
  });
});

describe("the badge's instance", () => {
  it("is the account's own for a Claude account, the one on the device first", () => {
    expect(instanceById(page, "personal")?.device).toBe("server");
    expect(instanceById(page, "personal", "Home (PC)")?.device).toBe("Home (PC)");
    expect(instanceById(page, "personal", "MacBook")?.device).toBe("server");
    expect(instanceById(page, "nobody")).toBeUndefined();
    expect(instanceById(undefined, "personal")).toBeUndefined();
  });

  it("is the ACP agent's for a Gemini model, none for a Claude one", () => {
    expect(instanceForModel(page, "gemini-4-neon")?.id).toBe("acp");
    expect(instanceForModel(page, "orchestrator-neon", "gemini")?.id).toBe("acp");
    expect(instanceForModel(page, "claude-opus-5-5", "claude")).toBeUndefined();
    expect(instanceForModel(undefined, "gemini-4-neon", "gemini")).toBeUndefined();
  });

  it("falls back to the driver's first instance that may be picked when none has its id", () => {
    const renamed = {
      ...page,
      instances: page.instances.map((i) => (i.id === "acp" ? { ...i, id: "agy-home", label: "Gemini (agy)" } : i)),
    };
    expect(instanceForModel(renamed, "gemini-4-neon")?.id).toBe("agy-home");
  });
});
