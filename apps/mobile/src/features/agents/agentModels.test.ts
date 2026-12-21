import { describe, expect, it } from "vitest";
import type { AgentBrainView, PickerInstance } from "@/api";
import { buildRoleBrainWrite, groupPickerEngines, parseRoleSelection } from "./agentModels";

const THINKING_SPEC = {
  kind: "select" as const,
  id: "effort",
  label: "Thinking level",
  role: "reasoning" as const,
  default: "medium",
  choices: [
    { value: "low", label: "Low" },
    { value: "medium", label: "Medium" },
    { value: "high", label: "High" },
    { value: "xhigh", label: "Extra" },
  ],
};

const ANTIGRAVITY_LINUX: PickerInstance = {
  id: "acp",
  driver: "acp",
  device: "linux-studio",
  label: "Antigravity",
  initials: "AG",
  auth: "subscription",
  available: true,
  models: [
    { id: "gemini-helium", name: "Gemini Helium", shortName: "Helium", isDefault: true, options: [THINKING_SPEC] },
    { id: "gemini-neon", name: "Gemini Neon", shortName: "Neon", isDefault: false, options: [THINKING_SPEC] },
    { id: "gemini-pro-orchestrator-neon", name: "Orchestrator (Neon)", shortName: "Orchestrator (Neon)", isDefault: false, options: [] },
  ],
  modes: [],
};

const ANTIGRAVITY_MAC: PickerInstance = {
  ...ANTIGRAVITY_LINUX,
  device: "mac",
};

describe("agentModels helpers", () => {
  it("groups connected instances by engine with device summary and deduplicated models", () => {
    const groups = groupPickerEngines([ANTIGRAVITY_LINUX, ANTIGRAVITY_MAC]);
    expect(groups).toHaveLength(1);
    expect(groups[0]?.label).toBe("Antigravity");
    expect(groups[0]?.brand).toBe("antigravity");
    expect(groups[0]?.deviceSummary).toBe("Linux Studio & Mac");
    expect(groups[0]?.models.map((m) => m.model.id)).toEqual(["gemini-helium", "gemini-neon", "gemini-pro-orchestrator-neon"]);
  });

  it("formats folded ACP levels and standalone orchestrator models", () => {
    const helium = parseRoleSelection(
      {
        device: "linux-studio",
        instanceId: "acp",
        driver: "acp",
        continuationFamily: "acp:acp",
        model: "gemini-helium-medium",
      },
      {},
      [ANTIGRAVITY_LINUX],
    );
    expect(helium.summary).toBe("Gemini Helium · Medium");
    expect(helium.baseModelId).toBe("gemini-helium");
    expect(helium.thinkingLevel).toBe("medium");
    expect(helium.brand).toBe("antigravity");

    const neon = parseRoleSelection(
      {
        device: "linux-studio",
        instanceId: "acp",
        driver: "acp",
        continuationFamily: "acp:acp",
        model: "gemini-neon",
      },
      { effort: "high" },
      [ANTIGRAVITY_LINUX],
    );
    expect(neon.summary).toBe("Gemini Neon · High");

    const orch = parseRoleSelection(
      {
        device: "linux-studio",
        instanceId: "acp",
        driver: "acp",
        continuationFamily: "acp:acp",
        model: "gemini-pro-orchestrator-neon",
      },
      {},
      [ANTIGRAVITY_LINUX],
    );
    expect(orch.summary).toBe("Orchestrator (Neon)");
    expect(orch.thinkingLevel).toBeNull();
  });

  it("updates one role without clobbering the other role or toggles", () => {
    const current: AgentBrainView = {
      agentId: "main",
      primary: {
        device: "linux-studio",
        instanceId: "acp",
        driver: "acp",
        continuationFamily: "acp:acp",
        model: "gemini-helium",
      },
      options: { effort: "medium" },
      work: {
        device: "linux-studio",
        instanceId: "acp",
        driver: "acp",
        continuationFamily: "acp:acp",
        model: "gemini-neon",
      },
      workOptions: { effort: "high" },
      lowEffortEvents: true,
      strictProvider: true,
      policyId: "p-1",
    };

    const nextPrimary = buildRoleBrainWrite(current, "primary", {
      instance: ANTIGRAVITY_LINUX,
      modelId: "gemini-helium",
      thinkingLevel: "low",
    });
    expect(nextPrimary.options).toEqual({ effort: "low" });
    expect(nextPrimary.work).toBeUndefined();
    expect(nextPrimary.lowEffortEvents).toBeUndefined();
    expect(nextPrimary.strictProvider).toBeUndefined();

    const nextWork = buildRoleBrainWrite(current, "work", {
      instance: ANTIGRAVITY_LINUX,
      modelId: "gemini-neon",
      thinkingLevel: "xhigh",
    });
    expect(nextWork.work?.model).toBe("gemini-neon");
    expect(nextWork.workOptions).toEqual({ effort: "xhigh" });
    expect(nextWork.primary?.model).toBe("gemini-helium");
    expect(nextWork.options).toEqual({ effort: "medium" });
  });
});
