import { useSyncExternalStore } from "react";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { ProviderInstance, ProviderPatch, ProvidersPage } from "@/api/types.ts";
import { instanceKey } from "./providerModel.ts";

/** Where the providers page comes from: a server's client, or Preview Mode's fixtures. */
export interface ProvidersSource {
  client: OpenSecondApiClient | null;
  preview: boolean;
}

export interface ProvidersSnapshot {
  /** The client (or `preview`) the page belongs to, so a server switch never shows the last server's page. */
  owner: unknown;
  page: ProvidersPage | null;
  loading: boolean;
  error: string | null;
  /** When it was last fetched, or failed. */
  at: number;
}

const EMPTY: ProvidersSnapshot = { owner: null, page: null, loading: false, error: null, at: 0 };
let snapshot = EMPTY;
const listeners = new Set<() => void>();

function emit(next: Partial<ProvidersSnapshot>): void {
  snapshot = { ...snapshot, ...next };
  for (const l of listeners) l();
}

/** Whose data a source reads: Preview Mode's, or one server client's. */
export const ownerOf = (src: ProvidersSource): unknown => (src.preview ? "preview" : src.client);

/** Lazy loader for Preview Mode provider/pool/picker fixtures. */
export const loadPreviewProviders = () => import("@/state/previewProviders.ts");

/** The providers page for `src`, shared by every view that shows instances; empty until loaded. */
export function useProviders(src: ProvidersSource): ProvidersSnapshot {
  const snap = useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => snapshot,
  );
  return snap.owner && snap.owner === ownerOf(src) ? snap : EMPTY;
}

/** Loads the page unless it is loading or was fetched (or failed) less than `maxAgeMs` ago. */
export function loadProviders(src: ProvidersSource, maxAgeMs = 60_000): void {
  const owner = ownerOf(src);
  if (!owner || (snapshot.owner === owner && (snapshot.loading || Date.now() - snapshot.at < maxAgeMs))) return;
  if (snapshot.owner !== owner) snapshot = EMPTY;
  emit({ owner, loading: true, error: null });
  const done = (next: Partial<ProvidersSnapshot>) => snapshot.owner === owner && emit({ loading: false, at: Date.now(), ...next });
  const client = src.client;
  (src.preview || !client
    ? loadPreviewProviders().then((m) => m.previewProvidersPage())
    : Promise.resolve().then(() => client.getProviders())
  ).then(
    (page) => done(page?.descriptors && page.instances ? { page } : { error: "Could not load providers" }),
    (err: unknown) => done({ error: err instanceof Error ? err.message : "Could not load providers" }),
  );
}

/** Puts `instance` in the page in place of the one with its key (or last, when new), or takes it out with `remove`. */
export function put(instance: ProviderInstance, remove = false): void {
  const page = snapshot.page;
  const key = instanceKey(instance);
  const rest = page?.instances.filter((i) => instanceKey(i) !== key) ?? [];
  if (page)
    emit({
      page: {
        ...page,
        instances: remove
          ? rest
          : rest.length < page.instances.length
            ? page.instances.map((i) => (instanceKey(i) === key ? instance : i))
            : [...rest, instance],
      },
    });
}

/** Applies `patch` at once, then keeps what the server stored, or puts the instance back as it was and rethrows. */
export async function patchProviderInstance(src: ProvidersSource, instance: ProviderInstance, patch: ProviderPatch): Promise<void> {
  const optimistic: ProviderInstance = {
    ...instance,
    ...patch,
    accent: patch.accent ?? instance.accent,
    enabled: patch.enabled ?? instance.enabled,
    label: patch.label ?? instance.label,
    optIn: patch.optIn ?? instance.optIn,
    groups: patch.groups ?? instance.groups,
    groupsOnly: patch.groupsOnly ?? instance.groupsOnly,
  };
  put(optimistic);
  try {
    put(src.client && !src.preview ? await src.client.patchProvider(instance.device, instance.id, patch) : optimistic);
  } catch (err) {
    put(instance);
    throw err;
  }
}

/** Tests: forget the page. */
export function resetProvidersStore(): void {
  snapshot = EMPTY;
}
