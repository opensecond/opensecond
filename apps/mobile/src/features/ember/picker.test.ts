import { describe, expect, it } from "vitest";
import type { ModelOptionSpec, OpenSecondState, PickerInstance, PickerPage, ProvidersPage } from "@/api";
import {
  applyChange,
  buildBrainWriteForSelection,
  composePickerPage,
  defaultChoices,
  defaultLine,
  applyModelOrder,
  chipText,
  deviceModels,
  favoritesRail,
  initialRail,
  isModelHidden,
  matches,
  modeLines,
  modelNames,
  moveFavorite,
  moveModelInOrder,
  optionValue,
  pickerRows,
  railItems,
  roomAgentId,
  reasoningChoices,
  reasoningOption,
  selectionFor,
  toggledFavorites,
  toggleHiddenModel,
  withMode,
  withOption,
} from "./picker";

const effort: ModelOptionSpec = {
  kind: "select",
  id: "effort",
  label: "Effort",
  role: "reasoning",
  choices: [
    { value: "low", label: "Low" },
    { value: "medium", label: "Medium" },
    { value: "high", label: "High" },
    { value: "xhigh", label: "Extra high" },
    { value: "max", label: "Max" },
  ],
  default: "high",
};

const thinking: ModelOptionSpec = {
  kind: "select",
  id: "effort",
  label: "Thinking level",
  role: "reasoning",
  choices: [
    { value: "low", label: "Low" },
    { value: "high", label: "High" },
  ],
  default: "low",
};

const modes = [
  { mode: "supervised", label: "Ask first", allowed: true },
  { mode: "auto-edits", label: "Auto-accept edits", allowed: true },
  { mode: "auto", label: "Auto", allowed: true },
  { mode: "full", label: "Full access", allowed: false, reason: "Above this room's ceiling" },
];

const page: PickerPage = {
  instances: [
    {
      id: "personal",
      driver: "claude",
      device: "Home (PC)",
      label: "Personal Claude",
      initials: "PC",
      accent: "#C2410C",
      auth: "authenticated",
      available: true,
      models: [
        { id: "model-large", name: "Large Model 9", shortName: "Large 9", isDefault: true, options: [effort] },
        { id: "model-small", name: "Small Model 9", shortName: "Small 9", isDefault: false, options: [effort] },
      ],
      modes,
    },
    {
      id: "acp",
      driver: "acp",
      device: "Home (PC)",
      label: "Local agent",
      initials: "LA",
      auth: "authenticated",
      available: true,
      models: [
        { id: "agent-pro", name: "Agent Pro", shortName: "Pro", isDefault: true, options: [thinking] },
        { id: "agent-lite", name: "Agent Lite", shortName: "Lite", isDefault: false },
      ],
      modes: [
        { mode: "supervised", label: "Ask first", allowed: true },
        { mode: "auto", label: "Auto", allowed: false, reason: "The agent can't run unattended" },
      ],
    },
    {
      id: "laptop",
      driver: "claude",
      device: "MacBook",
      label: "Laptop Claude",
      initials: "LC",
      auth: "unknown",
      available: false,
      why: "MacBook is asleep",
      models: [{ id: "model-large", name: "Large Model 9 (laptop)", shortName: "Large 9", isDefault: true, options: [effort] }],
      modes,
    },
  ],
  favorites: [
    { instanceId: "acp", model: "agent-pro" },
    { instanceId: "gone", model: "model-large" },
    { instanceId: "personal", model: "model-small" },
  ],
  selection: { instanceId: "personal", model: "model-large", options: [{ id: "effort", value: "xhigh" }], mode: "auto" },
  ceiling: "auto",
};

describe("the picker's rail", () => {
  it("puts Favorites first, then each instance", () => {
    expect(railItems(page)).toEqual([
      favoritesRail,
      { kind: "instance", id: "personal" },
      { kind: "instance", id: "acp" },
      { kind: "instance", id: "laptop" },
    ]);
  });

  it("opens on the selection's instance, else the first that can answer", () => {
    expect(initialRail(page)).toEqual({ kind: "instance", id: "personal" });
    const { selection: _none, ...unpicked } = page;
    const asleepFirst = { ...unpicked, instances: [page.instances[2]!, page.instances[1]!] };
    expect(initialRail(asleepFirst)).toEqual({ kind: "instance", id: "acp" });
    expect(initialRail({ ...unpicked, instances: [] })).toEqual(favoritesRail);
  });
});

describe("the model list", () => {
  it("lists an instance's models, ✓ on the one in use and a star on the favourites", () => {
    const rows = pickerRows(page, { kind: "instance", id: "personal" });
    expect(rows.map((r) => [r.model.id, r.current, r.favorite])).toEqual([
      ["model-large", true, false],
      ["model-small", false, true],
    ]);
  });

  it("lists the favourites across instances, leaving out one whose instance is gone", () => {
    const rows = pickerRows(page, favoritesRail);
    expect(rows.map((r) => `${r.instance.id}/${r.model.id}`)).toEqual(["acp/agent-pro", "personal/model-small"]);
  });

  it("filters by every word typed, in the name, short name or id, any case", () => {
    expect(pickerRows(page, { kind: "instance", id: "personal" }, "small").map((r) => r.model.id)).toEqual(["model-small"]);
    expect(pickerRows(page, { kind: "instance", id: "personal" }, "MODEL 9").map((r) => r.model.id)).toEqual([
      "model-large",
      "model-small",
    ]);
    expect(pickerRows(page, { kind: "instance", id: "personal" }, "large nothing")).toEqual([]);
    expect(pickerRows(page, favoritesRail, "pro").map((r) => r.model.id)).toEqual(["agent-pro"]);
    expect(matches(page.instances[1]!.models[1]!, "  ")).toBe(true);
  });

  it("stars a model last and unstars it, keeping at most 32", () => {
    expect(toggledFavorites(page, { instanceId: "personal", model: "model-large" })).toEqual([
      ...(page.favorites ?? []),
      { instanceId: "personal", model: "model-large" },
    ]);
    expect(toggledFavorites(page, { instanceId: "acp", model: "agent-pro" })).toEqual((page.favorites ?? []).slice(1));
    const full = { ...page, favorites: Array.from({ length: 32 }, (_, i) => ({ instanceId: "personal", model: `m${i}` })) };
    const next = toggledFavorites(full, { instanceId: "acp", model: "agent-lite" });
    expect(next).toHaveLength(32);
    expect(next[0]!.model).toBe("m1");
    expect(next[31]).toEqual({ instanceId: "acp", model: "agent-lite" });
  });
});

describe("options and the selection", () => {
  it("finds the reasoning option and reads its value, the default when unset or unknown", () => {
    expect(reasoningOption(page.instances[0]!.models[0])?.label).toBe("Effort");
    expect(reasoningOption(page.instances[1]!.models[1])).toBeUndefined();
    expect(optionValue(effort, [{ id: "effort", value: "max" }])).toBe("max");
    expect(optionValue(effort, [{ id: "effort", value: "huge" }])).toBe("high");
    expect(optionValue(effort, [])).toBe("high");
  });

  it("keeps the effort and the mode when picking another model that has them", () => {
    const personal = page.instances[0]!;
    expect(selectionFor(page, personal, personal.models[1]!)).toEqual({
      instanceId: "personal",
      model: "model-small",
      options: [{ id: "effort", value: "xhigh" }],
      mode: "auto",
    });
  });

  it("takes the new model's default for a level it lacks, and drops a mode the instance doesn't allow", () => {
    const acp = page.instances[1]!;
    expect(selectionFor(page, acp, acp.models[0]!)).toEqual({
      instanceId: "acp",
      model: "agent-pro",
      options: [{ id: "effort", value: "low" }],
    });
    expect(selectionFor(page, acp, acp.models[1]!)).toEqual({ instanceId: "acp", model: "agent-lite", options: [] });
  });

  it("sets one option or the mode on the selection", () => {
    const s = page.selection!;
    expect(withOption(s, "effort", "low").options).toEqual([{ id: "effort", value: "low" }]);
    expect(withOption(s, "fast", "true").options).toEqual([...(s.options ?? []), { id: "fast", value: "true" }]);
    expect(withMode(s, "supervised").mode).toBe("supervised");
  });

  it("shows a change at once", () => {
    const next = applyChange(page, { favorites: [] });
    expect(next.favorites).toEqual([]);
    expect(next.selection).toBe(page.selection);
  });
});

describe("access modes", () => {
  it("lists the instance's modes, the one in force checked, a disallowed one with its reason", () => {
    const lines = modeLines(page.instances[0], "auto");
    expect(lines.map((l) => [l.label, l.allowed, l.checked])).toEqual([
      ["Ask first", true, false],
      ["Auto-accept edits", true, false],
      ["Auto", true, true],
      ["Full access", false, false],
    ]);
    expect(lines[3]!.reason).toBe("Above this room's ceiling");
    expect(lines[0]!.reason).toBeUndefined();
  });

  it("gives a disallowed mode without a reason a plain one", () => {
    const instance = { ...page.instances[1]!, modes: [{ mode: "full", label: "Full access", allowed: false }] };
    expect(modeLines(instance, undefined)[0]!.reason).toBe("Not allowed here");
    expect(modeLines(undefined, "auto")).toEqual([]);
  });
});

describe("names from the picker", () => {
  it("reads the chip as short name · reasoning level", () => {
    expect(chipText(page)).toBe("Large 9 · Extra high");
    const lite = { ...page, selection: { instanceId: "acp", model: "agent-lite", options: [] } };
    expect(chipText(lite)).toBe("Lite");
    expect(chipText({ ...page, selection: undefined })).toBeUndefined();
    expect(chipText(undefined)).toBeUndefined();
  });

  it("offers a device's models with their effort, else every instance's", () => {
    expect(deviceModels(page, "Home (PC)").map((m) => [m.id, m.reasoning?.label])).toEqual([
      ["model-large", "Effort"],
      ["model-small", "Effort"],
      ["agent-pro", "Thinking level"],
      ["agent-lite", undefined],
    ]);
    expect(deviceModels(page, "MacBook").map((m) => m.id)).toEqual(["model-large"]);
    expect(deviceModels(page, "Elsewhere")).toHaveLength(4);
    expect(deviceModels(undefined, "Home (PC)")).toEqual([]);
  });

  it("names models and effort levels from the page", () => {
    expect(modelNames(page).map((m) => m.name)).toEqual(["Large Model 9", "Small Model 9", "Agent Pro", "Agent Lite"]);
    expect(reasoningChoices(page, "agent-pro").map((c) => c.label)).toEqual(["Low", "High"]);
    expect(reasoningChoices(page, "unknown")).toEqual([]);
  });
});

describe("synced favourites, model ordering, and hidden models", () => {
  it("moves favourites up and down cleanly within bounds", () => {
    const favorites = page.favorites ?? [];
    const movedDown = moveFavorite(favorites, 0, "down");
    expect(movedDown).toEqual([favorites[1]!, favorites[0]!, favorites[2]!]);
    expect(moveFavorite(movedDown, 1, "up")).toEqual(favorites);
    expect(moveFavorite(favorites, 0, "up")).toEqual(favorites);
    expect(moveFavorite(favorites, 2, "down")).toEqual(favorites);
  });

  it("applies custom per-instance modelOrder and appends new unlisted models", () => {
    const models = page.instances[0]!.models;
    expect(applyModelOrder(models, "personal", { personal: ["model-small", "model-large"] }).map((m) => m.id)).toEqual([
      "model-small",
      "model-large",
    ]);
    expect(applyModelOrder(models, "personal", { personal: ["model-small"] }).map((m) => m.id)).toEqual(["model-small", "model-large"]);
    const nextOrder = moveModelInOrder(models, undefined, "personal", "model-small", "up");
    expect(nextOrder.personal).toEqual(["model-small", "model-large"]);

    const customPage = applyChange(page, { modelOrder: nextOrder });
    expect(pickerRows(customPage, { kind: "instance", id: "personal" }).map((r) => r.model.id)).toEqual(["model-small", "model-large"]);
  });

  it("hides and unhides models across pickerRows and deviceModels, while keeping them visible in includeHidden mode", () => {
    const key = { instanceId: "personal", model: "model-small" };
    const hiddenModels = toggleHiddenModel([], key);
    expect(isModelHidden(hiddenModels, key)).toBe(true);
    expect(toggleHiddenModel(hiddenModels, key)).toEqual([]);

    const withHidden = applyChange(page, { hiddenModels });
    expect(pickerRows(withHidden, { kind: "instance", id: "personal" }).map((r) => r.model.id)).toEqual(["model-large"]);
    expect(pickerRows(withHidden, favoritesRail).map((r) => r.model.id)).toEqual(["agent-pro"]);
    expect(
      pickerRows(withHidden, { kind: "instance", id: "personal" }, "", { includeHidden: true }).map((r) => [r.model.id, r.hidden]),
    ).toEqual([
      ["model-large", false],
      ["model-small", true],
    ]);
    expect(deviceModels(withHidden, "Home (PC)").map((m) => m.id)).toEqual(["model-large", "agent-pro", "agent-lite"]);
  });
});

describe("your ember's model", () => {
  const at = (id: string, device: string, label: string, models: [string, string][], available = true): PickerInstance => ({
    id,
    driver: id === "acp" ? "acp" : "claude",
    device,
    label,
    initials: "XX",
    auth: "authenticated",
    available,
    models: models.map(([mid, name]) => ({ id: mid, name, shortName: name, isDefault: false })),
    modes: [],
  });
  const page: PickerPage = {
    instances: [
      at("personal", "server", "personal", [["claude-opus-5-5", "Claude Opus 5.5"]]),
      at("personal", "runner", "personal", [["claude-opus-5-5", "Claude Opus 5.5"]]),
      at("dev1", "runner", "dev1", [["claude-opus-5-5", "Claude Opus 5.5"]], false),
      at("acp", "runner", "agy", [["gemini-pro-orchestrator-neon", "Gemini Neon"]]),
    ],
    favorites: [],
    ceiling: "full",
  };

  it("lists each available account's models once", () => {
    expect(defaultChoices(page).map((c) => c.label)).toEqual(["Claude Opus 5.5 · personal", "Gemini Neon · agy"]);
    expect(defaultChoices(undefined)).toEqual([]);
  });

  it("says the default by name, by id when it isn't listed, or the server's own", () => {
    expect(defaultLine(page, { instanceId: "acp", model: "gemini-pro-orchestrator-neon" })).toBe("Gemini Neon · agy");
    expect(defaultLine(page, { instanceId: "gone", model: "claude-haiku-5-5" })).toBe("claude-haiku-5-5");
    expect(defaultLine(page, null)).toBe("The server's first model");
  });
});

describe("canonical provider/compute composition", () => {
  const providersPage: ProvidersPage = {
    descriptors: [],
    ceiling: "auto",
    instances: [
      {
        id: "primary",
        driver: "claude",
        continuationFamily: "claude",
        device: "pc",
        label: "Personal Claude",
        initials: "PC",
        enabled: true,
        health: { installed: true, auth: "authenticated" },
        source: "runner",
        available: true,
        models: [
          {
            id: "claude-sonnet-5-5",
            name: "Claude Sonnet 5.5",
            shortName: "Sonnet 5.5",
            isDefault: true,
            options: [
              {
                kind: "select",
                id: "effort",
                label: "Effort",
                role: "reasoning",
                choices: [
                  { value: "low", label: "Low" },
                  { value: "high", label: "High" },
                ],
                default: "high",
              },
            ],
          },
        ],
        modeChoices: [
          { mode: "supervised", label: "Ask first", allowed: true },
          { mode: "auto", label: "Auto", allowed: true },
          { mode: "full", label: "Full", allowed: false, reason: "Above ceiling" },
        ],
      },
      {
        id: "acp",
        driver: "acp",
        continuationFamily: "acp:acp",
        device: "pc",
        label: "Gemini",
        initials: "GA",
        enabled: true,
        health: { installed: true, auth: "authenticated" },
        source: "runner",
        available: true,
        models: [
          {
            id: "gemini-4-neon",
            name: "Gemini 4 Neon",
            shortName: "4 Neon",
            isDefault: true,
            options: [
              {
                kind: "select",
                id: "effort",
                label: "Thinking level",
                role: "reasoning",
                choices: [
                  { value: "low", label: "Low" },
                  { value: "medium", label: "Medium" },
                  { value: "high", label: "High" },
                ],
                default: "medium",
              },
            ],
          },
        ],
        modeChoices: [{ mode: "supervised", label: "Ask first", allowed: true }],
      },
    ],
  };

  it("composes PickerPage with unfolded ACP level, clamped mode, and filtered favorites", () => {
    const composed = composePickerPage({
      providers: providersPage,
      preferences: {
        favorites: [
          { instanceId: "acp", model: "gemini-4-neon" },
          { instanceId: "missing", model: "x" },
          { instanceId: "acp", model: "gemini-4-neon" },
        ],
        modelOrder: { primary: ["claude-sonnet-5-5"] },
        hiddenModels: [],
      },
      brain: {
        agentId: "main",
        primary: {
          device: "pc",
          instanceId: "acp",
          driver: "acp",
          continuationFamily: "acp:acp",
          model: "gemini-4-neon-high",
          costClass: "included_quota",
          supportsNativeSwarm: false,
          supportsGuardedGate: true,
        },
        options: {},
        mode: "full",
      },
    });
    expect(composed?.ceiling).toBe("auto");
    expect(composed?.favorites).toEqual([{ instanceId: "acp", model: "gemini-4-neon" }]);
    expect(composed?.selection).toEqual({
      instanceId: "acp",
      model: "gemini-4-neon",
      options: [{ id: "effort", value: "high" }],
      mode: "supervised",
    });
  });

  it("builds AgentBrainWrite preserving policyId while omitting work fields and resolves roomAgentId", () => {
    const write = buildBrainWriteForSelection({
      selection: { instanceId: "primary", model: "claude-sonnet-5-5", options: [{ id: "effort", value: "low" }], mode: "auto" },
      providers: providersPage,
      brain: { agentId: "ops", policyId: "coding-fallback", options: {} },
    });
    expect(write).toEqual({
      primary: {
        device: "pc",
        instanceId: "primary",
        driver: "claude",
        continuationFamily: "claude",
        model: "claude-sonnet-5-5",
        options: { effort: "low" },
        costClass: "included_quota",
        supportsNativeSwarm: true,
        supportsGuardedGate: true,
      },
      policyId: "coding-fallback",
      options: { effort: "low" },
      mode: "auto",
    });
    const fakeState = {
      agents: [{ id: "ops", dmRoomId: 9 }],
      rooms: [{ id: 12, agents: [{ agent: "research" }] }],
    } as unknown as OpenSecondState;
    expect(roomAgentId(fakeState, 9)).toBe("ops");
    expect(roomAgentId(fakeState, 12)).toBe("research");
    expect(roomAgentId(fakeState, 99)).toBe("main");
  });
});
