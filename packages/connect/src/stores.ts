import { defaultRandomBytes, type RandomBytes } from "./bytes";
import { decodeBase64Url, encodeBase64Url } from "./encoding";
import { parseRelayUrl } from "./hosts";
import type { RouteList } from "./probe";
import type { TicketStore } from "./relay/transport";
import type { RelayTicket } from "./sealed/record";
import { type CandidateRoute, isRelayRoute, routeEntriesFromUrls } from "./routes/known";
import { codeHashOfTyped, deviceKeyStatement } from "./statements";
import {
  ed25519PublicKey,
  type InMemoryStaticKey,
  signEd25519,
  STATIC_KEY_LIFETIME_MS,
  staticKeyFromSecret,
  type StaticKeyHandle,
} from "./signature";

/** An app's encrypted key-value storage (a phone's secure store, the desktop's encrypted vault). */
export interface KeyValueStorage {
  getItem(key: string): Promise<string | null>;
  setItem(key: string, value: string): Promise<void>;
  deleteItem(key: string): Promise<void>;
}

/** The storage key of a device's Ed25519 identity seed. */
export const DEVICE_IDENTITY_KEY = "opensecond.device.identity.v1";

/**
 * Its key before the rename (Emberhut is now OpenSecond). A seed kept there is the device's identity still: it is read
 * when there is none under the current key and copied there, so the Homes that pinned it keep knowing the device.
 */
export const LEGACY_DEVICE_IDENTITY_KEY = "emberhut.device.identity.v1";

export interface DeviceKeyProof {
  publicKey: string;
  keySignature: string;
}

export interface DeviceKeyStore {
  getIdentitySeed(): Promise<Uint8Array>;
  getPublicKey(): Promise<Uint8Array>;
  getStaticKey(): Promise<StaticKeyHandle>;
  signDeviceKeyProof(machineId: string, code: string): Promise<DeviceKeyProof>;
}

/**
 * A device's lasting Ed25519 identity key, kept in `storage` and made on first use, and the X25519 static key its
 * sealed sessions use, signed by the identity key and renewed before it runs out.
 */
export function createDeviceKeyStore(
  storage: KeyValueStorage,
  random: RandomBytes = defaultRandomBytes,
  now: () => number = () => Date.now(),
): DeviceKeyStore {
  let cachedSeed: Uint8Array | null = null;
  let loadingSeed: Promise<Uint8Array> | null = null;
  let cachedStaticKey: InMemoryStaticKey | null = null;

  async function loadOrCreateSeed(): Promise<Uint8Array> {
    if (cachedSeed !== null) return cachedSeed;
    const raw = await storage.getItem(DEVICE_IDENTITY_KEY);
    if (raw !== null) {
      const decoded = decodeBase64Url(raw, 32);
      if (decoded.ok) {
        cachedSeed = decoded.bytes;
        return cachedSeed;
      }
    } else {
      const legacy = await storage.getItem(LEGACY_DEVICE_IDENTITY_KEY);
      const decoded = legacy === null ? null : decodeBase64Url(legacy, 32);
      if (decoded?.ok) {
        // Copied, not moved: the old key stays until nothing from before the rename needs it.
        await storage.setItem(DEVICE_IDENTITY_KEY, encodeBase64Url(decoded.bytes));
        cachedSeed = decoded.bytes;
        return cachedSeed;
      }
    }
    const created = random(32);
    await storage.setItem(DEVICE_IDENTITY_KEY, encodeBase64Url(created));
    cachedSeed = created;
    return created;
  }

  function getIdentitySeed(): Promise<Uint8Array> {
    if (cachedSeed !== null) return Promise.resolve(cachedSeed);
    if (loadingSeed !== null) return loadingSeed;
    loadingSeed = loadOrCreateSeed().finally(() => {
      loadingSeed = null;
    });
    return loadingSeed;
  }

  async function getPublicKey(): Promise<Uint8Array> {
    return ed25519PublicKey(await getIdentitySeed());
  }

  async function getStaticKey(): Promise<StaticKeyHandle> {
    const nowMs = now();
    if (cachedStaticKey !== null && !cachedStaticKey.isDue(nowMs) && cachedStaticKey.expires > nowMs) {
      return cachedStaticKey;
    }
    const seed = await getIdentitySeed();
    cachedStaticKey = staticKeyFromSecret(seed, "device", random(32), nowMs + STATIC_KEY_LIFETIME_MS);
    return cachedStaticKey;
  }

  async function signDeviceKeyProof(machineId: string, code: string): Promise<DeviceKeyProof> {
    const seed = await getIdentitySeed();
    const signature = signEd25519(seed, deviceKeyStatement(machineId, codeHashOfTyped(code)));
    return { publicKey: encodeBase64Url(ed25519PublicKey(seed)), keySignature: encodeBase64Url(signature) };
  }

  return { getIdentitySeed, getPublicKey, getStaticKey, signDeviceKeyProof };
}

interface PersistedTicket {
  id: string;
  expires: number;
  signature: string;
}

/** Persisted X25519 static public key and expiry for one paired machine. */
export interface PersistedMachineStaticKey {
  keyB64: string;
  expiresMs: number;
}

/** What a device keeps about one machine: its id, its pinned key, its routes, the sealed versions and relay tickets. */
export interface PersistedRelayState {
  machineId: string | null;
  pinnedKeyB64: string | null;
  machineStaticKeyB64?: string | null;
  machineStaticExpiresMs?: number | null;
  machineStaticKeys?: Record<string, PersistedMachineStaticKey>;
  routes: CandidateRoute[];
  sealed: number[];
  tickets: Record<string, PersistedTicket>;
}

const emptyRelayState = (): PersistedRelayState => ({
  machineId: null,
  pinnedKeyB64: null,
  machineStaticKeyB64: null,
  machineStaticExpiresMs: null,
  machineStaticKeys: {},
  routes: [],
  sealed: [],
  tickets: {},
});

export interface RelayStore {
  load(): Promise<PersistedRelayState>;
  getState(): PersistedRelayState;
  getPinnedKeyBytes(): Uint8Array | null;
  getPinnedStaticKey(nowMs?: number, machineId?: string | null): Uint8Array | null;
  saveMachineStaticKey(staticKey: Uint8Array, expiresMs: number, machineId?: string | null): Promise<void>;
  clearMachineStaticKey(machineId?: string | null): Promise<void>;
  hasRelayRoute(): boolean;
  getTicketStore(): TicketStore;
  saveRouteList(list: RouteList, explicitUrls?: readonly string[]): Promise<void>;
  saveRelayPin(machineId: string, publicKey: Uint8Array, relayUrl: string, explicitUrls?: readonly string[]): Promise<void>;
  /** Updates the stored relay route to `relayUrl` (preserving direct routes); returns true if changed. */
  setRelayUrl(relayUrl: string): Promise<boolean>;
  clear(): Promise<void>;
}

/** One machine's learned routes, sealed versions, key pin and relay reconnect tickets, kept in `storage` under `storageKey`. */
export function createRelayStore(storage: KeyValueStorage, storageKey: string): RelayStore {
  let state: PersistedRelayState = emptyRelayState();
  let loaded = false;
  let loadPromise: Promise<PersistedRelayState> | null = null;
  let writeChain: Promise<void> = Promise.resolve();

  function persist(snapshot: PersistedRelayState): Promise<void> {
    writeChain = writeChain.then(() => storage.setItem(storageKey, JSON.stringify(snapshot))).catch(() => undefined);
    return writeChain;
  }

  async function doLoad(): Promise<PersistedRelayState> {
    if (loaded) return state;
    try {
      const raw = await storage.getItem(storageKey);
      if (raw !== null) {
        const parsed = JSON.parse(raw) as Partial<PersistedRelayState>;
        const machineStaticKeys: Record<string, PersistedMachineStaticKey> = {};
        if (parsed.machineStaticKeys && typeof parsed.machineStaticKeys === "object") {
          for (const [id, entry] of Object.entries(parsed.machineStaticKeys)) {
            if (entry && typeof entry === "object" && typeof entry.keyB64 === "string" && typeof entry.expiresMs === "number") {
              machineStaticKeys[id] = { keyB64: entry.keyB64, expiresMs: entry.expiresMs };
            }
          }
        }
        state = {
          machineId: typeof parsed.machineId === "string" ? parsed.machineId : null,
          pinnedKeyB64: typeof parsed.pinnedKeyB64 === "string" ? parsed.pinnedKeyB64 : null,
          machineStaticKeyB64: typeof parsed.machineStaticKeyB64 === "string" ? parsed.machineStaticKeyB64 : null,
          machineStaticExpiresMs: typeof parsed.machineStaticExpiresMs === "number" ? parsed.machineStaticExpiresMs : null,
          machineStaticKeys,
          routes: Array.isArray(parsed.routes) ? parsed.routes : [],
          sealed: Array.isArray(parsed.sealed) ? parsed.sealed : [],
          tickets: parsed.tickets && typeof parsed.tickets === "object" ? parsed.tickets : {},
        };
      }
    } catch {
      state = emptyRelayState();
    }
    loaded = true;
    return state;
  }

  function load(): Promise<PersistedRelayState> {
    if (loaded) return Promise.resolve(state);
    loadPromise ??= doLoad().finally(() => {
      loadPromise = null;
    });
    return loadPromise;
  }

  function getPinnedKeyBytes(): Uint8Array | null {
    if (state.pinnedKeyB64 === null) return null;
    const dec = decodeBase64Url(state.pinnedKeyB64, 32);
    return dec.ok ? dec.bytes : null;
  }

  function getPinnedStaticKey(nowMs: number = Date.now(), machineId?: string | null): Uint8Array | null {
    const targetId = machineId ?? state.machineId;
    if (targetId && state.machineStaticKeys) {
      const entry = state.machineStaticKeys[targetId];
      if (entry) {
        if (entry.expiresMs <= nowMs) return null;
        const dec = decodeBase64Url(entry.keyB64, 32);
        return dec.ok ? dec.bytes : null;
      }
    }
    const allowLegacy = machineId === undefined || machineId === null || machineId === state.machineId;
    if (!allowLegacy || !state.machineStaticKeyB64) return null;
    if (typeof state.machineStaticExpiresMs === "number" && state.machineStaticExpiresMs <= nowMs) {
      return null;
    }
    const dec = decodeBase64Url(state.machineStaticKeyB64, 32);
    return dec.ok ? dec.bytes : null;
  }

  async function saveMachineStaticKey(staticKey: Uint8Array, expiresMs: number, machineId?: string | null): Promise<void> {
    await load();
    if (staticKey.length !== 32) return;
    const keyB64 = encodeBase64Url(staticKey);
    const targetId = machineId ?? state.machineId;
    const nextKeys: Record<string, PersistedMachineStaticKey> = { ...(state.machineStaticKeys ?? {}) };
    if (targetId) {
      nextKeys[targetId] = { keyB64, expiresMs };
    }
    const updateTopLevel = targetId === null || targetId === state.machineId;
    state = {
      ...state,
      machineStaticKeys: nextKeys,
      ...(updateTopLevel ? { machineStaticKeyB64: keyB64, machineStaticExpiresMs: expiresMs } : {}),
    };
    await persist(state);
  }

  async function clearMachineStaticKey(machineId?: string | null): Promise<void> {
    await load();
    const targetId = machineId ?? state.machineId;
    let changed = false;
    const nextKeys: Record<string, PersistedMachineStaticKey> = { ...(state.machineStaticKeys ?? {}) };
    if (targetId && targetId in nextKeys) {
      delete nextKeys[targetId];
      changed = true;
    }
    const clearTopLevel = targetId === null || targetId === state.machineId;
    if (clearTopLevel && (state.machineStaticKeyB64 !== null || state.machineStaticExpiresMs !== null)) {
      changed = true;
    }
    if (!changed) return;
    state = {
      ...state,
      machineStaticKeys: nextKeys,
      ...(clearTopLevel ? { machineStaticKeyB64: null, machineStaticExpiresMs: null } : {}),
    };
    await persist(state);
  }

  function hasRelayRoute(): boolean {
    return (
      state.routes.some((route) => isRelayRoute(route)) && (state.sealed.length === 0 ? true : state.sealed.some((v) => v === 1 || v === 2))
    );
  }

  const ticketStore: TicketStore = {
    async get(machineId, relayDomain, nowMs) {
      await load();
      const key = `${machineId}@${relayDomain}`;
      const raw = state.tickets[key];
      if (!raw || raw.expires <= nowMs) {
        if (raw) {
          delete state.tickets[key];
          await persist(state);
        }
        return null;
      }
      const id = decodeBase64Url(raw.id, 16);
      const sig = decodeBase64Url(raw.signature, 64);
      if (!id.ok || !sig.ok) return null;
      return { id: id.bytes, expires: raw.expires, signature: sig.bytes };
    },
    async set(machineId, relayDomain, ticket: RelayTicket) {
      await load();
      state.tickets[`${machineId}@${relayDomain}`] = {
        id: encodeBase64Url(ticket.id),
        expires: ticket.expires,
        signature: encodeBase64Url(ticket.signature),
      };
      await persist(state);
    },
    async clear(machineId, relayDomain) {
      await load();
      const key = `${machineId}@${relayDomain}`;
      if (key in state.tickets) {
        delete state.tickets[key];
        await persist(state);
      }
    },
  };

  async function saveRouteList(list: RouteList, explicitUrls: readonly string[] = []): Promise<void> {
    await load();
    const explicitSet = new Set(explicitUrls);
    const merged: CandidateRoute[] = list.routes.map((entry) => ({
      kind: entry.kind,
      url: entry.url,
      label: entry.label,
      up: entry.up,
      explicit: explicitSet.has(entry.url),
    }));
    for (const extra of routeEntriesFromUrls(explicitUrls, true)) {
      if (!merged.some((r) => r.url === extra.url)) merged.push(extra);
    }
    const machineChanged = state.machineId !== null && state.machineId !== list.id;
    const syncedStatic = machineChanged ? state.machineStaticKeys?.[list.id] : undefined;
    state = {
      ...state,
      machineId: list.id,
      pinnedKeyB64: list.publicKeyB64,
      ...(machineChanged
        ? {
            machineStaticKeyB64: syncedStatic?.keyB64 ?? null,
            machineStaticExpiresMs: syncedStatic?.expiresMs ?? null,
          }
        : {}),
      routes: merged,
      sealed: [...list.sealed],
    };
    await persist(state);
  }

  async function saveRelayPin(
    machineId: string,
    publicKey: Uint8Array,
    relayUrl: string,
    explicitUrls: readonly string[] = [],
  ): Promise<void> {
    await load();
    const nextRoutes: CandidateRoute[] = [...state.routes];
    for (const candidate of routeEntriesFromUrls([relayUrl, ...explicitUrls], true)) {
      if (!nextRoutes.some((r) => r.url === candidate.url)) nextRoutes.push(candidate);
    }
    const machineChanged = state.machineId !== null && state.machineId !== machineId;
    const syncedStatic = machineChanged ? state.machineStaticKeys?.[machineId] : undefined;
    state = {
      ...state,
      machineId,
      pinnedKeyB64: encodeBase64Url(publicKey),
      ...(machineChanged
        ? {
            machineStaticKeyB64: syncedStatic?.keyB64 ?? null,
            machineStaticExpiresMs: syncedStatic?.expiresMs ?? null,
          }
        : {}),
      routes: nextRoutes,
      sealed: state.sealed.length > 0 ? state.sealed : [1],
    };
    await persist(state);
  }

  async function setRelayUrl(relayUrl: string): Promise<boolean> {
    await load();
    const parsed = parseRelayUrl(relayUrl);
    if (!parsed) return false;
    if (state.machineId !== null && parsed.machineId !== state.machineId) return false;
    const existingRelays = state.routes.filter((r) => isRelayRoute(r));
    if (existingRelays.length === 1 && existingRelays[0]!.url === parsed.url) {
      return false;
    }
    const directRoutes = state.routes.filter((r) => !isRelayRoute(r));
    state = {
      ...state,
      routes: [...directRoutes, { kind: "relay", url: parsed.url, label: null, up: true, explicit: true }],
    };
    await persist(state);
    return true;
  }

  async function clear(): Promise<void> {
    state = emptyRelayState();
    loaded = true;
    await storage.deleteItem(storageKey).catch(() => undefined);
  }

  return {
    load,
    getState: () => state,
    getPinnedKeyBytes,
    getPinnedStaticKey,
    saveMachineStaticKey,
    clearMachineStaticKey,
    hasRelayRoute,
    getTicketStore: () => ticketStore,
    saveRouteList,
    saveRelayPin,
    setRelayUrl,
    clear,
  };
}
