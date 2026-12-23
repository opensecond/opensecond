import { useSyncExternalStore } from "react";
import type {
  AgentBrainView,
  ComputePoliciesPage,
  ModelSelection,
  PickerChange,
  PickerPage,
  PoolsPage,
  ProviderPreferences,
  ProvidersPage,
} from "@/api/types.ts";
import { buildBrainWriteForSelection, composePickerPage } from "./providerModel.ts";
import { loadPreviewProviders, ownerOf, type ProvidersSource } from "./providersStore.ts";

let snapshot: {
  owner: unknown;
  pages: Record<number, PickerPage | null>;
  providers: ProvidersPage | null;
  prefs: ProviderPreferences | null;
  brains: Record<string, AgentBrainView | null>;
} = {
  owner: null,
  pages: {},
  providers: null,
  prefs: null,
  brains: {},
};
let fetched: Record<number, number> = {};
const listeners = new Set<() => void>();
const emit = () => {
  for (const l of listeners) l();
};

const sharedOf = (
  p: Partial<PickerPage> | Partial<PickerChange>,
): Pick<Partial<PickerPage>, "favorites" | "modelOrder" | "hiddenModels"> => ({
  ...(p.favorites != null ? { favorites: p.favorites } : {}),
  ...(p.modelOrder != null ? { modelOrder: p.modelOrder } : {}),
  ...(p.hiddenModels != null ? { hiddenModels: p.hiddenModels } : {}),
});

function syncPages(pages: Record<number, PickerPage | null>, shared: Partial<PickerPage>): Record<number, PickerPage | null> {
  const next: Record<number, PickerPage | null> = {};
  for (const [k, page] of Object.entries(pages)) next[Number(k)] = page ? { ...page, ...shared } : page;
  return next;
}

export function usePicker(src: ProvidersSource, room: number): PickerPage | null | undefined {
  const snap = useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => snapshot,
  );
  return snap.owner === ownerOf(src) ? snap.pages[room] : undefined;
}

function optionalCall<T>(fn: (() => Promise<T>) | undefined): Promise<T | undefined> {
  if (!fn) return Promise.resolve(undefined);
  return Promise.resolve()
    .then(fn)
    .catch(() => undefined);
}

/** Loads a room's composed picker page from canonical providers, preferences, pools, brain, and policies endpoints. */
export function loadPicker(src: ProvidersSource, room: number, maxAgeMs = 60_000, agentId = "main"): void {
  const owner = ownerOf(src);
  const client = src.client;
  if (!owner || (snapshot.owner === owner && Date.now() - (fetched[room] ?? 0) < maxAgeMs)) return;
  if (snapshot.owner !== owner) {
    snapshot = { owner, pages: {}, providers: null, prefs: null, brains: {} };
    fetched = {};
  }
  fetched[room] = Date.now();
  if (src.preview || !client) {
    loadPreviewProviders()
      .then((m) => m.previewPickerPage())
      .then(
        (page) => {
          if (snapshot.owner !== owner) return;
          snapshot = { ...snapshot, pages: { ...snapshot.pages, [room]: page?.instances ? page : null } };
          emit();
        },
        () => {
          if (snapshot.owner !== owner) return;
          snapshot = { ...snapshot, pages: { ...snapshot.pages, [room]: null } };
          emit();
        },
      );
    return;
  }

  const providersTask = Promise.resolve().then(() => client.getProviders());
  const prefsTask = optionalCall<ProviderPreferences>(
    typeof client.getProviderPreferences === "function" ? () => client.getProviderPreferences() : undefined,
  );
  const poolsTask = optionalCall<PoolsPage>(typeof client.getPools === "function" ? () => client.getPools() : undefined);
  const brainTask = optionalCall<AgentBrainView>(
    typeof client.getAgentBrain === "function" ? () => client.getAgentBrain(agentId) : undefined,
  );
  const policiesTask = optionalCall<ComputePoliciesPage>(
    typeof client.listComputePolicies === "function" ? () => client.listComputePolicies() : undefined,
  );

  Promise.all([providersTask, prefsTask, poolsTask, brainTask, policiesTask]).then(
    ([providers, prefs, pools, brain, policies]) => {
      if (snapshot.owner !== owner) return;
      const effectivePrefs = prefs ?? snapshot.prefs;
      const page = composePickerPage({
        providers: providers?.instances ? providers : undefined,
        preferences: effectivePrefs,
        pools,
        brain: brain ?? snapshot.brains[agentId] ?? null,
        policies,
      });
      snapshot = {
        owner,
        providers: providers?.instances ? providers : snapshot.providers,
        prefs: effectivePrefs ?? null,
        brains: brain !== undefined ? { ...snapshot.brains, [agentId]: brain } : snapshot.brains,
        pages: { ...snapshot.pages, [room]: page ?? null },
      };
      emit();
    },
    () => {
      if (snapshot.owner !== owner) return;
      snapshot = { ...snapshot, pages: { ...snapshot.pages, [room]: null } };
      emit();
    },
  );
}

/**
 * Applies a picker change purely via canonical endpoints:
 * - `favorites` / `modelOrder` / `hiddenModels` → `PUT /api/providers/preferences`
 * - `selection` → `PUT /api/agents/{id}/brain`
 * - `startAfresh` → `POST /api/rooms/{id}/session/reset`
 */
export async function changePicker(src: ProvidersSource, room: number, change: PickerChange, agentId = "main"): Promise<void> {
  const owner = ownerOf(src);
  const before = snapshot.owner === owner ? snapshot.pages[room] : null;
  if (!before) return;
  const patch = sharedOf(change);
  const hasPrefs = Object.keys(patch).length > 0;
  const beforePages = snapshot.pages;
  const beforePrefs = snapshot.prefs;
  const beforeBrains = snapshot.brains;
  const optimisticRoom: PickerPage = { ...before, ...(change.selection ? { selection: change.selection } : {}), ...patch };
  snapshot = {
    ...snapshot,
    owner,
    pages: hasPrefs ? syncPages({ ...beforePages, [room]: optimisticRoom }, patch) : { ...beforePages, [room]: optimisticRoom },
    prefs: hasPrefs ? { ...(beforePrefs ?? {}), favorites: optimisticRoom.favorites, ...sharedOf(optimisticRoom) } : beforePrefs,
  };
  emit();

  try {
    if (src.client && !src.preview) {
      let nextPrefs = snapshot.prefs;
      if (hasPrefs) {
        const basePrefs =
          beforePrefs ??
          (typeof src.client.getProviderPreferences === "function" ? await src.client.getProviderPreferences().catch(() => null) : null);
        const merged: ProviderPreferences = {
          ...(basePrefs ?? {}),
          favorites: patch.favorites ?? basePrefs?.favorites ?? optimisticRoom.favorites,
          ...(patch.modelOrder !== undefined ? { modelOrder: patch.modelOrder } : {}),
          ...(patch.hiddenModels !== undefined ? { hiddenModels: patch.hiddenModels } : {}),
        };
        nextPrefs = await src.client.saveProviderPreferences(merged);
        if (snapshot.owner !== owner) return;
      }

      let nextBrain = beforeBrains[agentId];
      if (change.selection) {
        const write = buildBrainWriteForSelection({
          selection: change.selection,
          providers: snapshot.providers,
          brain: beforeBrains[agentId] ?? null,
        });
        nextBrain = await src.client.putAgentBrain(agentId, write);
        if (snapshot.owner !== owner) return;
      }

      if (change.startAfresh) {
        await src.client.resetRoomSession(room);
        if (snapshot.owner !== owner) return;
      }

      const finalShared = nextPrefs ? sharedOf(nextPrefs) : patch;
      const roomPage: PickerPage = {
        ...optimisticRoom,
        ...finalShared,
      };
      snapshot = {
        ...snapshot,
        owner,
        pages: hasPrefs ? syncPages({ ...snapshot.pages, [room]: roomPage }, finalShared) : { ...snapshot.pages, [room]: roomPage },
        prefs: nextPrefs,
        brains: change.selection && nextBrain !== undefined ? { ...snapshot.brains, [agentId]: nextBrain } : snapshot.brains,
      };
      emit();
    }
  } catch (err) {
    if (snapshot.owner === owner) {
      snapshot = { ...snapshot, owner, pages: beforePages, prefs: beforePrefs, brains: beforeBrains };
      emit();
    }
    throw err;
  }
}

export function resetPickerStore(): void {
  snapshot = { owner: null, pages: {}, providers: null, prefs: null, brains: {} };
  fetched = {};
}

/** Sets the model of every room with no pick of its own (`defaultChat`), over freshly read preferences so nothing else is overwritten; the rooms' pages are read again. */
export async function saveDefaultChat(src: ProvidersSource, selection: ModelSelection | null): Promise<ProviderPreferences | null> {
  const owner = ownerOf(src);
  const client = src.client;
  if (src.preview || !client) return null;
  const fresh = await client.getProviderPreferences();
  const saved = await client.saveProviderPreferences({ ...fresh, defaultChat: selection });
  if (snapshot.owner === owner) {
    snapshot = { ...snapshot, prefs: saved };
    fetched = {};
    emit();
  }
  return saved;
}
