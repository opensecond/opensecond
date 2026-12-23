import type { AgentBrainView, AgentBrainWrite, ComputeTargetDto, PickerInstance, PickerModel } from "@/api";
import type { BrandId } from "@/features/apps/logos/brandMarks";

/** Which of an agent's two model roles is being displayed or edited. */
export type AgentModelRole = "primary" | "work";

export const ROLE_COPY: Readonly<Record<AgentModelRole, { title: string; subtitle: string; pickerSubtitle: string }>> = {
  primary: {
    title: "Chat & Orchestration",
    subtitle: "Answers you, triages events & dispatches tasks",
    pickerSubtitle: "Answers you, triages events & dispatches tasks.",
  },
  work: {
    title: "Threads & Deep Work",
    subtitle: "Coding sessions & background task runs",
    pickerSubtitle: "Runs coding sessions & background task runs.",
  },
};

export const THINKING_OPTION_ID = "effort";

const THINKING_LEVEL_WORDS: Readonly<Record<string, string>> = {
  minimal: "Minimal",
  low: "Low",
  medium: "Medium",
  high: "High",
  xhigh: "Extra",
  max: "Max",
};

const KNOWN_LEVEL_SUFFIXES = ["minimal", "xhigh", "medium", "high", "low"] as const;

export interface ThinkingChoice {
  value: string;
  label: string;
}

export interface EngineGroupModel {
  model: PickerModel;
  instance: PickerInstance;
  thinkingChoices: ThinkingChoice[];
  defaultThinking: string | null;
}

export interface EngineGroup {
  key: string;
  driver: string;
  label: string;
  brand: BrandId | null;
  devices: string[];
  deviceSummary: string;
  models: EngineGroupModel[];
}

export interface RoleSummary {
  summary: string;
  modelName: string;
  thinkingLabel: string | null;
  baseModelId: string | null;
  thinkingLevel: string | null;
  brand: BrandId | null;
  engineLabel: string | null;
  isDefaultPolicy: boolean;
}

/** Brand logo id for a compute driver. */
export function brandForDriver(driver?: string | null): BrandId | null {
  switch ((driver ?? "").toLowerCase()) {
    case "acp":
    case "agy":
      return "antigravity";
    case "claude":
      return "claude";
    case "codex":
      return "openai";
    case "http":
      return "openrouter";
    default:
      return null;
  }
}

/** Display name for a compute driver group heading. */
export function engineNameForDriver(driver?: string | null): string {
  switch ((driver ?? "").toLowerCase()) {
    case "acp":
    case "agy":
      return "Antigravity";
    case "claude":
      return "Claude Code";
    case "codex":
      return "Codex";
    case "opencode":
      return "OpenCode";
    case "http":
      return "API Provider";
    default:
      return driver?.trim() || "Engine";
  }
}

/** Splits an ACP model id into its base model id and thinking level suffix when present. */
export function splitModelLevel(modelId: string): { baseId: string; level: string | null } {
  for (const level of KNOWN_LEVEL_SUFFIXES) {
    const suffix = `-${level}`;
    if (modelId.endsWith(suffix) && modelId.length > suffix.length) {
      return { baseId: modelId.slice(0, -suffix.length), level };
    }
  }
  return { baseId: modelId, level: null };
}

/** Human-readable name from a model id when no picker descriptor is loaded. */
export function formatModelName(modelId: string): string {
  const clean = modelId.split("[")[0] ?? modelId;
  if (clean.startsWith("gemini-pro-orchestrator-")) {
    const variant = clean.slice("gemini-pro-orchestrator-".length);
    return `Orchestrator (${titleWord(variant)})`;
  }
  const parts = clean.split("-").filter(Boolean);
  const words: string[] = [];
  for (let i = 0; i < parts.length; i += 1) {
    const cur = parts[i]!;
    const next = parts[i + 1];
    if (/^\d+$/.test(cur) && next && /^\d{1,2}$/.test(next)) {
      words.push(`${cur}.${next}`);
      i += 1;
    } else {
      words.push(titleWord(cur));
    }
  }
  return words.join(" ");
}

/** Human-readable label for a thinking/effort level value. */
export function thinkingLabelFor(value?: string | null): string | null {
  if (!value) return null;
  const key = value.trim().toLowerCase();
  if (!key) return null;
  return THINKING_LEVEL_WORDS[key] ?? titleWord(key);
}

/** Extracts selectable thinking/effort choices from a picker model descriptor. */
export function thinkingChoicesForModel(model: PickerModel): { choices: ThinkingChoice[]; defaultLevel: string | null } {
  const spec = (model.options ?? []).find((opt) => opt.kind === "select" && (opt.role === "reasoning" || opt.id === THINKING_OPTION_ID));
  if (!spec?.choices || spec.choices.length === 0) return { choices: [], defaultLevel: null };
  return {
    choices: spec.choices.map((c) => ({ value: c.value, label: c.label })),
    defaultLevel: spec.default ?? spec.choices[0]?.value ?? null,
  };
}

/** Groups connected picker instances by engine/driver for the role model picker sub-sheet. */
export function groupPickerEngines(instances: readonly PickerInstance[]): EngineGroup[] {
  const groups = new Map<string, EngineGroup>();
  const seenModels = new Map<string, Set<string>>();

  for (const instance of instances) {
    const key = instance.driver.toLowerCase();
    let group = groups.get(key);
    if (!group) {
      group = {
        key,
        driver: instance.driver,
        label: engineNameForDriver(instance.driver),
        brand: brandForDriver(instance.driver),
        devices: [],
        deviceSummary: "",
        models: [],
      };
      groups.set(key, group);
      seenModels.set(key, new Set());
    }
    const devLabel = titleDevice(instance.device);
    if (devLabel && !group.devices.includes(devLabel)) {
      group.devices.push(devLabel);
    }
    const seen = seenModels.get(key)!;
    for (const model of instance.models) {
      if (seen.has(model.id)) continue;
      seen.add(model.id);
      const { choices, defaultLevel } = thinkingChoicesForModel(model);
      group.models.push({
        model,
        instance,
        thinkingChoices: choices,
        defaultThinking: defaultLevel,
      });
    }
  }

  for (const group of groups.values()) {
    group.deviceSummary = formatDeviceList(group.devices);
  }
  return Array.from(groups.values());
}

/** Resolves display metadata for one role (`primary` or `work`) on an agent brain view. */
export function parseRoleSelection(
  target: ComputeTargetDto | null | undefined,
  options: Record<string, string> | null | undefined,
  instances: readonly PickerInstance[],
): RoleSummary {
  if (!target) {
    return {
      summary: "Space default",
      modelName: "Space default",
      thinkingLabel: null,
      baseModelId: null,
      thinkingLevel: null,
      brand: null,
      engineLabel: null,
      isDefaultPolicy: true,
    };
  }
  const { baseId, level: suffixLevel } = splitModelLevel(target.model);
  const explicitLevel = options?.[THINKING_OPTION_ID] ?? target.options?.[THINKING_OPTION_ID] ?? suffixLevel;
  const matchedModel = instances
    .filter((i) => i.driver.toLowerCase() === target.driver.toLowerCase())
    .flatMap((i) => i.models)
    .find((m) => m.id === target.model || m.id === baseId);
  const modelName = matchedModel?.name ?? formatModelName(baseId);
  const resolvedLevel = explicitLevel ?? (matchedModel ? thinkingChoicesForModel(matchedModel).defaultLevel : null);
  const thinkingLabel = matchedModel && thinkingChoicesForModel(matchedModel).choices.length === 0 ? null : thinkingLabelFor(resolvedLevel);
  return {
    summary: thinkingLabel ? `${modelName} · ${thinkingLabel}` : modelName,
    modelName,
    thinkingLabel,
    baseModelId: matchedModel?.id ?? baseId,
    thinkingLevel: resolvedLevel,
    brand: brandForDriver(target.driver),
    engineLabel: engineNameForDriver(target.driver),
    isDefaultPolicy: false,
  };
}

/** Builds a full `AgentBrainWrite` updating one role while preserving the other role and toggles. */
export function buildRoleBrainWrite(
  current: AgentBrainView,
  role: AgentModelRole,
  picked: { instance: PickerInstance; modelId: string; thinkingLevel?: string | null },
): AgentBrainWrite {
  const nextOptions: Record<string, string> = {};
  if (picked.thinkingLevel) nextOptions[THINKING_OPTION_ID] = picked.thinkingLevel;
  const rawDriver = picked.instance.driver.toLowerCase();
  const driver: ComputeTargetDto["driver"] =
    rawDriver === "claude" || rawDriver === "acp" || rawDriver === "codex" || rawDriver === "opencode" ? rawDriver : "http";
  const nextTarget: ComputeTargetDto = {
    device: picked.instance.device,
    instanceId: picked.instance.id,
    driver,
    continuationFamily: driver === "claude" ? "claude" : `${driver}:${picked.instance.id}`,
    model: picked.modelId,
    options: nextOptions,
    costClass: "included_quota",
    supportsNativeSwarm: driver === "claude",
    supportsGuardedGate: true,
  };

  if (role === "primary") {
    return {
      primary: nextTarget,
      policyId: current.policyId ?? null,
      options: nextOptions,
      mode: current.mode ?? null,
    };
  }
  return {
    primary: current.primary ?? null,
    policyId: current.policyId ?? null,
    options: current.options ?? {},
    work: nextTarget,
    workOptions: nextOptions,
    mode: current.mode ?? null,
  };
}

function titleWord(word: string): string {
  if (!word) return "";
  return word.charAt(0).toUpperCase() + word.slice(1);
}

function titleDevice(device: string): string {
  const clean = device.trim();
  if (!clean) return "";
  if (clean.includes(" ")) return clean;
  return clean
    .split(/[-_]+/)
    .filter(Boolean)
    .map((part) => (part.toLowerCase() === "mac" ? "Mac" : titleWord(part)))
    .join(" ");
}

function formatDeviceList(devices: readonly string[]): string {
  if (devices.length === 0) return "";
  if (devices.length === 1) return devices[0]!;
  if (devices.length === 2) return `${devices[0]} & ${devices[1]}`;
  return `${devices.slice(0, -1).join(", ")} & ${devices[devices.length - 1]}`;
}
