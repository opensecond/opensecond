import {
  planStage2RoomBatches,
  STAGE2_MAX_ROOMS_CELLULAR,
  STAGE2_MAX_ROOMS_FAST,
  STAGE2_MAX_ROOMS_SLOW,
  type PlanStage2RoomBatchesParams,
} from "./bootstrap";
import { resolveNetworkPrefetchBudget, type NetworkPrefetchBudget, type ResolvePrefetchBudgetInput } from "./prefetchPolicy";
import { createSseGapTracker, DEFAULT_GAP_GRACE_MS, type ReceiveOutcome } from "./sseGapTracker";
import { createSyncClient, type SyncHttp } from "./syncEndpoint";
import type { SyncEnvelope, SyncSseEvent } from "./syncTypes";

const DEFAULT_MAX_DELTA_PAGES = 50;

export type DeltaSyncEnvelopeResult = { appliedSeq?: number | null; lastSeq?: number | null } | void;

export interface DeltaSyncCoordinatorDeps {
  http: SyncHttp;
  applyEnvelope: (
    serverId: string,
    envelope: SyncEnvelope,
    etag: string | null,
  ) => Promise<DeltaSyncEnvelopeResult> | DeltaSyncEnvelopeResult;
  onSseEvent: (serverId: string, event: SyncSseEvent) => void;
  onReset?: (serverId: string, envelope: SyncEnvelope) => void;
  onSyncError?: (serverId: string, error: unknown) => void;
  canSync?: () => boolean;
  supportsZstdDictV1?: () => boolean;
  gapGraceMs?: number;
  maxDeltaPages?: number;
  timers?: Pick<typeof globalThis, "setTimeout" | "clearTimeout">;
}

export interface DeltaSyncOnceOptions {
  rooms?: readonly number[];
  limit?: number;
  roomsLimit?: number;
  messagesPerRoom?: number;
  includeSummaries?: boolean;
  signal?: AbortSignal;
}

export type DeltaSyncOnceResult =
  | { kind: "ok"; pages: number; lastSeq: number; reset: boolean; etag: string | null }
  | { kind: "not_modified"; lastSeq: number; etag: string | null }
  | { kind: "unsupported" }
  | { kind: "skipped" };

export interface DeltaSyncCoordinatorState {
  serverId: string | null;
  lastSeq: number;
  etag: string | null;
  syncSupported: boolean;
  bufferedCount: number;
}

export interface DeltaSyncPlanStage2Params extends ResolvePrefetchBudgetInput, Omit<PlanStage2RoomBatchesParams, "maxRooms"> {
  maxRooms?: number;
}

export interface DeltaSyncStage2Plan {
  budget: NetworkPrefetchBudget;
  maxRooms: number;
  batches: number[][];
}

export interface SetServerInitialState {
  lastSeq?: number;
  etag?: string | null;
}

/**
 * Pure Layer 2 coordinator composing `createSyncClient`, `createSseGapTracker`,
 * `planStage2RoomBatches`, and `resolveNetworkPrefetchBudget`.
 *
 * Explicit `syncOnce()` calls invoke `onSyncError` and rethrow on failure so callers can
 * surface or retry errors; automatic gap-timer catch-up invokes `syncOnce()` and suppresses
 * the rethrown rejection after `onSyncError` runs.
 */
export function createDeltaSyncCoordinator(deps: DeltaSyncCoordinatorDeps) {
  const maxDeltaPages = Math.max(1, deps.maxDeltaPages ?? DEFAULT_MAX_DELTA_PAGES);
  const syncClient = createSyncClient(deps.http, {
    supportsZstdDictV1: deps.supportsZstdDictV1,
  });

  let activeServerId: string | null = null;
  let lastSeq = 0;
  let etag: string | null = null;
  let syncSupported = true;
  let generation = 0;
  let inFlight: Promise<DeltaSyncOnceResult> | null = null;
  let inFlightGeneration = -1;

  const gapTracker = createSseGapTracker<SyncSseEvent>({
    initialSeq: 0,
    gapGraceMs: deps.gapGraceMs ?? DEFAULT_GAP_GRACE_MS,
    timers: deps.timers,
    onApply: (event, seq) => {
      if (activeServerId === null) return;
      if (seq !== null && seq > lastSeq) {
        lastSeq = seq;
      }
      deps.onSseEvent(activeServerId, event);
    },
    onGapDetected: () => {
      if (activeServerId === null || !syncSupported || deps.canSync?.() === false) return;
      syncOnce().catch(() => undefined);
    },
  });

  function setServer(serverId: string | null, initial?: SetServerInitialState): void {
    generation += 1;
    inFlight = null;
    inFlightGeneration = -1;
    activeServerId = serverId;
    lastSeq = initial?.lastSeq ?? 0;
    etag = initial?.etag ?? null;
    syncSupported = true;
    if (serverId !== null) {
      syncClient.resetCapability(serverId);
    } else {
      syncClient.resetCapability();
    }
    gapTracker.reset(lastSeq);
  }

  function getState(): DeltaSyncCoordinatorState {
    return {
      serverId: activeServerId,
      lastSeq,
      etag,
      syncSupported,
      bufferedCount: gapTracker.getBufferedCount(),
    };
  }

  function receiveSseEvent(event: SyncSseEvent): ReceiveOutcome | null {
    if (activeServerId === null) return null;
    return gapTracker.receive(event.seq, event);
  }

  function syncOnce(options?: DeltaSyncOnceOptions): Promise<DeltaSyncOnceResult> {
    if (activeServerId === null || !syncSupported || deps.canSync?.() === false) {
      return Promise.resolve({ kind: "skipped" });
    }
    if (inFlight !== null && inFlightGeneration === generation) {
      return inFlight;
    }

    const opGen = generation;
    const targetServerId = activeServerId;

    const run = (async (): Promise<DeltaSyncOnceResult> => {
      let pages = 0;
      let resetSeen = false;
      let currentSince = lastSeq;
      let currentEtag = etag;

      try {
        while (pages < maxDeltaPages) {
          pages += 1;
          const result = await syncClient.fetchDelta(targetServerId, {
            since: currentSince,
            etag: pages === 1 ? currentEtag : null,
            ...(options?.rooms !== undefined ? { rooms: options.rooms } : {}),
            ...(options?.limit !== undefined ? { limit: options.limit } : {}),
            ...(options?.roomsLimit !== undefined ? { roomsLimit: options.roomsLimit } : {}),
            ...(options?.messagesPerRoom !== undefined ? { messagesPerRoom: options.messagesPerRoom } : {}),
            ...(options?.includeSummaries !== undefined ? { includeSummaries: options.includeSummaries } : {}),
            ...(options?.signal !== undefined ? { signal: options.signal } : {}),
          });

          if (opGen !== generation) {
            return { kind: "skipped" };
          }

          if (result.kind === "unsupported") {
            syncSupported = false;
            return { kind: "unsupported" };
          }

          if (result.kind === "not_modified") {
            etag = result.etag ?? currentEtag;
            return { kind: "not_modified", lastSeq, etag };
          }

          const { envelope, etag: pageEtag } = result;
          const isReset = envelope.reset === true;
          const applied = await deps.applyEnvelope(targetServerId, envelope, pageEtag);

          if (opGen !== generation) {
            return { kind: "skipped" };
          }

          const appliedLast = applied?.lastSeq ?? 0;
          const appliedSeq = applied?.appliedSeq ?? 0;
          const nextSeq =
            isReset && envelope.seq < lastSeq
              ? Math.max(envelope.seq, appliedLast, appliedSeq)
              : Math.max(lastSeq, envelope.seq, appliedLast, appliedSeq);

          lastSeq = nextSeq;
          currentSince = nextSeq;
          currentEtag = pageEtag;
          etag = pageEtag;

          if (isReset) {
            resetSeen = true;
            gapTracker.reset(nextSeq);
            deps.onReset?.(targetServerId, envelope);
          } else {
            gapTracker.setAppliedSeq(nextSeq);
          }

          if (envelope.hasMore !== true) {
            return { kind: "ok", pages, lastSeq, reset: resetSeen, etag };
          }
        }

        return { kind: "ok", pages, lastSeq, reset: resetSeen, etag };
      } catch (error) {
        if (opGen !== generation) {
          return { kind: "skipped" };
        }
        deps.onSyncError?.(targetServerId, error);
        throw error;
      } finally {
        if (inFlightGeneration === opGen) {
          inFlight = null;
          inFlightGeneration = -1;
        }
      }
    })();

    inFlight = run;
    inFlightGeneration = opGen;
    return run;
  }

  function planStage2(params: DeltaSyncPlanStage2Params): DeltaSyncStage2Plan {
    const budget = resolveNetworkPrefetchBudget(params);
    const tierMaxRooms =
      budget.tier === "slow" ? STAGE2_MAX_ROOMS_SLOW : budget.tier === "cellular" ? STAGE2_MAX_ROOMS_CELLULAR : STAGE2_MAX_ROOMS_FAST;
    const maxRooms = params.maxRooms ?? tierMaxRooms;
    const batches = planStage2RoomBatches({
      rooms: params.rooms,
      threads: params.threads,
      hydratedRoomIds: params.hydratedRoomIds,
      excludeRoomIds: params.excludeRoomIds,
      maxRooms,
      batchSize: params.batchSize,
    });
    return { budget, maxRooms, batches };
  }

  function dispose(): void {
    generation += 1;
    inFlight = null;
    inFlightGeneration = -1;
    activeServerId = null;
    gapTracker.dispose();
  }

  return {
    setServer,
    getState,
    receiveSseEvent,
    syncOnce,
    planStage2,
    dispose,
  };
}

export type DeltaSyncCoordinator = ReturnType<typeof createDeltaSyncCoordinator>;
