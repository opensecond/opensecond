// License: PolyForm-Noncommercial-1.0.0

import type { ConnectProbeResponse, HealthResponse, LoopReport, OpenSecondState, SyncResponse } from "@opensecond/api-types";
import { checkCompatibility, type Compatibility } from "../compat";
import type { Query } from "../fetch";
import type { EtagJsonResult, OpenSecondHttp, RequestOptions } from "../http";
import { LOOKING_HEADER } from "../wire";

/** Structural HTTP surface required by state, sync, health, loop, and connect-probe client helpers. */
export type StateHttp = Pick<OpenSecondHttp, "get" | "getWithEtag">;

/** Options for conditional room state fetches (`GET /api/state`). */
export interface StateRequestOptions {
  room?: number;
  etag?: string;
  looking?: boolean;
  slim?: boolean;
  asAgent?: string;
  signal?: AbortSignal;
  timeoutMs?: number;
}

/** Options for conditional cursor-based delta sync fetches (`GET /api/sync`). */
export interface SyncRequestOptions {
  since?: number;
  rooms?: string | readonly number[];
  limit?: number;
  roomsLimit?: number;
  messagesPerRoom?: number;
  includeSummaries?: boolean;
  asAgent?: string;
  etag?: string;
  signal?: AbortSignal;
  timeoutMs?: number;
}

/** Health response paired with client/server contract compatibility status. */
export interface HealthCompatibilityResult {
  health: HealthResponse;
  compatibility: Compatibility;
}

/** Route for fetching room state with ETag support (`GET /api/state`). */
export const STATE_PATH = "/api/state";

/** Route for fetching monotonic cursor delta sync envelopes (`GET /api/sync`). */
export const SYNC_PATH = "/api/sync";

/** Route for server liveness and API contract versions (`GET /health`; note `/api/health` is POST health-data upload). */
export const HEALTH_PATH = "/health";

/** Route for runtime lag and slow-handler diagnostics (`GET /api/loop`). */
export const LOOP_PATH = "/api/loop";

/** Route for verifying machine route identity and reachability (`GET /api/connect/probe`). */
export const CONNECT_PROBE_PATH = "/api/connect/probe";

/** Default timeout used for `/api/state` and `/api/sync` requests. */
export const STATE_REQUEST_TIMEOUT_MS = 30_000;

/** Default timeout used for `/health` probes. */
export const HEALTH_REQUEST_TIMEOUT_MS = 12_000;

function buildStateQuery(options: StateRequestOptions): Query | undefined {
  const params: Query = {};
  if (options.room !== undefined) params.room = options.room;
  if (options.slim) params.slim = 1;
  const asAgent = options.asAgent?.trim();
  if (asAgent) params.asAgent = asAgent;
  return Object.keys(params).length > 0 ? params : undefined;
}

function buildSyncQuery(options: SyncRequestOptions): Query | undefined {
  const params: Query = {};
  if (options.since !== undefined) params.since = options.since;
  if (typeof options.rooms === "string") {
    const trimmed = options.rooms.trim();
    if (trimmed) params.rooms = trimmed;
  } else if (options.rooms !== undefined && options.rooms.length > 0) {
    params.rooms = options.rooms.join(",");
  }
  if (options.limit !== undefined) params.limit = options.limit;
  if (options.roomsLimit !== undefined) params.roomsLimit = options.roomsLimit;
  if (options.messagesPerRoom !== undefined) params.messagesPerRoom = options.messagesPerRoom;
  if (options.includeSummaries !== undefined) params.includeSummaries = options.includeSummaries;
  const asAgent = options.asAgent?.trim();
  if (asAgent) params.asAgent = asAgent;
  return Object.keys(params).length > 0 ? params : undefined;
}

/** Creates a typed client facade bound to `http` covering state, sync, health, compatibility, loop, and connect-probe endpoints. */
export function createStateClient(http: StateHttp) {
  const health = (signal?: AbortSignal): Promise<HealthResponse> =>
    http.get<HealthResponse>(
      HEALTH_PATH,
      undefined,
      signal ? { signal, timeoutMs: HEALTH_REQUEST_TIMEOUT_MS } : { timeoutMs: HEALTH_REQUEST_TIMEOUT_MS },
    );

  return {
    /** GET /api/state: fetches room state with optional ETag revalidation, slim mode, and looking header. */
    getState: (options: StateRequestOptions = {}): Promise<EtagJsonResult<OpenSecondState>> => {
      const reqOptions: Omit<RequestOptions, "query" | "method"> = {
        timeoutMs: options.timeoutMs ?? STATE_REQUEST_TIMEOUT_MS,
        ...(options.etag ? { ifNoneMatch: options.etag } : {}),
        ...(options.looking ? { headers: { [LOOKING_HEADER]: String(options.room ?? 1) } } : {}),
        ...(options.signal ? { signal: options.signal } : {}),
      };
      return http.getWithEtag<OpenSecondState>(STATE_PATH, buildStateQuery(options), reqOptions);
    },
    /** GET /api/sync: fetches bootstrap, delta, or reset sync envelope with optional weak ETag revalidation. */
    sync: (options: SyncRequestOptions = {}): Promise<EtagJsonResult<SyncResponse>> => {
      const reqOptions: Omit<RequestOptions, "query" | "method"> = {
        timeoutMs: options.timeoutMs ?? STATE_REQUEST_TIMEOUT_MS,
        ...(options.etag ? { ifNoneMatch: options.etag } : {}),
        ...(options.signal ? { signal: options.signal } : {}),
      };
      return http.getWithEtag<SyncResponse>(SYNC_PATH, buildSyncQuery(options), reqOptions);
    },
    /** GET /health: reads server health and contract versions without requiring sign-in. */
    health,
    /** GET /health plus `checkCompatibility` evaluation against this client's API version range. */
    checkHealthCompatibility: async (signal?: AbortSignal): Promise<HealthCompatibilityResult> => {
      const response = await health(signal);
      return { health: response, compatibility: checkCompatibility(response) };
    },
    /** GET /api/loop: reads runtime lag and slow handlers from the last five minutes. */
    loopReport: (signal?: AbortSignal): Promise<LoopReport> => http.get<LoopReport>(LOOP_PATH, undefined, signal ? { signal } : undefined),
    /** GET /api/connect/probe: probes a route with a fresh nonce and route kind. */
    probeConnect: (nonce: string, kind: string, signal?: AbortSignal): Promise<ConnectProbeResponse> =>
      http.get<ConnectProbeResponse>(CONNECT_PROBE_PATH, { nonce, kind }, signal ? { signal } : undefined),
  };
}

export type StateClient = ReturnType<typeof createStateClient>;
