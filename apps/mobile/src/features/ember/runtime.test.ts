import { describe, expect, it } from "vitest";
import type { PickerInstance, PickerPage, PoolsPage, ProviderInstance, ProvidersPage } from "@/api";
import { formatLimitedUntil, formatResetTime, meterFillColor, resolveActiveRuntime, summarizeRuntime } from "./runtime";

function makeInstance(over: Partial<ProviderInstance> & Pick<ProviderInstance, "id" | "driver" | "label">): ProviderInstance {
  return {
    device: "server",
    initials: over.label.slice(0, 2).toUpperCase(),
    enabled: true,
    health: { installed: true, auth: "authenticated" },
    source: "runner",
    ...over,
  };
}

function claudePickerInstance(overrides: Partial<PickerInstance> = {}): PickerInstance {
  return {
    id: "claude-max-2",
    driver: "claude",
    device: "server",
    label: "Max 2",
    initials: "M2",
    auth: "authenticated",
    available: true,
    models: [{ id: "claude-opus-5-5", name: "Claude Opus 5.5", shortName: "Opus 5.5", isDefault: true }],
    modes: [{ mode: "auto", label: "Auto", allowed: true }],
    ...overrides,
  };
}

function geminiPickerInstance(overrides: Partial<PickerInstance> = {}): PickerInstance {
  return {
    id: "gemini-acp",
    driver: "acp",
    device: "server",
    label: "Google AI Ultra",
    initials: "GU",
    auth: "authenticated",
    available: true,
    models: [{ id: "gemini-pro-orchestrator-neon", name: "Gemini Neon", shortName: "Neon", isDefault: true }],
    modes: [{ mode: "auto", label: "Auto", allowed: true }],
    ...overrides,
  };
}

describe("room runtime helpers", () => {
  it("shows stacked meters and warning/danger tones for Claude rooms", () => {
    const now = Date.parse("2026-11-30T12:00:00Z");
    const picker: PickerPage = {
      instances: [claudePickerInstance()],
      favorites: [],
      ceiling: "full",
      selection: { instanceId: "claude-max-2", model: "claude-opus-5-5", options: [] },
    };
    const providers: ProvidersPage = {
      descriptors: [
        { driver: "claude", label: "Claude", description: "", multiInstance: true, featured: true, fields: [], env: false, modes: [] },
      ],
      instances: [makeInstance({ id: "claude-max-2", driver: "claude", label: "Max 2", used5h: 82, used7d: 41 })],
    };
    const pools: PoolsPage = {
      pools: [
        {
          id: "pool-claude",
          label: "Claude Pool",
          continuationFamily: "claude_cli",
          driver: "claude",
          groups: [],
          groupsOnly: false,
          enabled: true,
          defaultCooldownSecs: 300,
          relinkOnFailover: true,
          updatedAt: "2026-11-30T12:00:00Z",
          members: [
            {
              instanceId: "claude-max-2",
              device: "server",
              label: "Max 2",
              initials: "M2",
              driver: "claude",
              order: 0,
              enabled: true,
              canWork: true,
              optIn: false,
            },
          ],
        },
      ],
    };

    const summary = summarizeRuntime(picker, providers, pools, { label: "Server", online: true, own: true }, now);
    expect(summary).not.toBeNull();
    expect(summary?.showMeters).toBe(true);
    expect(summary?.own).toBe(true);
    expect(summary?.tone).toBe("warning");
    expect(summary?.used5h).toBe(82);
    expect(summary?.used7d).toBe(41);
    expect(summary?.poolLabel).toBe("Claude Pool");
    expect(meterFillColor(82)).toBe("warning");
    expect(meterFillColor(95)).toBe("danger");
    expect(meterFillColor(28)).toBe("success");
  });

  it("never exposes usage bars for non-Claude drivers such as ACP", () => {
    const picker: PickerPage = {
      instances: [geminiPickerInstance()],
      favorites: [],
      ceiling: "full",
      selection: { instanceId: "gemini-acp", model: "gemini-pro-orchestrator-neon", options: [] },
    };
    const providers: ProvidersPage = {
      descriptors: [
        { driver: "acp", label: "Gemini ACP", description: "", multiInstance: true, featured: true, fields: [], env: false, modes: [] },
      ],
      instances: [makeInstance({ id: "gemini-acp", driver: "acp", label: "Google AI Ultra", used5h: 92, used7d: 88 })],
    };

    const active = resolveActiveRuntime(picker, providers, undefined, { label: "Server", online: true, own: false });
    expect(active?.supportsUsage).toBe(false);
    expect(active?.used5h).toBeUndefined();

    const summary = summarizeRuntime(picker, providers, undefined, { label: "Server", online: true, own: false });
    expect(summary?.showMeters).toBe(false);
    expect(summary?.used5h).toBeUndefined();
    expect(summary?.used7d).toBeUndefined();
    expect(summary?.accessibilityLabel).not.toContain("92%");
    expect(summary?.accessibilityLabel).toContain("Google AI Ultra");
  });

  it("flags cooldowns, offline pinned targets, and formats future timestamps", () => {
    const now = Date.parse("2026-11-30T12:00:00Z");
    const picker: PickerPage = {
      instances: [claudePickerInstance()],
      favorites: [],
      ceiling: "full",
      selection: { instanceId: "claude-max-2", model: "claude-opus-5-5", options: [] },
    };
    const providers: ProvidersPage = {
      descriptors: [
        { driver: "claude", label: "Claude", description: "", multiInstance: true, featured: true, fields: [], env: false, modes: [] },
      ],
      instances: [makeInstance({ id: "claude-max-2", driver: "claude", label: "Max 2", limitedUntil: "2026-11-30T12:20:00Z" })],
    };

    const limitedSummary = summarizeRuntime(
      picker,
      providers,
      undefined,
      { label: "Workstation · api", machine: "workstation", folder: "~/api", online: false, own: true },
      now,
    );
    expect(limitedSummary?.offline).toBe(true);
    expect(limitedSummary?.limited).toBe(true);
    expect(limitedSummary?.tone).toBe("danger");
    expect(formatResetTime("2026-11-30T14:30:00Z", now)).toMatch(/^resets /);
    expect(formatResetTime("2026-11-30T10:00:00Z", now)).toBe("");
    expect(formatLimitedUntil("2026-11-30T12:20:00Z", now)).toMatch(/^out until /);
    expect(formatLimitedUntil("2026-11-30T10:00:00Z", now)).toBeNull();
  });
});
