import type {
  AccessMode,
  AgentBrainView,
  AgentBrainWrite,
  ComputePoliciesPage,
  DriverKindDto,
  ModelKey,
  ModelOptionSpec,
  ModelSelection,
  OptionValue,
  PickerInstance,
  PickerModel,
  PickerPage,
  PickerPool,
  PoolsPage,
  ProviderDriver,
  ProviderInstance,
  ProviderPreferences,
  ProvidersPage,
  SetupEngine,
  UnavailableModel,
} from "@/api/types.ts";
import { normalizeHex, readableOn } from "@/design-system/index.ts";

/** An initials badge's fill and ink: its accent with black or white text, whichever has more WCAG contrast; `null` for a neutral badge. */
export function badgeColors(accent: string | null | undefined): { backgroundColor: string; color: string } | null {
  const fill = accent ? normalizeHex(accent) : null;
  return fill?.length === 7 ? { backgroundColor: fill, color: readableOn(fill) } : null;
}

/** The driver that runs `model`: a descriptor's model prefix, else the driver of an instance named in `accounts`; `null` when the page can't tell. */
export function engineForModel(
  page: ProvidersPage | null | undefined,
  model: string,
  accounts: readonly (string | null | undefined)[] = [],
): ProviderDriver | null {
  const id = model.toLowerCase();
  return (
    page?.descriptors.find((d) => d.modelPrefixes?.some((p) => p && id.startsWith(p.toLowerCase())))?.driver ??
    page?.instances.find((i) => accounts.includes(i.id))?.driver ??
    null
  );
}

/** The engine a guided setup installs for an unavailable model: the server's word first, then the providers page; Claude Code otherwise. */
export function setupEngineFor(item: UnavailableModel, page?: ProvidersPage | null, accounts: readonly string[] = []): SetupEngine {
  return item.missingEngine ?? (engineForModel(page, item.model, accounts) === "acp" ? "acp" : "claude");
}

/** An instance's key: ids are unique per device only. */
export const instanceKey = (i: Pick<ProviderInstance, "device" | "id">): string => `${i.device}/${i.id}`;

/** A model's reasoning option (Effort, Thinking level), when it takes one. */
export const reasoningOf = (m: PickerModel | null | undefined): ModelOptionSpec | undefined =>
  m?.options?.find((o) => o.role === "reasoning" || o.id === "effort");

/** An option's value in `sel` when `sel` picks `model`, else its default. */
export const optionValue = (o: ModelOptionSpec, sel: ModelSelection | null | undefined, instanceId: string, model: string): string =>
  (sel?.instanceId === instanceId && sel.model === model && (sel.options ?? []).find((v) => v.id === o.id)?.value) ||
  o.default ||
  (o.kind === "boolean" ? "false" : (o.choices?.[0]?.value ?? ""));

/** What the chip shows: the selected instance, its model and the reasoning choice's label. */
export function pickedOf(page: PickerPage | null | undefined) {
  const sel = page?.selection;
  const instance = page?.instances.find((i) => i.id === sel?.instanceId);
  const model = instance?.models.find((m) => m.id === sel?.model);
  const r = reasoningOf(model);
  return instance && model && sel
    ? { instance, model, reasoning: r && r.choices?.find((c) => c.value === optionValue(r, sel, instance.id, model.id))?.label }
    : null;
}

type CatalogInstance = {
  id: string;
  device: string;
  label: string;
  available?: boolean | null;
  models?: PickerModel[];
};

const isCatalogAvailable = (i: CatalogInstance): boolean => i.available ?? Boolean(i.models?.length);

/** Every model the picker or providers page lists, once each: the ones on `device` when it has any. */
export function modelChoices(page: PickerPage | ProvidersPage | null | undefined, device?: string): { value: string; label: string }[] {
  const all: CatalogInstance[] = page?.instances ?? [];
  const on = all.filter((i) => i.device === device);
  const names = new Map<string, string>();
  for (const i of on.length ? on : all) for (const m of i.models ?? []) if (!names.has(m.id)) names.set(m.id, m.name);
  return [...names].map(([value, label]) => ({ value, label }));
}

/** The first model with id `id` the picker or providers page lists. */
export const findModel = (page: PickerPage | ProvidersPage | null | undefined, id: string): PickerModel | undefined =>
  (page?.instances as CatalogInstance[] | undefined)?.flatMap((i) => i.models ?? []).find((m) => m.id === id);

/** The models rooms can default to: each available account's, once each, named with its account. */
export function defaultChatChoices(page: PickerPage | ProvidersPage | null | undefined): { key: ModelKey; label: string }[] {
  const seen = new Set<string>();
  const out: { key: ModelKey; label: string }[] = [];
  for (const i of (page?.instances ?? []) as CatalogInstance[]) {
    if (!isCatalogAvailable(i)) continue;
    for (const m of i.models ?? []) {
      const id = `${i.id}\n${m.id}`;
      if (seen.has(id)) continue;
      seen.add(id);
      out.push({ key: { instanceId: i.id, model: m.id }, label: `${m.name} · ${i.label}` });
    }
  }
  return out;
}

const MODE_ORDER: readonly AccessMode[] = ["supervised", "auto-edits", "auto", "full"];

/** Projects a canonical `ProviderInstance` (`GET /api/providers`) into a `PickerInstance`. */
export function providerToPickerInstance(inst: ProviderInstance): PickerInstance {
  const models = inst.models ?? [];
  const available = inst.available ?? (inst.health.auth !== "unauthenticated" && models.length > 0);
  return {
    id: inst.id,
    driver: inst.driver,
    device: inst.device,
    label: inst.label,
    initials: inst.initials,
    ...(inst.accent != null ? { accent: inst.accent } : {}),
    auth: inst.health.auth,
    available,
    ...(inst.why != null ? { why: inst.why } : {}),
    models,
    modes: inst.modeChoices ?? [],
  };
}

function matchModelWithFoldedLevel(instance: PickerInstance, rawModelId: string): { model: PickerModel; foldedLevel?: string } | undefined {
  const exact = instance.models.find((m) => m.id === rawModelId);
  if (exact) return { model: exact };
  for (const model of instance.models) {
    const prefix = `${model.id}-`;
    if (!rawModelId.startsWith(prefix)) continue;
    const level = rawModelId.slice(prefix.length);
    const reasoning = reasoningOf(model);
    if (reasoning?.choices?.some((c) => c.value === level)) return { model, foldedLevel: level };
  }
  return undefined;
}

function clampOptionsForModel(model: PickerModel, asked: readonly OptionValue[]): OptionValue[] {
  const out: OptionValue[] = [];
  for (const spec of model.options ?? []) {
    const chosen = asked.find((v) => v.id === spec.id)?.value;
    const known = chosen !== undefined && (spec.kind !== "select" || (spec.choices ?? []).some((c) => c.value === chosen));
    const value = known ? chosen : (spec.default ?? (spec.kind === "boolean" ? "false" : spec.choices?.[0]?.value));
    if (value !== undefined) out.push({ id: spec.id, value });
  }
  return out;
}

function clampModeForInstance(instance: PickerInstance, asked: AccessMode | null | undefined): AccessMode | undefined {
  const allowed = (instance.modes ?? []).filter((m) => m.allowed).map((m) => m.mode);
  if (allowed.length === 0) return undefined;
  const rank = (m: AccessMode) => MODE_ORDER.indexOf(m);
  const sorted = [...allowed].sort((a, b) => rank(a) - rank(b));
  if (!asked) return sorted[sorted.length - 1];
  const askedRank = rank(asked);
  const eligible = sorted.filter((m) => rank(m) <= askedRank);
  return eligible[eligible.length - 1] ?? sorted[0];
}

function resolveCanonicalSelection(
  instances: readonly PickerInstance[],
  brain: AgentBrainView | null | undefined,
  policies: ComputePoliciesPage | undefined,
  preferences: ProviderPreferences | undefined,
): ModelSelection | undefined {
  const activePolicy = brain?.policyId ? policies?.policies.find((p) => p.id === brain.policyId) : undefined;
  const primary = brain?.primary ?? activePolicy?.tiers[0]?.target ?? null;

  if (primary) {
    const inst =
      instances.find((i) => i.id === primary.instanceId && i.device === primary.device) ??
      instances.find((i) => i.id === primary.instanceId);
    if (inst) {
      const matched =
        matchModelWithFoldedLevel(inst, primary.model) ??
        (!brain?.primary ? (inst.models[0] ? { model: inst.models.find((m) => m.isDefault) ?? inst.models[0] } : undefined) : undefined);
      if (matched) {
        const mergedOpts: Record<string, string> = { ...(primary.options ?? {}), ...(brain?.options ?? {}) };
        if (matched.foldedLevel && !mergedOpts.effort) mergedOpts.effort = matched.foldedLevel;
        const mode = clampModeForInstance(inst, brain?.mode);
        const list = Object.entries(mergedOpts).map(([id, value]) => ({ id, value }));
        return {
          instanceId: inst.id,
          model: matched.model.id,
          options: clampOptionsForModel(matched.model, list),
          ...(mode ? { mode } : {}),
        };
      }
    }
  }

  const def = preferences?.defaultChat ?? null;
  if (def) {
    const inst = instances.find((i) => i.id === def.instanceId);
    const matched = inst ? matchModelWithFoldedLevel(inst, def.model) : undefined;
    if (inst && matched) {
      const askedOpts = [...(def.options ?? [])];
      if (matched.foldedLevel && !askedOpts.some((o) => o.id === "effort")) askedOpts.push({ id: "effort", value: matched.foldedLevel });
      const mode = clampModeForInstance(inst, def.mode ?? brain?.mode);
      return {
        instanceId: inst.id,
        model: matched.model.id,
        options: clampOptionsForModel(matched.model, askedOpts),
        ...(mode ? { mode } : {}),
      };
    }
  }

  const fallbackInst = instances.find((i) => i.available && i.models.length > 0) ?? instances.find((i) => i.models.length > 0);
  const fallbackModel = fallbackInst ? (fallbackInst.models.find((m) => m.isDefault) ?? fallbackInst.models[0]) : undefined;
  if (!fallbackInst || !fallbackModel) return undefined;
  const mode = clampModeForInstance(fallbackInst, brain?.mode);
  return {
    instanceId: fallbackInst.id,
    model: fallbackModel.id,
    options: clampOptionsForModel(fallbackModel, []),
    ...(mode ? { mode } : {}),
  };
}

/** Composes a `PickerPage` view model purely from canonical provider, preference, pool, brain, and policy responses. */
export function composePickerPage(parts: {
  providers: ProvidersPage | undefined;
  preferences?: ProviderPreferences | null | undefined;
  pools?: PoolsPage | null | undefined;
  brain?: AgentBrainView | null | undefined;
  policies?: ComputePoliciesPage | null | undefined;
}): PickerPage | undefined {
  const { providers, preferences, pools, brain, policies } = parts;
  if (!providers) return undefined;
  const instances = providers.instances.filter((i) => i.enabled).map(providerToPickerInstance);
  const pickerPools: PickerPool[] = (pools?.pools ?? [])
    .filter((p) => p.enabled)
    .map((p) => {
      const activeMember = p.members.find((m) => m.enabled && !m.optIn && m.canWork) ?? p.members.find((m) => m.enabled && m.canWork);
      return {
        id: p.id,
        label: p.label,
        driver: p.driver,
        continuationFamily: p.continuationFamily,
        device: p.device,
        memberIds: p.members.filter((m) => m.enabled).map((m) => m.instanceId),
        ...(activeMember ? { activeInstanceId: activeMember.instanceId } : {}),
      };
    });
  const favorites: ModelKey[] = [];
  for (const fav of preferences?.favorites ?? []) {
    const known = instances.some((i) => i.id === fav.instanceId && i.models.some((m) => m.id === fav.model));
    if (known && !favorites.some((f) => f.instanceId === fav.instanceId && f.model === fav.model) && favorites.length < 32) {
      favorites.push(fav);
    }
  }
  const selection = resolveCanonicalSelection(instances, brain, policies ?? undefined, preferences ?? undefined);
  return {
    instances,
    ...(pickerPools.length > 0 ? { pools: pickerPools } : {}),
    favorites,
    ...(preferences?.modelOrder ? { modelOrder: preferences.modelOrder } : {}),
    ...(preferences?.hiddenModels ? { hiddenModels: preferences.hiddenModels } : {}),
    ...(selection ? { selection } : {}),
    ceiling: providers.ceiling ?? "auto",
  };
}

function toDriverKindDto(driver: string): DriverKindDto {
  if (driver === "claude" || driver === "acp" || driver === "codex" || driver === "opencode" || driver === "http") return driver;
  return "claude";
}

/** Builds a canonical `AgentBrainWrite` payload for a composer `ModelSelection` while preserving `work` role fields. */
export function buildBrainWriteForSelection(parts: {
  selection: ModelSelection;
  providers: ProvidersPage | null | undefined;
  brain: AgentBrainView | null | undefined;
}): AgentBrainWrite {
  const { selection, providers, brain } = parts;
  const inst =
    providers?.instances.find((i) => i.enabled && i.id === selection.instanceId) ??
    providers?.instances.find((i) => i.id === selection.instanceId);
  const options: Record<string, string> = {};
  for (const opt of selection.options ?? []) {
    const id = opt.id.trim();
    const val = opt.value.trim();
    if (id && val) options[id] = val;
  }
  const driver = toDriverKindDto(inst?.driver ?? "claude");
  return {
    primary: {
      device: inst?.device ?? "server",
      instanceId: selection.instanceId,
      driver,
      continuationFamily: inst?.continuationFamily || driver,
      model: selection.model,
      options,
      costClass: "included_quota",
      supportsNativeSwarm: driver === "claude",
      supportsGuardedGate: true,
    },
    policyId: brain?.policyId ?? null,
    options,
    mode: selection.mode ?? brain?.mode ?? null,
  };
}
