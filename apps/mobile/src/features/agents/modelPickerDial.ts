import type {
  AgentBrainView,
  AgentBrainWrite,
  AgentPreferredAccountDto,
  ComputeTargetDto,
  ConnectionView,
  PickerModel,
  ProviderInstance,
  SpaceComputeView,
} from "@/api";

/** The 4 provider choices presented in Option C ("One dial"). */
export type DialProvider = "auto" | "gemini" | "claude" | "codex";

/** Human label for each provider tab. */
export const DIAL_PROVIDER_LABEL: Readonly<Record<DialProvider, string>> = {
  auto: "Auto",
  gemini: "Gemini",
  claude: "Claude",
  codex: "Codex",
};

/** Ordered provider buttons shown inside the dial card. */
export const DIAL_PROVIDERS: readonly DialProvider[] = ["auto", "gemini", "claude", "codex"];

/** The 5-stop Quick-to-Deep headline copy matching the approved design. */
export const DIAL_FEEL: readonly [string, string, string, string, string] = [
  "Answers right away",
  "Takes a quick look",
  "Thinks it through",
  "Digs in",
  "Goes all the way",
];

/** Subtitle copy when Auto is selected at each stop. */
export const AUTO_STOP_COPY: readonly [string, string, string, string, string] = [
  "Picks the fastest model that fits",
  "Leans quick, picks per message",
  "Picks per message",
  "Leans deep, picks per message",
  "Picks the strongest model that fits",
];

/** Compute driver corresponding to each non-Auto provider choice. */
export function driverForDialProvider(provider: Exclude<DialProvider, "auto">): ComputeTargetDto["driver"] {
  switch (provider) {
    case "gemini":
      return "acp";
    case "claude":
      return "claude";
    case "codex":
      return "codex";
  }
}

/** Provider choice inferred from a `ComputeTargetDto.driver` or raw driver string. */
export function dialProviderForDriver(driver?: string | null): DialProvider {
  switch ((driver ?? "").toLowerCase()) {
    case "acp":
    case "agy":
      return "gemini";
    case "claude":
    case "http":
      return "claude";
    case "codex":
      return "codex";
    default:
      return "auto";
  }
}

/** Returns whether `instance` belongs to `provider`. */
export function instanceMatchesProvider(instance: ProviderInstance, provider: Exclude<DialProvider, "auto">): boolean {
  const driver = (instance.driver ?? "").toLowerCase();
  if (provider === "claude") return driver === "claude" || driver === "http";
  if (provider === "gemini") return driver === "acp" || driver === "agy";
  return driver === "codex";
}

/** Returns true when `raw` looks like an email address, raw account/instance ID, or UUID. */
function looksUnsafeForDisplay(raw: string): boolean {
  const value = raw.trim();
  if (!value) return true;
  if (value.includes("@")) return true;
  if (/^(provider:|acct_|sk-|tok-|sess-|usr_|org_|server\/)/i.test(value)) return true;
  if (/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(value)) return true;
  if (/^[a-z0-9_-]+\/[a-z0-9_.:-]+$/i.test(value)) return true;
  if (/^[0-9a-f]{16,}$/i.test(value)) return true;
  return false;
}

/**
 * Sanitizes an account label into a friendly human name.
 * Never returns raw IDs, paths, UUIDs, or email addresses.
 */
export function friendlyAccountName(label: string | null | undefined, fallbackIndex = 1): string {
  const trimmed = (label ?? "").trim();
  if (!trimmed) {
    return fallbackIndex <= 1 ? "Primary account" : `Account ${fallbackIndex}`;
  }
  const cleaned = trimmed
    .replace(/\s*\([^)]*@[^)]*\)\s*/g, " ")
    .replace(/\s*\((?:acct_|provider:)[^)]*\)\s*/gi, " ")
    .replace(/\s{2,}/g, " ")
    .trim();
  if (!cleaned || looksUnsafeForDisplay(cleaned)) {
    return fallbackIndex <= 1 ? "Primary account" : `Account ${fallbackIndex}`;
  }
  return cleaned;
}

/** Formats a timestamp as short local clock time (e.g. `3:40 PM`). */
export function formatResetClock(ms: number): string {
  const d = new Date(ms);
  const hours = d.getHours();
  const minutes = d.getMinutes();
  const period = hours >= 12 ? "PM" : "AM";
  const h12 = hours % 12 || 12;
  const mm = String(minutes).padStart(2, "0");
  return `${h12}:${mm} ${period}`;
}

export interface DialAccountInfo {
  device: string;
  instanceId: string;
  name: string;
  driver: ComputeTargetDto["driver"];
  signedOut: boolean;
  limitedUntilMs: number | null;
  roomLeftPct: number | null;
  roomLabel: string;
  available: boolean;
}

export interface SpaceDescriptor {
  id: number;
  name: string;
}

export interface SpaceAccountGroup {
  spaceId: number;
  spaceName: string;
  /** `null` means Automatic; otherwise `device::instanceId`. */
  pinnedKey: string | null;
  pinnedName: string | null;
  activeAccount: DialAccountInfo | null;
  accounts: DialAccountInfo[];
}

export interface ShareableAccountOption {
  device: string;
  instanceId: string;
  name: string;
  sourceSpaces: number[];
}

export type StuckProviderState =
  | { kind: "all_out"; message: string; backAt: string; ctaLabel: "Use Auto for now" }
  | { kind: "signed_out"; message: string; ctaLabel: "Sign in" };

export interface SpaceAccountView {
  provider: DialProvider;
  providerLabel: string;
  multiSpace: boolean;
  /** Total account slots usable across the agent's Spaces for the selected provider. */
  totalAccounts: number;
  /** Whether the `"<Provider> account(s)"` row should be shown. */
  showAccountRow: boolean;
  rowLabel: string;
  rowValue: string;
  rowSubtitle: string | null;
  /** Populated when the selected provider has accounts, but none can currently run. */
  stuck: StuckProviderState | null;
  /** Populated when the selected provider has zero accounts in the agent's Space(s). */
  needsAccount: boolean;
  targetSpace: SpaceDescriptor;
  spaces: SpaceAccountGroup[];
  /** Existing accounts of this provider in other Spaces that can be shared into `targetSpace`. */
  shareableFromOtherSpaces: ShareableAccountOption[];
}

/** Unique account key used strictly internally (never shown to users). */
export function accountKey(device: string, instanceId: string): string {
  return `${device}::${instanceId}`;
}

/** Computes plain-language room-left text for one account. */
export function formatRoomLeft(
  input: { signedOut: boolean; limitedUntilMs: number | null; roomLeftPct: number | null },
  nowMs: number,
): string {
  if (input.signedOut) return "Signed out";
  if (input.limitedUntilMs !== null && input.limitedUntilMs > nowMs) {
    return `Back at ${formatResetClock(input.limitedUntilMs)}`;
  }
  if (input.roomLeftPct === null) return "Plenty left";
  if (input.roomLeftPct <= 0) return "Out for now";
  if (input.roomLeftPct < 20) return "Running low";
  if (input.roomLeftPct < 50) return "About half left";
  return "Plenty left";
}

function parseTimestampMs(raw?: string | null): number | null {
  if (!raw) return null;
  const parsed = Date.parse(raw);
  return Number.isFinite(parsed) ? parsed : null;
}

function computeRoomLeftPct(instance: ProviderInstance): number | null {
  const used5h = typeof instance.used5h === "number" ? instance.used5h : null;
  const used7d = typeof instance.used7d === "number" ? instance.used7d : null;
  if (used5h === null && used7d === null) return null;
  const peak = Math.max(used5h ?? 0, used7d ?? 0);
  return Math.max(0, Math.min(100, 100 - peak));
}

function isInstanceSignedOut(instance: ProviderInstance): boolean {
  const auth = instance.health?.auth;
  return auth === "unauthenticated";
}

function toDialAccount(instance: ProviderInstance, index: number, nowMs: number): DialAccountInfo {
  const signedOut = isInstanceSignedOut(instance);
  const limitedUntilMs = parseTimestampMs(instance.limitedUntil);
  const isCooling = limitedUntilMs !== null && limitedUntilMs > nowMs;
  const roomLeftPct = computeRoomLeftPct(instance);
  const rawDriver = (instance.driver ?? "").toLowerCase();
  const driver: ComputeTargetDto["driver"] =
    rawDriver === "claude" || rawDriver === "acp" || rawDriver === "codex" || rawDriver === "opencode" ? rawDriver : "http";
  return {
    device: instance.device,
    instanceId: instance.id,
    name: friendlyAccountName(instance.label, index + 1),
    driver,
    signedOut,
    limitedUntilMs: isCooling ? limitedUntilMs : null,
    roomLeftPct,
    roomLabel: formatRoomLeft({ signedOut, limitedUntilMs: isCooling ? limitedUntilMs : null, roomLeftPct }, nowMs),
    available: instance.enabled && !signedOut && !isCooling && (roomLeftPct === null || roomLeftPct > 0),
  };
}

function connectionSpacesByKey(connections: readonly ConnectionView[] | null | undefined): Map<string, number[]> {
  const map = new Map<string, number[]>();
  for (const conn of connections ?? []) {
    if (!conn.id.startsWith("provider:")) continue;
    const parts = conn.id.split(":");
    if (parts.length < 3) continue;
    const device = parts[1]!;
    const instanceId = parts.slice(2).join(":");
    map.set(accountKey(device, instanceId), [...conn.spaces]);
  }
  return map;
}

/** Filters enabled provider instances belonging to `provider` that are granted in `spaceId`. */
export function accountsPermittedInSpace(
  spaceId: number,
  provider: Exclude<DialProvider, "auto">,
  instances: readonly ProviderInstance[],
  spaceCompute: SpaceComputeView | null | undefined,
  connections: readonly ConnectionView[] | null | undefined,
  nowMs: number,
): DialAccountInfo[] {
  const matching = instances.filter((inst) => inst.enabled && instanceMatchesProvider(inst, provider));
  const connSpaces = connectionSpacesByKey(connections);

  const permitted = matching.filter((inst) => {
    if (Array.isArray(spaceCompute?.effectiveGrants)) {
      return spaceCompute.effectiveGrants.some((g) => g.device === inst.device && g.instanceId === inst.id);
    }
    if (spaceCompute?.explicitGrants) {
      return (spaceCompute.grants ?? []).some((g) => g.device === inst.device && g.instanceId === inst.id);
    }
    const bound = connSpaces.get(accountKey(inst.device, inst.id));
    if (bound && bound.length > 0) {
      return bound.includes(spaceId);
    }
    return spaceId === 1;
  });

  return permitted.map((inst, idx) => toDialAccount(inst, idx, nowMs));
}

/** Returns whether any account for `provider` is permitted in one specific Space. */
export function providerHasAccountInSpace(
  provider: Exclude<DialProvider, "auto">,
  spaceId: number,
  instances: readonly ProviderInstance[],
  spaceCompute: SpaceComputeView | null | undefined,
  connections: readonly ConnectionView[] | null | undefined,
  nowMs: number,
): boolean {
  return accountsPermittedInSpace(spaceId, provider, instances, spaceCompute, connections, nowMs).length > 0;
}

/** Returns whether any account for `provider` is permitted across `spaces`. */
export function providerHasAccountsInSpaces(
  provider: Exclude<DialProvider, "auto">,
  spaces: readonly SpaceDescriptor[],
  instances: readonly ProviderInstance[],
  spaceComputes: ReadonlyMap<number, SpaceComputeView | null | undefined>,
  connections: readonly ConnectionView[] | null | undefined,
  nowMs: number,
): boolean {
  return spaces.some(
    (space) => accountsPermittedInSpace(space.id, provider, instances, spaceComputes.get(space.id), connections, nowMs).length > 0,
  );
}

/** Picks the currently active account for one Space given an optional pinned preference. */
function activeAccountForSpace(accounts: readonly DialAccountInfo[], pinnedKey: string | null): DialAccountInfo | null {
  if (pinnedKey) {
    const pinned = accounts.find((a) => accountKey(a.device, a.instanceId) === pinnedKey && a.available);
    if (pinned) return pinned;
  }
  let best: DialAccountInfo | null = null;
  let bestRoom = -1;
  for (const account of accounts) {
    if (!account.available) continue;
    const room = account.roomLeftPct ?? 100;
    if (room > bestRoom) {
      best = account;
      bestRoom = room;
    }
  }
  return best;
}

export interface BuildSpaceAccountViewInput {
  provider: DialProvider;
  spaces: readonly SpaceDescriptor[];
  brain: AgentBrainView | null | undefined;
  instances: readonly ProviderInstance[];
  spaceComputes: ReadonlyMap<number, SpaceComputeView | null | undefined>;
  connections?: readonly ConnectionView[] | null;
  nowMs?: number;
}

/** Builds all account display and sheet state for all 9 approved Option C cases. */
export function buildSpaceAccountView({
  provider,
  spaces,
  brain,
  instances,
  spaceComputes,
  connections,
  nowMs = Date.now(),
}: BuildSpaceAccountViewInput): SpaceAccountView {
  const safeSpaces: readonly SpaceDescriptor[] = spaces.length > 0 ? spaces : [{ id: 1, name: "Personal" }];
  const targetSpace = safeSpaces[0]!;
  if (provider === "auto") {
    return {
      provider,
      providerLabel: DIAL_PROVIDER_LABEL.auto,
      multiSpace: safeSpaces.length > 1,
      totalAccounts: 0,
      showAccountRow: false,
      rowLabel: "Account",
      rowValue: "Automatic",
      rowSubtitle: null,
      stuck: null,
      needsAccount: false,
      targetSpace,
      spaces: [],
      shareableFromOtherSpaces: [],
    };
  }

  const providerLabel = DIAL_PROVIDER_LABEL[provider];
  const driver = driverForDialProvider(provider);
  const prefs = brain?.preferredAccounts ?? [];

  const groups: SpaceAccountGroup[] = safeSpaces.map((space) => {
    const accounts = accountsPermittedInSpace(space.id, provider, instances, spaceComputes.get(space.id), connections, nowMs);
    const pref = prefs.find((p) => p.spaceId === space.id && (p.driver === driver || (provider === "claude" && p.driver === "http")));
    const pinnedKey = pref?.device && pref?.instanceId ? accountKey(pref.device, pref.instanceId) : null;
    const pinnedMatch = pinnedKey ? accounts.find((a) => accountKey(a.device, a.instanceId) === pinnedKey) : undefined;
    return {
      spaceId: space.id,
      spaceName: space.name,
      pinnedKey: pinnedMatch ? pinnedKey : null,
      pinnedName: pinnedMatch?.name ?? null,
      activeAccount: activeAccountForSpace(accounts, pinnedMatch ? pinnedKey : null),
      accounts,
    };
  });

  const first = groups[0]!;
  const allAccounts = groups.flatMap((g) => g.accounts);
  const multiSpace = groups.length > 1;
  const needsAccount = first.accounts.length === 0;
  const anyAvailable = allAccounts.some((a) => a.available);

  let stuck: StuckProviderState | null = null;
  if (!needsAccount && !anyAvailable) {
    const cooling = allAccounts
      .filter((a): a is DialAccountInfo & { limitedUntilMs: number } => a.limitedUntilMs !== null)
      .sort((a, b) => a.limitedUntilMs - b.limitedUntilMs);
    if (cooling.length > 0) {
      const backAt = formatResetClock(cooling[0]!.limitedUntilMs);
      stuck = {
        kind: "all_out",
        message: `${providerLabel} is out until ${backAt}`,
        backAt,
        ctaLabel: "Use Auto for now",
      };
    } else {
      stuck = {
        kind: "signed_out",
        message: `${providerLabel} is signed out`,
        ctaLabel: "Sign in",
      };
    }
  }

  let rowSubtitle: string | null = null;
  if (!multiSpace && first.activeAccount) {
    const pinned = first.pinnedKey ? first.accounts.find((a) => accountKey(a.device, a.instanceId) === first.pinnedKey) : undefined;
    const cooling = first.accounts.find((a) => a.limitedUntilMs !== null);
    const signedOut = first.accounts.find((a) => a.signedOut);
    if (pinned && !pinned.available) {
      if (pinned.limitedUntilMs !== null) {
        rowSubtitle = `On ${first.activeAccount.name} until ${formatResetClock(pinned.limitedUntilMs)}`;
      } else {
        rowSubtitle = `On ${first.activeAccount.name}. ${pinned.name} is signed out`;
      }
    } else if (!pinned && cooling) {
      rowSubtitle = `On ${first.activeAccount.name} now`;
    } else if (signedOut) {
      rowSubtitle = `${signedOut.name} is signed out`;
    }
  }

  const targetPermittedKeys = new Set(first.accounts.map((a) => accountKey(a.device, a.instanceId)));
  const connSpaces = connectionSpacesByKey(connections);
  const shareableFromOtherSpaces: ShareableAccountOption[] = instances
    .filter((inst) => inst.enabled && instanceMatchesProvider(inst, provider) && !targetPermittedKeys.has(accountKey(inst.device, inst.id)))
    .map((inst, idx) => {
      const key = accountKey(inst.device, inst.id);
      const groupSpaces = groups.filter((g) => g.accounts.some((a) => accountKey(a.device, a.instanceId) === key)).map((g) => g.spaceId);
      const sourceSpaces = Array.from(new Set([...(connSpaces.get(key) ?? []), ...groupSpaces]));
      return {
        device: inst.device,
        instanceId: inst.id,
        name: friendlyAccountName(inst.label, idx + 1),
        sourceSpaces,
      };
    });

  return {
    provider,
    providerLabel,
    multiSpace,
    totalAccounts: allAccounts.length,
    showAccountRow: allAccounts.length >= 2,
    rowLabel: multiSpace ? `${providerLabel} accounts` : `${providerLabel} account`,
    rowValue: multiSpace ? "By Space" : (first.pinnedName ?? "Automatic"),
    rowSubtitle,
    stuck,
    needsAccount,
    targetSpace,
    spaces: groups,
    shareableFromOtherSpaces,
  };
}

interface DialStopSpec {
  effort: string;
  modelName: string;
  familyHints: readonly string[];
  fallbackModelId: string;
}

const DIAL_STOPS: Readonly<
  Record<Exclude<DialProvider, "auto">, readonly [DialStopSpec, DialStopSpec, DialStopSpec, DialStopSpec, DialStopSpec]>
> = {
  gemini: [
    { effort: "low", modelName: "Gemini Helium, low thinking", familyHints: ["helium"], fallbackModelId: "gemini-helium-low" },
    { effort: "medium", modelName: "Gemini Helium, medium thinking", familyHints: ["helium"], fallbackModelId: "gemini-helium-medium" },
    { effort: "medium", modelName: "Gemini Neon, medium thinking", familyHints: ["neon"], fallbackModelId: "gemini-neon-medium" },
    { effort: "high", modelName: "Gemini Neon, high thinking", familyHints: ["neon"], fallbackModelId: "gemini-neon-high" },
    {
      effort: "high",
      modelName: "Gemini Orchestrator, high thinking",
      familyHints: ["orchestrator"],
      fallbackModelId: "gemini-pro-orchestrator-neon",
    },
  ],
  claude: [
    { effort: "low", modelName: "Claude Sonnet, low thinking", familyHints: ["sonnet"], fallbackModelId: "claude-sonnet-4-6" },
    { effort: "medium", modelName: "Claude Sonnet, medium thinking", familyHints: ["sonnet"], fallbackModelId: "claude-sonnet-4-6" },
    { effort: "high", modelName: "Claude Sonnet, high thinking", familyHints: ["sonnet"], fallbackModelId: "claude-sonnet-4-6" },
    { effort: "medium", modelName: "Claude Opus, medium thinking", familyHints: ["opus"], fallbackModelId: "claude-opus-4-6" },
    { effort: "high", modelName: "Claude Opus, high thinking", familyHints: ["opus"], fallbackModelId: "claude-opus-4-6" },
  ],
  codex: [
    { effort: "minimal", modelName: "Codex, minimal thinking", familyHints: ["codex", "gpt"], fallbackModelId: "gpt-5.4" },
    { effort: "low", modelName: "Codex, low thinking", familyHints: ["codex", "gpt"], fallbackModelId: "gpt-5.4" },
    { effort: "medium", modelName: "Codex, medium thinking", familyHints: ["codex", "gpt"], fallbackModelId: "gpt-5.4" },
    { effort: "high", modelName: "Codex, high thinking", familyHints: ["codex", "gpt"], fallbackModelId: "gpt-5.4" },
    { effort: "xhigh", modelName: "Codex, highest thinking", familyHints: ["codex", "gpt"], fallbackModelId: "gpt-5.4" },
  ],
};

function clampStop(value: number): 0 | 1 | 2 | 3 | 4 {
  if (!Number.isFinite(value)) return 2;
  const rounded = Math.round(value);
  if (rounded <= 0) return 0;
  if (rounded >= 4) return 4;
  return rounded as 0 | 1 | 2 | 3 | 4;
}

function findMatchingModel(models: readonly PickerModel[], hints: readonly string[]): PickerModel | undefined {
  for (const hint of hints) {
    const found = models.find((m) => m.id.toLowerCase().includes(hint) || m.name.toLowerCase().includes(hint));
    if (found) return found;
  }
  return models[0];
}

export interface ResolvedDialCatalog {
  feel: string;
  subtitle: string;
  modelId: string | null;
  effort: string;
  instance: ProviderInstance | null;
}

/** Resolves the headline feel, exact friendly model name, model ID, and effort for `(provider, stop)`. */
export function resolveDialCatalog(provider: DialProvider, rawStop: number, instances: readonly ProviderInstance[]): ResolvedDialCatalog {
  const stop = clampStop(rawStop);
  const feel = DIAL_FEEL[stop];
  if (provider === "auto") {
    const efforts = ["minimal", "low", "medium", "high", "xhigh"] as const;
    return {
      feel,
      subtitle: AUTO_STOP_COPY[stop],
      modelId: null,
      effort: efforts[stop],
      instance: null,
    };
  }
  const spec = DIAL_STOPS[provider][stop];
  const matching = instances.filter((inst) => inst.enabled && instanceMatchesProvider(inst, provider));
  const instance = matching.find((i) => !isInstanceSignedOut(i)) ?? matching[0] ?? null;
  const model = instance ? findMatchingModel(instance.models ?? [], spec.familyHints) : undefined;
  return {
    feel,
    subtitle: spec.modelName,
    modelId: model?.id ?? spec.fallbackModelId,
    effort: spec.effort,
    instance,
  };
}

export interface DialState {
  provider: DialProvider;
  stop: 0 | 1 | 2 | 3 | 4;
  goDeeperInThreads: boolean;
}

/** Derives Option C dial state losslessly from a persisted `AgentBrainView`. */
export function deriveDialStateFromBrain(brain: AgentBrainView | null | undefined): DialState {
  const primary = brain?.primary;
  const goDeeperInThreads = Boolean(brain?.work) || brain?.workOptions?.deeperInThreads === "true";
  if (!primary) {
    const savedDial = brain?.options?.dial;
    const stop = savedDial !== undefined ? clampStop(Number(savedDial)) : 2;
    return { provider: "auto", stop, goDeeperInThreads };
  }
  const provider = dialProviderForDriver(primary.driver);
  const modelLower = (primary.model ?? "").toLowerCase();
  const effort = (brain?.options?.effort ?? primary.options?.effort ?? "").toLowerCase();
  let stop: 0 | 1 | 2 | 3 | 4 = 2;

  if (provider === "gemini") {
    if (modelLower.includes("orchestrator")) stop = 4;
    else if (modelLower.includes("helium")) stop = effort === "low" ? 0 : 1;
    else if (modelLower.includes("neon")) stop = effort === "high" || effort === "xhigh" ? 3 : 2;
  } else if (provider === "claude") {
    if (modelLower.includes("opus")) stop = effort === "medium" ? 3 : 4;
    else stop = effort === "low" ? 0 : effort === "medium" ? 1 : 2;
  } else if (provider === "codex") {
    stop = effort === "minimal" ? 0 : effort === "low" ? 1 : effort === "high" ? 3 : effort === "xhigh" || effort === "max" ? 4 : 2;
  }

  return { provider, stop, goDeeperInThreads };
}

function buildTarget(
  provider: Exclude<DialProvider, "auto">,
  stop: number,
  instances: readonly ProviderInstance[],
  preferred: AgentPreferredAccountDto | undefined,
): ComputeTargetDto | null {
  const resolved = resolveDialCatalog(provider, stop, instances);
  if (!resolved.modelId) return null;
  const driver = driverForDialProvider(provider);
  const matchingInst =
    (preferred?.device && preferred?.instanceId
      ? instances.find((i) => i.device === preferred.device && i.id === preferred.instanceId)
      : undefined) ?? resolved.instance;
  const device = matchingInst?.device ?? preferred?.device ?? "server";
  const instanceId = matchingInst?.id ?? preferred?.instanceId ?? provider;
  const continuationFamily = matchingInst?.continuationFamily || (driver === "claude" ? "claude" : `${driver}:${instanceId}`);
  return {
    device,
    instanceId,
    driver,
    continuationFamily,
    model: resolved.modelId,
    options: { effort: resolved.effort },
    costClass: "included_quota",
    supportsNativeSwarm: driver === "claude",
    supportsGuardedGate: true,
  };
}

export interface BuildDialBrainWriteInput {
  current: AgentBrainView | null | undefined;
  provider: DialProvider;
  stop: number;
  goDeeperInThreads: boolean;
  homeSpaceId: number;
  instances: readonly ProviderInstance[];
  preferredAccounts?: readonly AgentPreferredAccountDto[];
  spaceIds?: readonly number[];
  spaceComputes?: ReadonlyMap<number, SpaceComputeView | null | undefined>;
  connections?: readonly ConnectionView[] | null;
  nowMs?: number;
}

/**
 * Builds a full `AgentBrainWrite` persisting provider, dial stop, deeper-threads flag, and per-Space accounts.
 * Returns `null` when `spaceComputes` is supplied and `homeSpaceId` has no permitted account for `provider`.
 */
export function buildDialBrainWrite({
  current,
  provider,
  stop,
  goDeeperInThreads,
  homeSpaceId,
  instances,
  preferredAccounts,
  spaceIds,
  spaceComputes,
  connections,
  nowMs = Date.now(),
}: BuildDialBrainWriteInput): AgentBrainWrite | null {
  const clamped = clampStop(stop);
  const nextPrefs = [...(preferredAccounts ?? current?.preferredAccounts ?? [])];

  if (provider === "auto") {
    const resolved = resolveDialCatalog("auto", clamped, instances);
    return {
      primary: null,
      policyId: current?.policyId ?? null,
      options: { dial: String(clamped), effort: resolved.effort },
      work: null,
      workOptions: goDeeperInThreads ? { deeperInThreads: "true" } : {},
      lowEffortEvents: current?.lowEffortEvents ?? false,
      strictProvider: current?.strictProvider ?? false,
      preferredAccounts: nextPrefs,
      mode: current?.mode ?? null,
    };
  }

  const driver = driverForDialProvider(provider);
  const targetSpaceIds = spaceIds && spaceIds.length > 0 ? spaceIds : [homeSpaceId];
  for (const sid of targetSpaceIds) {
    const exists = nextPrefs.some((p) => p.spaceId === sid && (p.driver === driver || (provider === "claude" && p.driver === "http")));
    if (!exists) {
      nextPrefs.push({ spaceId: sid, driver, device: null, instanceId: null });
    }
  }

  let targetInstances: readonly ProviderInstance[] = instances;
  if (spaceComputes) {
    const permitted = accountsPermittedInSpace(homeSpaceId, provider, instances, spaceComputes.get(homeSpaceId), connections, nowMs);
    if (permitted.length === 0) {
      return null;
    }
    const permittedKeys = new Set(permitted.map((a) => accountKey(a.device, a.instanceId)));
    targetInstances = instances.filter((inst) => permittedKeys.has(accountKey(inst.device, inst.id)));
  }

  const homePref = nextPrefs.find(
    (p) => p.spaceId === homeSpaceId && (p.driver === driver || (provider === "claude" && p.driver === "http")),
  );
  const primary = buildTarget(provider, clamped, targetInstances, homePref);
  const deeperStop = Math.min(4, clamped + 1);
  const work = goDeeperInThreads ? buildTarget(provider, deeperStop, targetInstances, homePref) : null;
  const resolvedPrimary = resolveDialCatalog(provider, clamped, targetInstances);
  const resolvedWork = resolveDialCatalog(provider, deeperStop, targetInstances);

  return {
    primary,
    policyId: current?.policyId ?? null,
    options: { dial: String(clamped), effort: resolvedPrimary.effort },
    work,
    workOptions: goDeeperInThreads ? { effort: resolvedWork.effort, deeperInThreads: "true" } : {},
    lowEffortEvents: current?.lowEffortEvents ?? false,
    strictProvider: current?.strictProvider ?? false,
    preferredAccounts: nextPrefs,
    mode: current?.mode ?? null,
  };
}

/** Upserts one `(spaceId, driver)` account preference (`null` = Automatic). */
export function upsertPreferredAccount(
  existing: readonly AgentPreferredAccountDto[] | undefined,
  spaceId: number,
  provider: Exclude<DialProvider, "auto">,
  selected: { device: string; instanceId: string } | null,
): AgentPreferredAccountDto[] {
  const driver = driverForDialProvider(provider);
  const rest = (existing ?? []).filter(
    (entry) => !(entry.spaceId === spaceId && (entry.driver === driver || (provider === "claude" && entry.driver === "http"))),
  );
  const next: AgentPreferredAccountDto = {
    spaceId,
    driver,
    ...(selected ? { device: selected.device, instanceId: selected.instanceId } : { device: null, instanceId: null }),
  };
  return [...rest, next];
}

/** Human-friendly 1-line model summary for `AgentInfoScreen` (never shows raw IDs or emails). */
export function formatBrainSummaryForRow(brain: AgentBrainView | null | undefined, instances: readonly ProviderInstance[]): string {
  const state = deriveDialStateFromBrain(brain);
  if (state.provider === "auto") return "Auto";
  return resolveDialCatalog(state.provider, state.stop, instances).subtitle;
}
