import { describe, expect, it } from "vitest";
import type { PickerInstance, PickerPage, ProviderInstance, ProvidersPage } from "@/api/types.ts";
import { contrastRatio } from "@/design-system/index.ts";
import { badgeColors, defaultChatChoices, engineForModel, setupEngineFor } from "./providerModel.ts";
import { authState, failoverRanks } from "./SettingsProvidersPane.tsx";

function inst(over: Partial<ProviderInstance> & Pick<ProviderInstance, "id">): ProviderInstance {
  return {
    driver: "claude",
    continuationFamily: "claude",
    device: "pc",
    label: over.id,
    initials: "XX",
    enabled: true,
    health: { installed: true, auth: "authenticated" },
    source: "runner",
    ...over,
  };
}

const PAGE: ProvidersPage = {
  descriptors: [
    { driver: "claude", label: "Claude", description: "", featured: true, multiInstance: true, env: false, fields: [], modes: [] },
    {
      driver: "acp",
      label: "ACP",
      description: "",
      featured: false,
      multiInstance: false,
      env: false,
      fields: [],
      modes: [],
      modelPrefixes: ["Gem"],
    },
  ],
  instances: [
    inst({ id: "personal", device: "server", source: "server" }),
    inst({ id: "personal", device: "pc" }),
    inst({ id: "team", device: "pc", order: 2 }),
    inst({ id: "agy", driver: "acp", device: "pc" }),
    inst({ id: "agy", driver: "acp", device: "laptop" }),
  ],
};

describe("badgeColors", () => {
  it("is neutral without a valid accent", () => {
    expect(badgeColors(undefined)).toBeNull();
    expect(badgeColors("")).toBeNull();
    expect(badgeColors("orange")).toBeNull();
    expect(badgeColors("#abcd")).toBeNull();
  });

  it("picks black or white text by WCAG contrast", () => {
    for (const fill of ["#FFFFFF", "#FBBF24", "#A3E635", "#2563EB", "#7C3AED", "#000000", "#C2410C", "#6B7280"]) {
      const colors = badgeColors(fill);
      expect(colors?.backgroundColor).toBe(fill);
      const ink = colors?.color ?? "";
      const other = ink === "#FFFFFF" ? "#0B0D10" : "#FFFFFF";
      expect(contrastRatio(ink, fill)).toBeGreaterThanOrEqual(contrastRatio(other, fill));
    }
    expect(badgeColors("#fbbf24")?.color).not.toBe("#FFFFFF");
    expect(badgeColors("#1e3a8a")?.color).toBe("#FFFFFF");
  });
});

describe("engineForModel and setupEngineFor", () => {
  it("takes a descriptor's model prefix, case-insensitively, then an instance the model lists", () => {
    expect(engineForModel(PAGE, "gem-2", ["team"])).toBe("acp");
    expect(engineForModel(PAGE, "claude-opus", ["agy"])).toBe("acp");
    expect(engineForModel(PAGE, "claude-opus", ["team"])).toBe("claude");
    expect(engineForModel(PAGE, "claude-sonnet")).toBeNull();
    expect(engineForModel(null, "gemini-2.5-pro")).toBeNull();
  });

  it("keeps the server's missingEngine first and never guesses from the model name alone", () => {
    expect(setupEngineFor({ model: "gemini-2.5-pro", why: "", missingEngine: "claude" }, PAGE)).toBe("claude");
    expect(setupEngineFor({ model: "gem-x", why: "" }, PAGE)).toBe("acp");
    expect(setupEngineFor({ model: "gemini-2.5-pro", why: "" }, null)).toBe("claude");
    expect(setupEngineFor({ model: "other", why: "" }, PAGE, ["agy"])).toBe("acp");
  });
});

describe("row text", () => {
  it("numbers failover per device and driver, numbered ones first, disabled left out", () => {
    const ranks = failoverRanks([
      inst({ id: "a", order: 5 }),
      inst({ id: "b" }),
      inst({ id: "c", order: 1 }),
      inst({ id: "d", order: 0, enabled: false }),
      inst({ id: "e", device: "mac" }),
      inst({ id: "f", driver: "acp" }),
    ]);
    expect(["pc/c", "pc/a", "pc/b", "pc/d", "mac/e", "pc/f"].map((k) => ranks.get(k))).toEqual([
      "1st",
      "2nd",
      "3rd",
      undefined,
      "1st",
      "1st",
    ]);
    const many = failoverRanks(Array.from({ length: 23 }, (_, n) => inst({ id: `n${n}`, order: n })));
    expect(["n3", "n10", "n11", "n12", "n20", "n21", "n22"].map((id) => many.get(`pc/${id}`))).toEqual([
      "4th",
      "11th",
      "12th",
      "13th",
      "21st",
      "22nd",
      "23rd",
    ]);
  });

  it("says auth states in words", () => {
    const say = (over: Partial<ProviderInstance>) => authState(inst({ id: "x", ...over }))[0];
    expect(say({ health: { installed: true, auth: "authenticated", authDetail: "max" } })).toBe("Authenticated · max");
    expect(say({ health: { installed: true, auth: "authenticated", authDetail: "oauth-personal" } })).toBe(
      "Authenticated · oauth-personal",
    );
    expect(say({ health: { installed: true, auth: "unauthenticated" } })).toBe("Not signed in");
    expect(say({ health: { installed: false, auth: "unknown" } })).toBe("Unknown");
    expect(say({ enabled: false })).toBe("Disabled");
  });
});

describe("defaultChatChoices", () => {
  const model = (id: string, name: string) => ({ id, name, shortName: name, isDefault: false });
  const at = (over: Partial<PickerInstance> & Pick<PickerInstance, "id" | "device">): PickerInstance => ({
    driver: "claude",
    label: over.id,
    initials: "XX",
    auth: "authenticated",
    available: true,
    models: [model("claude-opus-5-5", "Claude Opus 5.5")],
    modes: [],
    ...over,
  });

  it("lists each available account's models once, named with the account", () => {
    const page: PickerPage = {
      instances: [
        at({ id: "personal", device: "server" }),
        at({ id: "personal", device: "runner" }),
        at({ id: "dev1", device: "runner", available: false }),
        at({ id: "acp", device: "runner", driver: "acp", label: "agy", models: [model("gemini-pro-orchestrator-neon", "Gemini Neon")] }),
      ],
      favorites: [],
      ceiling: "full",
    };
    expect(defaultChatChoices(page)).toEqual([
      { key: { instanceId: "personal", model: "claude-opus-5-5" }, label: "Claude Opus 5.5 · personal" },
      { key: { instanceId: "acp", model: "gemini-pro-orchestrator-neon" }, label: "Gemini Neon · agy" },
    ]);
  });

  it("is empty before the picker is read", () => {
    expect(defaultChatChoices(undefined)).toEqual([]);
  });
});
