/**
 * The composer's model picker, the phone layout of the desktop's three columns: a rail of instances (★ Favorites first),
 * the selected rail item's models with search, ✓ and a star each, the highlighted model's options (Effort, Thinking
 * level), and the instance's access modes. Everything comes from the room's picker page; nothing here names a model.
 */

import type {
  AccessMode,
  ModelKey,
  ModelOptionSpec,
  ModelSelection,
  OptionValue,
  PickerChange,
  PickerInstance,
  PickerModel,
  PickerPage,
} from "@/api";

/** The most favourites the server keeps. */
export const maxFavorites = 32;

/** The most hidden models the server keeps. */
export const maxHiddenModels = 128;

/** Direction for reordering favourites or per-instance model lists. */
export type MoveDirection = "up" | "down" | -1 | 1;

/** A rail item: ★ Favorites, or one instance by id. */
export type RailItem = { kind: "favorites" } | { kind: "instance"; id: string };

export const favoritesRail: RailItem = { kind: "favorites" };

/** The rail: ★ Favorites first, then each instance in the page's order. */
export function railItems(page: PickerPage): RailItem[] {
  return [favoritesRail, ...page.instances.map((i): RailItem => ({ kind: "instance", id: i.id }))];
}

export const sameRail = (a: RailItem, b: RailItem): boolean =>
  a.kind === b.kind && (a.kind === "favorites" || (b.kind === "instance" && a.id === b.id));

/** The instance with `id`. */
export function instanceOf(page: PickerPage, id: string | undefined): PickerInstance | undefined {
  return id === undefined ? undefined : page.instances.find((i) => i.id === id);
}

/** The rail item to open on: the selection's instance, else the first that can answer, else Favorites. */
export function initialRail(page: PickerPage): RailItem {
  const current = instanceOf(page, page.selection?.instanceId);
  if (current) return { kind: "instance", id: current.id };
  const first = page.instances.find((i) => i.available) ?? page.instances[0];
  return first ? { kind: "instance", id: first.id } : favoritesRail;
}

/** One row of the model list: an instance's model. */
export interface PickerRow {
  instance: PickerInstance;
  model: PickerModel;
  /** The room runs on it now. */
  current: boolean;
  favorite: boolean;
  hidden: boolean;
}

export const keyOf = (row: Pick<PickerRow, "instance" | "model">): ModelKey => ({ instanceId: row.instance.id, model: row.model.id });
export const sameKey = (a: ModelKey, b: ModelKey): boolean => a.instanceId === b.instanceId && a.model === b.model;

/** Whether a model is a favourite. */
export function isFavorite(page: PickerPage, key: ModelKey): boolean {
  return (page.favorites ?? []).some((f) => sameKey(f, key));
}

/** Whether a model is hidden across devices. */
export function isModelHidden(hiddenModels: readonly ModelKey[] | null | undefined, key: ModelKey): boolean {
  return (hiddenModels ?? []).some((h) => sameKey(h, key));
}

/** Whether the selection is this model. */
export function isCurrent(page: PickerPage, key: ModelKey): boolean {
  const s = page.selection;
  return s !== undefined && s !== null && s.instanceId === key.instanceId && s.model === key.model;
}

/** Whether a model matches what's typed: every word in its name, short name or id, any case. */
export function matches(model: PickerModel, query: string): boolean {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return true;
  const hay = `${model.name} ${model.shortName} ${model.id}`.toLowerCase();
  return words.every((w) => hay.includes(w));
}

/** Orders `models` for `instanceId` according to `modelOrder[instanceId]`, appending any unlisted models in server order. */
export function applyModelOrder(
  models: readonly PickerModel[],
  instanceId: string,
  modelOrder?: Readonly<Record<string, readonly string[]>> | null,
): PickerModel[] {
  const custom = modelOrder?.[instanceId];
  if (!custom || custom.length === 0) return [...models];
  const rank = new Map<string, number>();
  custom.forEach((id, idx) => {
    if (!rank.has(id)) rank.set(id, idx);
  });
  return [...models].sort((a, b) => {
    const ra = rank.get(a.id);
    const rb = rank.get(b.id);
    if (ra !== undefined && rb !== undefined) return ra - rb;
    if (ra !== undefined) return -1;
    if (rb !== undefined) return 1;
    return 0;
  });
}

/**
 * The model list for a rail item and a search: an instance's models in custom order, or the favourites (in the order
 * they were starred/reordered) across instances, a favourite whose instance or model is gone left out.
 */
export function pickerRows(page: PickerPage, rail: RailItem, query = "", options?: { includeHidden?: boolean }): PickerRow[] {
  const includeHidden = options?.includeHidden ?? false;
  const row = (instance: PickerInstance, model: PickerModel): PickerRow => {
    const key = { instanceId: instance.id, model: model.id };
    return {
      instance,
      model,
      current: isCurrent(page, key),
      favorite: isFavorite(page, key),
      hidden: isModelHidden(page.hiddenModels, key),
    };
  };
  let rows: PickerRow[];
  if (rail.kind === "favorites") {
    rows = (page.favorites ?? []).flatMap((f) => {
      const instance = instanceOf(page, f.instanceId);
      const model = instance?.models.find((m) => m.id === f.model);
      return instance && model ? [row(instance, model)] : [];
    });
  } else {
    const instance = instanceOf(page, rail.id);
    rows = instance ? applyModelOrder(instance.models, instance.id, page.modelOrder).map((m) => row(instance, m)) : [];
  }
  return rows.filter((r) => (includeHidden || !r.hidden) && matches(r.model, query));
}

/** The favourites with `key` starred or unstarred: a new one goes last; at most 32, the oldest dropped. */
export function toggledFavorites(page: PickerPage, key: ModelKey): ModelKey[] {
  const favorites = page.favorites ?? [];
  if (isFavorite(page, key)) return favorites.filter((f) => !sameKey(f, key));
  return [...favorites, key].slice(-maxFavorites);
}

/** Moves the favourite at `index` up or down by one slot, returning a new array. */
export function moveFavorite(favorites: readonly ModelKey[], index: number, direction: MoveDirection): ModelKey[] {
  const delta = direction === "up" || direction === -1 ? -1 : 1;
  const target = index + delta;
  if (index < 0 || index >= favorites.length || target < 0 || target >= favorites.length) return [...favorites];
  const next = [...favorites];
  const current = next[index]!;
  next[index] = next[target]!;
  next[target] = current;
  return next;
}

/** Moves `modelId` one slot up or down inside `modelOrder[instanceId]`. */
export function moveModelInOrder(
  models: readonly PickerModel[],
  modelOrder: Readonly<Record<string, readonly string[]>> | null | undefined,
  instanceId: string,
  modelId: string,
  direction: MoveDirection,
): Record<string, string[]> {
  const ordered = applyModelOrder(models, instanceId, modelOrder).map((m) => m.id);
  const index = ordered.indexOf(modelId);
  const delta = direction === "up" || direction === -1 ? -1 : 1;
  const target = index + delta;
  if (index >= 0 && target >= 0 && target < ordered.length) {
    const current = ordered[index]!;
    ordered[index] = ordered[target]!;
    ordered[target] = current;
  }
  const next: Record<string, string[]> = {};
  if (modelOrder) {
    for (const [key, list] of Object.entries(modelOrder)) {
      next[key] = [...list];
    }
  }
  next[instanceId] = ordered;
  return next;
}

/** Toggles whether `key` is hidden across devices (capped at 128, dropping oldest if exceeded). */
export function toggleHiddenModel(hiddenModels: readonly ModelKey[] | null | undefined, key: ModelKey): ModelKey[] {
  const current = hiddenModels ?? [];
  if (isModelHidden(current, key)) return current.filter((h) => !sameKey(h, key));
  return [...current, key].slice(-maxHiddenModels);
}

/** A model's reasoning option (Effort, Thinking level): the one with the reasoning role, else the one with id `effort`. */
export function reasoningOption(model: PickerModel | undefined): ModelOptionSpec | undefined {
  const options = model?.options ?? [];
  return options.find((o) => o.role === "reasoning") ?? options.find((o) => o.id === "effort");
}

/** An option's value in a selection, else its default, else its first choice. */
export function optionValue(spec: ModelOptionSpec, values: readonly OptionValue[] | undefined): string | undefined {
  const chosen = values?.find((v) => v.id === spec.id)?.value;
  const known = (v: string | undefined) => v !== undefined && (spec.kind !== "select" || (spec.choices ?? []).some((c) => c.value === v));
  if (known(chosen)) return chosen;
  if (spec.default != null) return spec.default;
  return spec.kind === "boolean" ? "false" : spec.choices?.[0]?.value;
}

/** Whether an access mode may be picked on an instance. */
export function modeAllowed(instance: PickerInstance | undefined, mode: AccessMode | null | undefined): boolean {
  return mode != null && (instance?.modes ?? []).some((m) => m.mode === mode && m.allowed);
}

/**
 * The selection choosing a model makes: each of its options keeps the value it had when it was the same option on the
 * model before (else its default), and the access mode stays when the new instance allows it.
 */
export function selectionFor(page: PickerPage, instance: PickerInstance, model: PickerModel): ModelSelection {
  const before = page.selection;
  const options = (model.options ?? []).flatMap((spec) => {
    const value = optionValue(spec, before?.options);
    return value === undefined ? [] : [{ id: spec.id, value }];
  });
  const mode = modeAllowed(instance, before?.mode) ? before?.mode : undefined;
  return { instanceId: instance.id, model: model.id, options, ...(mode ? { mode } : {}) };
}

/** The selection with one option set. */
export function withOption(selection: ModelSelection, id: string, value: string): ModelSelection {
  const currentOptions = selection.options ?? [];
  const others = currentOptions.filter((o) => o.id !== id);
  const at = currentOptions.findIndex((o) => o.id === id);
  const options = at < 0 ? [...others, { id, value }] : currentOptions.map((o) => (o.id === id ? { id, value } : o));
  return { ...selection, options };
}

/** The selection with an access mode. */
export const withMode = (selection: ModelSelection, mode: AccessMode): ModelSelection => ({ ...selection, mode });

/** The selection's instance and model, when both are still listed. */
export function selected(page: PickerPage): { instance: PickerInstance; model: PickerModel } | undefined {
  const instance = instanceOf(page, page.selection?.instanceId);
  const model = instance?.models.find((m) => m.id === page.selection?.model);
  return instance && model ? { instance, model } : undefined;
}

/** One line of the access mode footer: its label, and why it can't be picked. */
export interface ModeLine {
  mode: AccessMode;
  label: string;
  allowed: boolean;
  /** Why not, shown under it; none when it can be picked. */
  reason?: string;
  checked: boolean;
}

/** The access modes of an instance, in its order; the selection's checked (none checked: the server picks). */
export function modeLines(instance: PickerInstance | undefined, current: AccessMode | null | undefined): ModeLine[] {
  return (instance?.modes ?? []).map((m) => ({
    mode: m.mode,
    label: m.label,
    allowed: m.allowed,
    ...(m.allowed ? {} : { reason: m.reason?.trim() || "Not allowed here" }),
    checked: m.mode === current,
  }));
}

/** A choice's label in a select option; the value itself when it isn't listed. */
export function choiceLabel(spec: ModelOptionSpec, value: string | undefined): string | undefined {
  if (value === undefined) return undefined;
  return spec.choices?.find((c) => c.value === value)?.label ?? value;
}

/** The chip's words: `<shortName> · <reasoning choice>`, or the short name alone; none before a selection. */
export function chipText(page: PickerPage | undefined): string | undefined {
  if (!page) return undefined;
  const sel = page && selected(page);
  if (!sel) return undefined;
  const reasoning = reasoningOption(sel.model);
  const level = reasoning ? choiceLabel(reasoning, optionValue(reasoning, page.selection?.options)) : undefined;
  return level ? `${sel.model.shortName} · ${level}` : sel.model.shortName;
}

/** The page with a change shown at once, before the server answers. */
export function applyChange(page: PickerPage, change: PickerChange): PickerPage {
  return {
    ...page,
    ...(change.selection !== undefined ? { selection: change.selection } : {}),
    ...(change.favorites != null ? { favorites: change.favorites } : {}),
    ...(change.modelOrder != null ? { modelOrder: change.modelOrder } : {}),
    ...(change.hiddenModels != null ? { hiddenModels: change.hiddenModels } : {}),
  };
}

/** Every model the picker lists across instances once each (the first instance's name for one on several), for names. */
export function modelNames(page: PickerPage | undefined): { id: string; name: string }[] {
  const names: { id: string; name: string }[] = [];
  for (const i of page?.instances ?? [])
    for (const m of applyModelOrder(i.models, i.id, page?.modelOrder))
      if (!names.some((n) => n.id === m.id)) names.push({ id: m.id, name: m.name });
  return names;
}

/** A model a new session on a device can run, with its reasoning option (none: it takes no effort). */
export interface DeviceModel {
  id: string;
  name: string;
  reasoning?: ModelOptionSpec;
}

/**
 * The models a new session on `device` can run, from the room's picker: those of the instances on that device (every
 * instance's when none is there by that name), each once, in the picker's order.
 */
export function deviceModels(page: PickerPage | undefined, device: string): DeviceModel[] {
  const all = page?.instances ?? [];
  const here = all.filter((i) => i.device === device);
  const models: DeviceModel[] = [];
  for (const i of here.length > 0 ? here : all) {
    for (const m of applyModelOrder(i.models, i.id, page?.modelOrder)) {
      if (isModelHidden(page?.hiddenModels, { instanceId: i.id, model: m.id })) continue;
      if (models.some((d) => d.id === m.id)) continue;
      const reasoning = reasoningOption(m);
      models.push({ id: m.id, name: m.name, ...(reasoning ? { reasoning } : {}) });
    }
  }
  return models;
}

/** The reasoning choices the picker lists for `model` (any instance's), for naming an effort; none when it lists none. */
export function reasoningChoices(page: PickerPage | undefined, model: string | null | undefined): { value: string; label: string }[] {
  for (const i of page?.instances ?? []) {
    const m = i.models.find((x) => x.id === model);
    const choices = reasoningOption(m)?.choices;
    if (choices && choices.length > 0) return choices;
  }
  return [];
}

/** A model every room can default to (`defaultChat`): an account's model, named with the account. */
export interface DefaultChoice {
  key: ModelKey;
  label: string;
}

/** The models rooms can default to: each available account's, once each, in the picker's order. */
export function defaultChoices(page: PickerPage | undefined): DefaultChoice[] {
  const seen = new Set<string>();
  const out: DefaultChoice[] = [];
  for (const instance of page?.instances ?? []) {
    if (!instance.available) continue;
    for (const model of instance.models) {
      const id = `${instance.id}\n${model.id}`;
      if (seen.has(id)) continue;
      seen.add(id);
      out.push({ key: { instanceId: instance.id, model: model.id }, label: `${model.name} · ${instance.label}` });
    }
  }
  return out;
}

/** The default's line: its model's name and account when the picker lists it, its id when not, the server's own when none. */
export function defaultLine(page: PickerPage | undefined, current: ModelKey | null | undefined): string {
  if (!current) return "The server's first model";
  return defaultChoices(page).find((c) => sameKey(c.key, current))?.label ?? current.model;
}
