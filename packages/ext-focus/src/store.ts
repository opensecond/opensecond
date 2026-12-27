import type { FocusRoomStateResponse } from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel/host";
import { createFocusClient } from "./api";
import { previewFocusState } from "./model";

/** Shared room-scoped Focus state provider exposed to host rails and work strips. */
export interface RoomFocusStateProvider {
  subscribe(listener: () => void): () => void;
  getRoomState(roomId: number): FocusRoomStateResponse | null;
  publishRoomState(roomId: number, state: FocusRoomStateResponse | null): void;
  refreshRoom(roomId: number, signal?: AbortSignal): Promise<FocusRoomStateResponse | null>;
  ensureRoomLoaded(roomId: number): void;
  reset(): void;
  readonly getLoadedRoomIds?: () => readonly number[];
  readonly refreshAllLoaded?: (signal?: AbortSignal) => Promise<void>;
}

/** Configuration options for [`createFocusRoomStore`]. */
export interface FocusRoomStoreOptions {
  readonly preview?: () => boolean;
}

/**
 * Creates a platform-neutral store holding one copy of each room's Focus state, with per-room in-flight fetch
 * deduplication, generation-based reset invalidation, and optional preview-mode seeding.
 */
export function createFocusRoomStore(
  getHttp: () => HostHttpClient | undefined,
  options: FocusRoomStoreOptions = {},
): RoomFocusStateProvider {
  const byRoom = new Map<number, FocusRoomStateResponse>();
  const inFlight = new Map<number, Promise<FocusRoomStateResponse | null>>();
  const roomVersions = new Map<number, number>();
  const listeners = new Set<() => void>();
  let generation = 0;

  const isPreview = (): boolean => options.preview?.() ?? false;

  const emit = (): void => {
    for (const listener of listeners) {
      listener();
    }
  };

  const bumpRoomVersion = (roomId: number): void => {
    roomVersions.set(roomId, (roomVersions.get(roomId) ?? 0) + 1);
  };

  const publishRoomState = (roomId: number, state: FocusRoomStateResponse | null): void => {
    if (state !== null) {
      if (Object.is(byRoom.get(roomId), state)) return;
      byRoom.set(roomId, state);
      bumpRoomVersion(roomId);
      emit();
      return;
    }
    if (byRoom.delete(roomId)) {
      bumpRoomVersion(roomId);
      emit();
    }
  };

  const refreshRoom = (roomId: number, signal?: AbortSignal): Promise<FocusRoomStateResponse | null> => {
    if (isPreview()) {
      const existing = byRoom.get(roomId);
      if (existing !== undefined) {
        return Promise.resolve(existing);
      }
      const seeded = previewFocusState(roomId);
      publishRoomState(roomId, seeded);
      return Promise.resolve(seeded);
    }

    const active = inFlight.get(roomId);
    if (active !== undefined) {
      return active;
    }

    const http = getHttp();
    if (!http) {
      return Promise.resolve(byRoom.get(roomId) ?? null);
    }

    const reqGen = generation;
    const reqRoomVer = roomVersions.get(roomId) ?? 0;

    const task: Promise<FocusRoomStateResponse | null> = createFocusClient(http)
      .getState(roomId, signal)
      .then((next) => {
        if (reqGen !== generation) return null;
        if ((roomVersions.get(roomId) ?? 0) !== reqRoomVer) return byRoom.get(roomId) ?? null;
        if (!Object.is(byRoom.get(roomId), next)) {
          byRoom.set(roomId, next);
          emit();
        }
        return next;
      })
      .catch(() => (reqGen !== generation ? null : (byRoom.get(roomId) ?? null)))
      .finally(() => {
        if (inFlight.get(roomId) === task) {
          inFlight.delete(roomId);
        }
      });

    inFlight.set(roomId, task);
    return task;
  };

  const ensureRoomLoaded = (roomId: number): void => {
    if (isPreview()) {
      if (!byRoom.has(roomId)) {
        publishRoomState(roomId, previewFocusState(roomId));
      }
      return;
    }
    if (byRoom.has(roomId) || inFlight.has(roomId)) {
      return;
    }
    refreshRoom(roomId).catch(() => undefined);
  };

  const reset = (): void => {
    generation += 1;
    byRoom.clear();
    inFlight.clear();
    roomVersions.clear();
    emit();
  };

  const getLoadedRoomIds = (): readonly number[] => [...byRoom.keys()];

  const refreshAllLoaded = async (signal?: AbortSignal): Promise<void> => {
    const roomIds = [...byRoom.keys()];
    await Promise.all(roomIds.map((roomId) => refreshRoom(roomId, signal)));
  };

  return {
    subscribe(listener: () => void): () => void {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    getRoomState(roomId: number): FocusRoomStateResponse | null {
      return byRoom.get(roomId) ?? null;
    },
    publishRoomState,
    refreshRoom,
    ensureRoomLoaded,
    reset,
    getLoadedRoomIds,
    refreshAllLoaded,
  };
}
