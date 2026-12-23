import type {
  ModelKey,
  ModelOptionSpec,
  ModelSelection,
  PickerModel,
  PickerPage,
  ProviderDriver,
  ProviderInstance,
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

/** Every model the picker lists, once each, as select options: the ones on `device` when it has any. */
export function modelChoices(page: PickerPage | null | undefined, device?: string): { value: string; label: string }[] {
  const all = page?.instances ?? [];
  const on = all.filter((i) => i.device === device);
  const names = new Map<string, string>();
  for (const i of on.length ? on : all) for (const m of i.models) if (!names.has(m.id)) names.set(m.id, m.name);
  return [...names].map(([value, label]) => ({ value, label }));
}

/** The first model with id `id` the picker lists. */
export const findModel = (page: PickerPage | null | undefined, id: string): PickerModel | undefined =>
  page?.instances.flatMap((i) => i.models).find((m) => m.id === id);

/** The models rooms can default to: each available account's, once each, named with its account. */
export function defaultChatChoices(page: PickerPage | null | undefined): { key: ModelKey; label: string }[] {
  const seen = new Set<string>();
  const out: { key: ModelKey; label: string }[] = [];
  for (const i of page?.instances ?? []) {
    if (!i.available) continue;
    for (const m of i.models) {
      const id = `${i.id}\n${m.id}`;
      if (seen.has(id)) continue;
      seen.add(id);
      out.push({ key: { instanceId: i.id, model: m.id }, label: `${m.name} · ${i.label}` });
    }
  }
  return out;
}
