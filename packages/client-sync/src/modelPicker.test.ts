import { describe, expect, it } from "vitest";
import * as clientSync from "./index";
import {
  ADD_MODELS_PATHS,
  EFFORT_LEVELS,
  evaluateDeviceFollowsModel,
  formatDeviceLiveness,
  normalizeEffortLevel,
  parseNewThreadDraftPrefs,
  providerFamilyLabel,
  providerFamilyOf,
  searchPickerModels,
  serializeNewThreadDraftPrefs,
  visibleProviderFamilies,
  type PickerInstanceLike,
} from "./modelPicker";

describe("modelPicker", () => {
  it("re-exports constants and helpers from the package barrel", () => {
    expect(clientSync.EFFORT_LEVELS).toBe(EFFORT_LEVELS);
    expect(clientSync.ADD_MODELS_PATHS).toBe(ADD_MODELS_PATHS);
    expect(clientSync.providerFamilyOf).toBe(providerFamilyOf);
    expect(clientSync.providerFamilyLabel).toBe(providerFamilyLabel);
    expect(clientSync.visibleProviderFamilies).toBe(visibleProviderFamilies);
    expect(clientSync.normalizeEffortLevel).toBe(normalizeEffortLevel);
    expect(clientSync.searchPickerModels).toBe(searchPickerModels);
    expect(clientSync.evaluateDeviceFollowsModel).toBe(evaluateDeviceFollowsModel);
    expect(clientSync.formatDeviceLiveness).toBe(formatDeviceLiveness);
    expect(clientSync.parseNewThreadDraftPrefs).toBe(parseNewThreadDraftPrefs);
    expect(clientSync.serializeNewThreadDraftPrefs).toBe(serializeNewThreadDraftPrefs);
  });

  it("exposes expected effort levels and add-models paths metadata", () => {
    expect(EFFORT_LEVELS.map((e) => e.id)).toEqual(["low", "medium", "high", "xhigh", "max"]);
    expect(ADD_MODELS_PATHS.map((p) => p.id)).toEqual(["sign_in", "api_key", "local_device", "custom_server"]);
  });

  it("classifies provider families accurately including local Ollama and OpenRouter", () => {
    expect(providerFamilyOf({ id: "local-1", driver: "acp", config: { base_url: "http://localhost:11434/v1" } })).toBe("ollama");
    expect(providerFamilyOf({ id: "local-2", config: { baseUrl: "http://127.0.0.1:11434" } })).toBe("ollama");
    expect(providerFamilyOf({ id: "local-3", config: { endpoint: "https://box.local:11434/api" } })).toBe("ollama");
    expect(providerFamilyOf({ id: "my-ollama", label: "Home GPU" })).toBe("ollama");
    expect(providerFamilyOf({ id: "custom", label: "Ollama on MacBook", driver: "codex" })).toBe("ollama");

    expect(providerFamilyOf({ id: "or-main", driver: "claude", config: { baseUrl: "https://openrouter.ai/api/v1" } })).toBe("openrouter");
    expect(providerFamilyOf({ id: "custom-or", label: "OpenRouter Team" })).toBe("openrouter");

    expect(providerFamilyOf({ id: "c1", driver: "claude" })).toBe("claude");
    expect(providerFamilyOf({ id: "p1", label: "Anthropic Prod" })).toBe("claude");
    expect(providerFamilyOf({ id: "p2", models: [{ id: "claude-sonnet-4" }] })).toBe("claude");

    expect(providerFamilyOf({ id: "x1", driver: "codex" })).toBe("openai");
    expect(providerFamilyOf({ id: "x2", label: "OpenAI Key" })).toBe("openai");
    expect(providerFamilyOf({ id: "x3", models: [{ id: "gpt-5.4" }] })).toBe("openai");
    expect(providerFamilyOf({ id: "x4", models: [{ id: "o1-preview" }] })).toBe("openai");
    expect(providerFamilyOf({ id: "x5", models: [{ id: "o3-mini" }] })).toBe("openai");
    expect(providerFamilyOf({ id: "x6", models: [{ id: "o4-mini" }] })).toBe("openai");

    expect(providerFamilyOf({ id: "g1", driver: "acp" })).toBe("gemini");
    expect(providerFamilyOf({ id: "g2", label: "Google Vertex" })).toBe("gemini");
    expect(providerFamilyOf({ id: "g3", models: [{ id: "gemini-2.5-pro" }] })).toBe("gemini");

    expect(providerFamilyOf({ id: "custom-http", label: "Internal Proxy", models: [{ id: "my-model-foo1" }] })).toBe("other");
  });

  it("maps provider family labels canonically", () => {
    expect(providerFamilyLabel("claude")).toBe("Claude");
    expect(providerFamilyLabel("openai")).toBe("OpenAI");
    expect(providerFamilyLabel("gemini")).toBe("Gemini");
    expect(providerFamilyLabel("openrouter")).toBe("OpenRouter");
    expect(providerFamilyLabel("ollama")).toBe("Ollama");
    expect(providerFamilyLabel("other")).toBe("Other");
  });

  it("applies progressive disclosure for visibleProviderFamilies", () => {
    const instances: PickerInstanceLike[] = [
      { id: "ollama-mac", driver: "acp", config: { endpoint: "http://localhost:11434" }, enabled: true },
      { id: "disabled-openai", driver: "codex", enabled: false },
      { id: "custom-1", label: "Internal", enabled: true },
      { id: "claude-1", driver: "claude", enabled: true },
      { id: "claude-2", driver: "claude" },
    ];

    expect(visibleProviderFamilies(instances)).toEqual(["claude", "ollama", "other"]);
    expect(visibleProviderFamilies([])).toEqual([]);
  });

  it("normalizes effort level strings case-insensitively", () => {
    expect(normalizeEffortLevel("low")).toBe("low");
    expect(normalizeEffortLevel(" LOW ")).toBe("low");
    expect(normalizeEffortLevel("medium")).toBe("medium");
    expect(normalizeEffortLevel("Med")).toBe("medium");
    expect(normalizeEffortLevel("HIGH")).toBe("high");
    expect(normalizeEffortLevel("xhigh")).toBe("xhigh");
    expect(normalizeEffortLevel("extra_high")).toBe("xhigh");
    expect(normalizeEffortLevel("extra-high")).toBe("xhigh");
    expect(normalizeEffortLevel("Extra High")).toBe("xhigh");
    expect(normalizeEffortLevel("max")).toBe("max");

    expect(normalizeEffortLevel("ultra")).toBeNull();
    expect(normalizeEffortLevel("")).toBeNull();
    expect(normalizeEffortLevel(null)).toBeNull();
    expect(normalizeEffortLevel(undefined)).toBeNull();
  });

  it("supports family filtering when empty and true cross-source search when querying", () => {
    const instances = [
      {
        id: "claude-cloud",
        driver: "claude",
        label: "Claude Max",
        device: "server",
        enabled: true,
        models: [
          { id: "claude-sonnet-4", label: "Sonnet 4", shortName: "Sonnet" },
          { id: "claude-opus-4", label: "Opus 4", shortName: "Opus" },
        ],
      },
      {
        id: "openai-cloud",
        driver: "codex",
        label: "ChatGPT",
        device: null,
        enabled: true,
        models: [{ id: "gpt-5.4", label: "GPT-5.4", shortName: "5.4" }],
      },
      {
        id: "ollama-macbook",
        driver: "acp",
        label: "Ollama Local",
        device: "MacBook Pro",
        enabled: true,
        config: { baseUrl: "http://localhost:11434" },
        models: [{ id: "qwen3:32b", label: "Qwen 3 32B", shortName: "Qwen 3" }],
      },
      {
        id: "disabled-gemini",
        driver: "acp",
        label: "Gemini Disabled",
        enabled: false,
        models: [{ id: "gemini-2.5-pro", label: "Gemini 2.5 Pro" }],
      },
    ];

    // Empty query respects familyFilter and skips disabled instances
    expect(searchPickerModels(instances, "", "claude").map((h) => h.model.id)).toEqual(["claude-sonnet-4", "claude-opus-4"]);
    expect(searchPickerModels(instances, "   ", "all").map((h) => h.model.id)).toEqual([
      "claude-sonnet-4",
      "claude-opus-4",
      "gpt-5.4",
      "qwen3:32b",
    ]);
    expect(searchPickerModels(instances, "").every((h) => h.instance.id !== "disabled-gemini")).toBe(true);

    // Non-empty query ignores familyFilter and searches across all enabled sources
    const ollamaHits = searchPickerModels(instances, "qwen macbook", "claude");
    expect(ollamaHits).toHaveLength(1);
    expect(ollamaHits[0]).toMatchObject({
      family: "ollama",
      deviceLabel: "MacBook Pro",
      model: { id: "qwen3:32b" },
    });

    // Matches "cloud" for both device === "server" and unset device
    const cloudHits = searchPickerModels(instances, "cloud", "ollama");
    expect(cloudHits.map((h) => `${h.model.id}@${h.deviceLabel}`)).toEqual([
      "claude-sonnet-4@Cloud",
      "claude-opus-4@Cloud",
      "gpt-5.4@Cloud",
    ]);

    // Matches family label and shortName
    expect(searchPickerModels(instances, "openai 5.4").map((h) => h.model.id)).toEqual(["gpt-5.4"]);
    expect(searchPickerModels(instances, "gemini")).toEqual([]);
  });

  it("evaluates device-follows-model silently on new threads and confirms on running threads", () => {
    expect(evaluateDeviceFollowsModel("server", null, true)).toEqual({ action: "none" });
    expect(evaluateDeviceFollowsModel(undefined, "server", false)).toEqual({ action: "none" });
    expect(evaluateDeviceFollowsModel("", "", true)).toEqual({ action: "none" });
    expect(evaluateDeviceFollowsModel("MacBook", " MacBook ", true)).toEqual({ action: "none" });

    expect(evaluateDeviceFollowsModel("server", "MacBook", false)).toEqual({
      action: "switch_silent",
      nextDevice: "MacBook",
    });
    expect(evaluateDeviceFollowsModel("MacBook", null, false)).toEqual({
      action: "switch_silent",
      nextDevice: "server",
    });

    expect(evaluateDeviceFollowsModel("server", "Office PC", true)).toEqual({
      action: "confirm_move",
      fromDevice: "server",
      toDevice: "Office PC",
    });
    expect(evaluateDeviceFollowsModel("Office PC", "server", true)).toEqual({
      action: "confirm_move",
      fromDevice: "Office PC",
      toDevice: "server",
    });
  });

  it("formats device liveness labels concisely", () => {
    expect(formatDeviceLiveness(false, "2m ago", true)).toBe("Always on");
    expect(formatDeviceLiveness(null, null, true)).toBe("Always on");
    expect(formatDeviceLiveness(true, null)).toBe("On now");
    expect(formatDeviceLiveness(false, "2m ago")).toBe("Off · 2m ago");
    expect(formatDeviceLiveness(false, "since 3pm")).toBe("Off since 3pm");
    expect(formatDeviceLiveness(false, "Since Tuesday")).toBe("Off Since Tuesday");
    expect(formatDeviceLiveness(false, "   ")).toBe("Offline");
    expect(formatDeviceLiveness(false, null)).toBe("Offline");
    expect(formatDeviceLiveness(null, null)).toBe("Checking...");
    expect(formatDeviceLiveness(undefined, undefined)).toBe("Checking...");
  });

  it("round-trips and safely parses new-thread draft preferences", () => {
    const serialized = serializeNewThreadDraftPrefs({
      projectPath: "/repo/calico",
      deviceId: "MacBook",
      worktree: true,
    });
    expect(parseNewThreadDraftPrefs(serialized)).toEqual({
      projectPath: "/repo/calico",
      deviceId: "MacBook",
      worktree: true,
    });

    expect(parseNewThreadDraftPrefs(null)).toEqual({ projectPath: null, deviceId: null, worktree: false });
    expect(parseNewThreadDraftPrefs(undefined)).toEqual({ projectPath: null, deviceId: null, worktree: false });
    expect(parseNewThreadDraftPrefs("")).toEqual({ projectPath: null, deviceId: null, worktree: false });
    expect(parseNewThreadDraftPrefs("{bad json")).toEqual({ projectPath: null, deviceId: null, worktree: false });
    expect(parseNewThreadDraftPrefs("[]")).toEqual({ projectPath: null, deviceId: null, worktree: false });
    expect(parseNewThreadDraftPrefs("42")).toEqual({ projectPath: null, deviceId: null, worktree: false });
    expect(parseNewThreadDraftPrefs(JSON.stringify({ projectPath: "  ", deviceId: 123, worktree: "yes" }))).toEqual({
      projectPath: null,
      deviceId: null,
      worktree: false,
    });
  });
});
