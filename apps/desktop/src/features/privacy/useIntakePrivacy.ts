import { useCallback, useEffect, useSyncExternalStore } from "react";
import { ApiError, type OpenSecondApiClient } from "@/api/client.ts";
import type { IntakePrivacyConfig, IntakePrivacyUpdate } from "@/api/types.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import {
  DEFAULT_INTAKE_PRIVACY,
  isSourceLocalOnly,
  normalizeIntakePrivacy,
  withRoomLocalOnly,
  withSourceLocalOnly,
} from "./intakePrivacy.ts";

/**
 * `loading`: first read in flight. `ready`: the server's list. `preview`: the browser demo, kept in memory.
 * `unsupported`: the server is a release behind (404), so toggles show but can't save. `offline`: the read failed.
 */
export type IntakePrivacyStatus = "loading" | "ready" | "preview" | "unsupported" | "offline";

interface Snapshot {
  config: IntakePrivacyConfig;
  status: IntakePrivacyStatus;
  saving: boolean;
  error: string | null;
}

type Listener = () => void;

/** One shared copy per server client, so the Apps page, a connection's detail and Settings agree. */
class IntakePrivacyStore {
  private snap: Snapshot;
  private listeners = new Set<Listener>();
  private loading: Promise<void> | null = null;

  constructor(
    private readonly client: OpenSecondApiClient | null,
    preview: boolean,
  ) {
    this.snap = {
      config: DEFAULT_INTAKE_PRIVACY,
      status: preview || !client ? "preview" : "loading",
      saving: false,
      error: null,
    };
  }

  subscribe = (fn: Listener) => {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  };

  get = () => this.snap;

  private set(next: Partial<Snapshot>) {
    this.snap = { ...this.snap, ...next };
    for (const fn of this.listeners) fn();
  }

  load(): Promise<void> {
    if (!this.client || this.snap.status === "preview") return Promise.resolve();
    this.loading ??= this.client
      .getIntakePrivacy()
      .then((raw) => this.set({ config: normalizeIntakePrivacy(raw), status: "ready", error: null }))
      .catch((err: unknown) => {
        const unsupported = err instanceof ApiError && (err.status === 404 || err.status === 405);
        this.set({ status: unsupported ? "unsupported" : "offline" });
      })
      .finally(() => {
        this.loading = null;
      });
    return this.loading;
  }

  /** Optimistic: shows the change at once, saves it, and puts it back if the save fails. */
  async update(patch: IntakePrivacyUpdate): Promise<boolean> {
    const before = this.snap.config;
    const next = normalizeIntakePrivacy({
      localOnlyChats: patch.localOnlyChats ?? before.localOnlyChats,
      localOnlySources: patch.localOnlySources ?? before.localOnlySources,
      localOnlyRooms: patch.localOnlyRooms ?? before.localOnlyRooms,
      chatRoomOverrides: patch.chatRoomOverrides ?? before.chatRoomOverrides,
      sourceRoomOverrides: patch.sourceRoomOverrides ?? before.sourceRoomOverrides,
    });
    if (this.snap.status === "preview") {
      this.set({ config: next });
      return true;
    }
    if (!this.client || this.snap.status === "unsupported") {
      this.set({ error: "This server can't keep apps local yet. Update OpenSecond on it first." });
      return false;
    }
    this.set({ config: next, saving: true, error: null });
    try {
      const saved = await this.client.setIntakePrivacy(patch);
      this.set({ config: normalizeIntakePrivacy(saved ?? next), saving: false, status: "ready" });
      return true;
    } catch (err) {
      this.set({
        config: before,
        saving: false,
        error: err instanceof Error && err.message ? err.message : "Couldn't save. Nothing changed.",
      });
      return false;
    }
  }
}

let stores = new WeakMap<object, IntakePrivacyStore>();
let previewStore: IntakePrivacyStore | null = null;

function storeFor(client: OpenSecondApiClient | null, preview: boolean): IntakePrivacyStore {
  if (preview || !client) {
    previewStore ??= new IntakePrivacyStore(null, true);
    return previewStore;
  }
  let store = stores.get(client);
  if (!store) {
    store = new IntakePrivacyStore(client, false);
    stores.set(client, store);
  }
  return store;
}

/** Forgets every cached copy (tests, and after signing out). */
export function resetIntakePrivacyStores(): void {
  stores = new WeakMap();
  previewStore = null;
}

export interface IntakePrivacyApi extends Snapshot {
  isLocalOnly: (keys: string | readonly string[]) => boolean;
  setSourceLocalOnly: (key: string, localOnly: boolean) => Promise<boolean>;
  setRoomLocalOnly: (roomId: number, localOnly: boolean) => Promise<boolean>;
  /** Saves the fields given; the rest stay as saved. */
  save: (patch: IntakePrivacyUpdate) => Promise<boolean>;
  reload: () => Promise<void>;
  /** The toggles can save. */
  canSave: boolean;
}

/** Reads and changes what stays on this computer (`/api/privacy/intake`). */
export function useIntakePrivacy(): IntakePrivacyApi {
  const client = useWorkspace((s) => s.getClient());
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  const store = storeFor(client, preview);
  const snap = useSyncExternalStore(store.subscribe, store.get, store.get);

  useEffect(() => {
    if (snap.status === "loading") store.load().catch(() => undefined);
  }, [snap.status, store]);

  const isLocalOnly = useCallback((keys: string | readonly string[]) => isSourceLocalOnly(snap.config, keys), [snap.config]);
  const setSourceLocalOnly = useCallback(
    (key: string, localOnly: boolean) =>
      store.update({ localOnlySources: withSourceLocalOnly(store.get().config, key, localOnly).localOnlySources }),
    [store],
  );
  const setRoomLocalOnly = useCallback(
    (roomId: number, localOnly: boolean) =>
      store.update({ localOnlyRooms: withRoomLocalOnly(store.get().config, roomId, localOnly).localOnlyRooms }),
    [store],
  );
  const save = useCallback((patch: IntakePrivacyUpdate) => store.update(patch), [store]);
  const reload = useCallback(() => store.load(), [store]);

  return {
    ...snap,
    isLocalOnly,
    setSourceLocalOnly,
    setRoomLocalOnly,
    save,
    reload,
    canSave: snap.status === "ready" || snap.status === "preview",
  };
}
