import { useSyncExternalStore } from "react";
import type { ModelSelection, PickerChange, PickerPage, ProviderPreferences } from "@/api/types.ts";
import { loadPreviewProviders, ownerOf, type ProvidersSource } from "./providersStore.ts";

let snapshot: { owner: unknown; pages: Record<number, PickerPage | null>; prefs: ProviderPreferences | null } = {
  owner: null,
  pages: {},
  prefs: null,
};
let fetched: Record<number, number> = {};
let prefsOwner: unknown = null;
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

export function loadPicker(src: ProvidersSource, room: number, maxAgeMs = 60_000): void {
  const owner = ownerOf(src);
  const client = src.client;
  if (!owner || (snapshot.owner === owner && Date.now() - (fetched[room] ?? 0) < maxAgeMs)) return;
  if (snapshot.owner !== owner) {
    snapshot = { owner, pages: {}, prefs: null };
    fetched = {};
    prefsOwner = null;
  }
  fetched[room] = Date.now();
  (src.preview || !client
    ? loadPreviewProviders().then((m) => m.previewPickerPage())
    : Promise.resolve().then(() => client.getPicker(room))
  ).then(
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
  if (!src.preview && client && typeof client.getProviderPreferences === "function" && prefsOwner !== owner) {
    prefsOwner = owner;
    Promise.resolve()
      .then(() => client.getProviderPreferences())
      .then(
        (prefs) => {
          if (snapshot.owner === owner && prefs) snapshot = { ...snapshot, prefs };
        },
        () => undefined,
      );
  }
}

export async function changePicker(src: ProvidersSource, room: number, change: PickerChange): Promise<void> {
  const owner = ownerOf(src);
  const before = snapshot.owner === owner ? snapshot.pages[room] : null;
  if (!before) return;
  const patch = sharedOf(change);
  const hasPrefs = Object.keys(patch).length > 0;
  const beforePages = snapshot.pages;
  const beforePrefs = snapshot.prefs;
  const optimisticRoom: PickerPage = { ...before, ...(change.selection ? { selection: change.selection } : {}), ...patch };
  snapshot = {
    owner,
    pages: hasPrefs ? syncPages({ ...beforePages, [room]: optimisticRoom }, patch) : { ...beforePages, [room]: optimisticRoom },
    prefs: hasPrefs ? { ...(beforePrefs ?? {}), favorites: optimisticRoom.favorites, ...sharedOf(optimisticRoom) } : beforePrefs,
  };
  emit();

  try {
    if (src.client && !src.preview) {
      const saved = await src.client.putPicker(room, change);
      if (snapshot.owner !== owner) return;
      const merged = { favorites: saved.favorites ?? optimisticRoom.favorites, ...sharedOf(optimisticRoom), ...sharedOf(saved) };
      const prefs =
        hasPrefs && typeof src.client.saveProviderPreferences === "function"
          ? await src.client.saveProviderPreferences({ ...(beforePrefs ?? {}), ...merged })
          : snapshot.prefs;
      if (snapshot.owner !== owner) return;
      const finalShared = { ...merged, ...(prefs ? sharedOf(prefs) : {}) };
      const roomPage = { ...saved, ...finalShared };
      snapshot = {
        owner,
        pages: hasPrefs ? syncPages({ ...snapshot.pages, [room]: roomPage }, finalShared) : { ...snapshot.pages, [room]: saved },
        prefs,
      };
      emit();
    }
  } catch (err) {
    if (snapshot.owner === owner) {
      snapshot = { owner, pages: beforePages, prefs: beforePrefs };
      emit();
    }
    throw err;
  }
}

export function resetPickerStore(): void {
  snapshot = { owner: null, pages: {}, prefs: null };
  fetched = {};
  prefsOwner = null;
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
