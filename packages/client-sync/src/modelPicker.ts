export type ProviderFamily = "claude" | "openai" | "gemini" | "openrouter" | "ollama" | "other";

export type EffortLevel = "low" | "medium" | "high" | "xhigh" | "max";

export interface EffortSpec {
  id: EffortLevel;
  label: string;
  shortLabel: string;
}

export const EFFORT_LEVELS: readonly EffortSpec[] = [
  { id: "low", label: "Low", shortLabel: "Low" },
  { id: "medium", label: "Medium", shortLabel: "Med" },
  { id: "high", label: "High", shortLabel: "High" },
  { id: "xhigh", label: "Extra high", shortLabel: "XHigh" },
  { id: "max", label: "Max", shortLabel: "Max" },
];

export interface PickerInstanceLike {
  id: string;
  driver?: string | null;
  device?: string | null;
  label?: string | null;
  enabled?: boolean | null;
  available?: boolean | null;
  config?: Record<string, unknown> | null;
  models?: readonly PickerModelLike[] | null;
}

export interface PickerModelLike {
  id: string;
  label?: string | null;
  shortName?: string | null;
  description?: string | null;
}

export interface SearchModelHit<I extends PickerInstanceLike = PickerInstanceLike, M extends PickerModelLike = PickerModelLike> {
  instance: I;
  model: M;
  family: ProviderFamily;
  deviceLabel: string;
}

export type DeviceFollowsModelOutcome =
  { action: "none" } | { action: "switch_silent"; nextDevice: string } | { action: "confirm_move"; fromDevice: string; toDevice: string };

export type AddModelsPathId = "sign_in" | "api_key" | "local_device" | "custom_server";

export interface AddModelsPath {
  id: AddModelsPathId;
  title: string;
  subtitle: string;
  providers: readonly string[];
}

export const ADD_MODELS_PATHS: readonly AddModelsPath[] = [
  {
    id: "sign_in",
    title: "Sign in",
    subtitle: "Connect your Claude, ChatGPT / Codex, or Gemini account.",
    providers: ["Claude", "OpenAI", "Gemini"],
  },
  {
    id: "api_key",
    title: "Paste a key",
    subtitle: "Use an Anthropic, OpenAI, Gemini, or OpenRouter API key.",
    providers: ["Anthropic", "OpenAI", "OpenRouter"],
  },
  {
    id: "local_device",
    title: "Run on a device",
    subtitle: "Auto-discover local Ollama models running on your Mac or Linux machine.",
    providers: ["Ollama"],
  },
  {
    id: "custom_server",
    title: "Your own server",
    subtitle: "Point at any Anthropic- or OpenAI-compatible endpoint.",
    providers: ["Custom HTTP"],
  },
];

export interface NewThreadDraftPrefs {
  projectPath: string | null;
  deviceId: string | null;
  worktree: boolean;
}

const CANONICAL_FAMILY_ORDER: readonly ProviderFamily[] = ["claude", "openai", "gemini", "openrouter", "ollama", "other"];

const OPENAI_SHORT_MODEL_RE = /(?:^|[^a-z0-9])o[134](?:$|[^a-z0-9])/;

function lowerString(value: unknown): string {
  return typeof value === "string" ? value.trim().toLowerCase() : "";
}

function normalizeDeviceId(device: string | null | undefined): string {
  const trimmed = typeof device === "string" ? device.trim() : "";
  return trimmed.length === 0 || trimmed === "server" ? "server" : trimmed;
}

function defaultDraftPrefs(): NewThreadDraftPrefs {
  return { projectPath: null, deviceId: null, worktree: false };
}

/** Classifies a provider instance into its canonical {@link ProviderFamily}. */
export function providerFamilyOf(instance: PickerInstanceLike): ProviderFamily {
  const config = instance.config ?? null;
  const endpoint = lowerString(config?.endpoint);
  const baseUrlSnake = lowerString(config?.base_url);
  const baseUrlCamel = lowerString(config?.baseUrl);
  const id = lowerString(instance.id);
  const label = lowerString(instance.label);
  const driver = lowerString(instance.driver);
  const firstModelId = lowerString(instance.models?.[0]?.id);

  const urlFields = [endpoint, baseUrlSnake, baseUrlCamel].filter((v) => v.length > 0);
  const urlText = urlFields.join(" ");
  const identityText = [id, label, driver, ...urlFields].filter((v) => v.length > 0).join(" ");
  const fullText = firstModelId.length > 0 ? `${identityText} ${firstModelId}` : identityText;

  if (identityText.includes("ollama") || urlText.includes(":11434")) return "ollama";
  if (identityText.includes("openrouter")) return "openrouter";
  if (driver === "claude" || fullText.includes("anthropic") || fullText.includes("claude")) return "claude";
  if (driver === "codex" || fullText.includes("openai") || fullText.includes("gpt-") || OPENAI_SHORT_MODEL_RE.test(fullText)) {
    return "openai";
  }
  if (driver === "acp" || fullText.includes("gemini") || fullText.includes("google")) return "gemini";
  return "other";
}

/** Returns the human-readable display label for a {@link ProviderFamily}. */
export function providerFamilyLabel(family: ProviderFamily): string {
  switch (family) {
    case "claude":
      return "Claude";
    case "openai":
      return "OpenAI";
    case "gemini":
      return "Gemini";
    case "openrouter":
      return "OpenRouter";
    case "ollama":
      return "Ollama";
    case "other":
      return "Other";
  }
}

/** Returns only the provider families present among enabled instances, in canonical order. */
export function visibleProviderFamilies(instances: readonly PickerInstanceLike[]): ProviderFamily[] {
  const present = new Set<ProviderFamily>();
  for (const instance of instances) {
    if (instance.enabled === false) continue;
    present.add(providerFamilyOf(instance));
  }
  return CANONICAL_FAMILY_ORDER.filter((family) => present.has(family));
}

/** Normalizes a raw effort string into a canonical {@link EffortLevel}, or `null` when unrecognized. */
export function normalizeEffortLevel(raw: string | null | undefined): EffortLevel | null {
  if (typeof raw !== "string") return null;
  const normalized = raw.trim().toLowerCase();
  switch (normalized) {
    case "low":
      return "low";
    case "medium":
    case "med":
      return "medium";
    case "high":
      return "high";
    case "xhigh":
    case "extra_high":
    case "extra-high":
    case "extra high":
      return "xhigh";
    case "max":
      return "max";
    default:
      return null;
  }
}

/**
 * Lists or searches models across enabled provider instances.
 * When `query` is non-empty, searches across all enabled instances regardless of `familyFilter`.
 * When `query` is empty, respects `familyFilter` (unless omitted or `"all"`).
 */
export function searchPickerModels<
  I extends PickerInstanceLike,
  M extends PickerModelLike = NonNullable<I["models"]> extends readonly (infer U extends PickerModelLike)[] ? U : PickerModelLike,
>(instances: readonly I[], query: string, familyFilter?: ProviderFamily | "all" | null): SearchModelHit<I, M>[] {
  const trimmedQuery = query.trim().toLowerCase();
  const tokens = trimmedQuery.length > 0 ? trimmedQuery.split(/\s+/).filter((token) => token.length > 0) : [];
  const hits: SearchModelHit<I, M>[] = [];

  for (const instance of instances) {
    if (instance.enabled === false) continue;
    const models = instance.models;
    if (!models || models.length === 0) continue;

    const family = providerFamilyOf(instance);
    if (tokens.length === 0 && familyFilter && familyFilter !== "all" && family !== familyFilter) {
      continue;
    }

    const rawDevice = typeof instance.device === "string" ? instance.device.trim() : "";
    const isCloud = rawDevice.length === 0 || rawDevice === "server";
    const deviceLabel = isCloud ? "Cloud" : rawDevice;

    if (tokens.length === 0) {
      for (const model of models) {
        hits.push({ instance, model: model as M, family, deviceLabel });
      }
      continue;
    }

    const familyLabel = providerFamilyLabel(family);
    const instanceHaystack = [instance.label ?? "", instance.id, instance.device ?? "", family, familyLabel, isCloud ? "cloud" : ""]
      .join(" ")
      .toLowerCase();

    for (const model of models) {
      const haystack = `${model.id} ${model.label ?? ""} ${model.shortName ?? ""} ${instanceHaystack}`.toLowerCase();
      if (tokens.every((token) => haystack.includes(token))) {
        hits.push({ instance, model: model as M, family, deviceLabel });
      }
    }
  }

  return hits;
}

/** Determines whether selecting a model should keep, silently switch, or confirm moving devices. */
export function evaluateDeviceFollowsModel(
  currentDevice: string | null | undefined,
  targetDevice: string | null | undefined,
  isRunningThread: boolean,
): DeviceFollowsModelOutcome {
  const current = normalizeDeviceId(currentDevice);
  const target = normalizeDeviceId(targetDevice);
  if (target === current) return { action: "none" };
  if (!isRunningThread) return { action: "switch_silent", nextDevice: target };
  return { action: "confirm_move", fromDevice: current, toDevice: target };
}

/** Formats concise device availability text for picker menus and badges. */
export function formatDeviceLiveness(
  online: boolean | null | undefined,
  lastSeenLabel: string | null | undefined,
  isCloud?: boolean,
): string {
  if (isCloud) return "Always on";
  if (online === true) return "On now";
  if (online === false) {
    const trimmed = typeof lastSeenLabel === "string" ? lastSeenLabel.trim() : "";
    if (trimmed.length > 0) {
      return trimmed.toLowerCase().startsWith("since ") ? `Off ${trimmed}` : `Off · ${trimmed}`;
    }
    return "Offline";
  }
  return "Checking...";
}

/** Safely parses persisted new-thread draft preferences with clean defaults on invalid input. */
export function parseNewThreadDraftPrefs(raw: string | null | undefined): NewThreadDraftPrefs {
  if (typeof raw !== "string" || raw.trim().length === 0) return defaultDraftPrefs();
  try {
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
      return defaultDraftPrefs();
    }
    const record = parsed as Record<string, unknown>;
    const projectPath = typeof record.projectPath === "string" && record.projectPath.trim().length > 0 ? record.projectPath : null;
    const deviceId = typeof record.deviceId === "string" && record.deviceId.trim().length > 0 ? record.deviceId.trim() : null;
    const worktree = record.worktree === true;
    return { projectPath, deviceId, worktree };
  } catch {
    return defaultDraftPrefs();
  }
}

/** Serializes new-thread draft preferences to a normalized JSON string. */
export function serializeNewThreadDraftPrefs(prefs: NewThreadDraftPrefs): string {
  const normalized: NewThreadDraftPrefs = {
    projectPath: typeof prefs.projectPath === "string" && prefs.projectPath.trim().length > 0 ? prefs.projectPath : null,
    deviceId: typeof prefs.deviceId === "string" && prefs.deviceId.trim().length > 0 ? prefs.deviceId.trim() : null,
    worktree: Boolean(prefs.worktree),
  };
  return JSON.stringify(normalized);
}
