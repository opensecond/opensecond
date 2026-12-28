// License: PolyForm-Noncommercial-1.0.0

import type {
  Branches,
  ChatFile,
  ExternalThreadActivity,
  FolderListing,
  FolderRoots,
  NewSessionRequest,
  NewSessionResult,
  Reply,
  RunnerMachine,
  RunnerSession,
  SessionHead,
  SessionMoved,
  SessionSendResult,
  SessionSettings,
  SessionTranscript,
  TrackSessionReply,
  TrackSessionRequest,
} from "@opensecond/api-types";
import type { Query } from "../fetch";
import type { OpenSecondHttp } from "../http";
import { EXTERNAL_THREAD_ACTIVITY_PATH, SESSION_TASK_ROUTE } from "../wire";
import { fileForSend } from "./chat";

/** Structural HTTP surface required by the runner sessions, folders, branches, and external thread activity helpers. */
export type SessionsHttp = Pick<OpenSecondHttp, "get" | "post">;

/** Optional filters for listing runner sessions (`GET /api/runner/sessions`). */
export interface SessionsFilter {
  task?: number;
  room?: number;
  direct?: boolean;
}

/** Pagination and sub-agent filter for `GET /api/runner/sessions/{id}/transcript`. */
export interface SessionTranscriptQuery {
  after: number;
  limit?: number;
  agent?: string;
}

/** Reply shape returned by session interrupt and stop mutations. */
export type SessionControlReply = Reply & { running?: boolean };

/** Reply shape returned by session settings mutations. */
export type SessionSettingsReply = Reply & { session: SessionHead };

/** Route for listing or starting runner sessions (`GET` / `POST /api/runner/sessions`). */
export const RUNNER_SESSIONS_PATH = "/api/runner/sessions";

/** Route for listing runner folders (`GET /api/runner/folders`). */
export const RUNNER_FOLDERS_PATH = "/api/runner/folders";

/** Route for listing repository branches on a runner machine (`GET /api/runner/branches`). */
export const RUNNER_BRANCHES_PATH = "/api/runner/branches";

/** Timeout used for session transcript, send, track, folder, branch, and activity requests. */
export const SESSIONS_REQUEST_TIMEOUT_MS = 30_000;

/** Timeout used for starting a new runner session (`POST /api/runner/sessions`). */
export const SESSIONS_START_TIMEOUT_MS = 60_000;

/** Path helper for `/api/runner/sessions/{id}`. */
export function runnerSessionPath(id: string): string {
  return `${RUNNER_SESSIONS_PATH}/${encodeURIComponent(id)}`;
}

/** Path helper for `GET /api/runner/sessions/{id}/transcript`. */
export function runnerSessionTranscriptPath(id: string): string {
  return `${runnerSessionPath(id)}/transcript`;
}

/** Path helper for `POST /api/runner/sessions/{id}/send`. */
export function runnerSessionSendPath(id: string): string {
  return `${runnerSessionPath(id)}/send`;
}

/** Path helper for `POST /api/runner/sessions/{id}/interrupt`. */
export function runnerSessionInterruptPath(id: string): string {
  return `${runnerSessionPath(id)}/interrupt`;
}

/** Path helper for `POST /api/runner/sessions/{id}/stop`. */
export function runnerSessionStopPath(id: string): string {
  return `${runnerSessionPath(id)}/stop`;
}

/** Path helper for `POST /api/runner/sessions/{id}/settings`. */
export function runnerSessionSettingsPath(id: string): string {
  return `${runnerSessionPath(id)}/settings`;
}

/** Path helper for `POST /api/runner/sessions/{id}/task`. */
export function runnerSessionTaskPath(id: string): string {
  return `${runnerSessionPath(id)}/${SESSION_TASK_ROUTE}`;
}

/** Path helper for `POST /api/runner/sessions/{id}/track`. */
export function runnerSessionTrackPath(id: string): string {
  return `${runnerSessionPath(id)}/track`;
}

function buildSessionsFilterQuery(filter: SessionsFilter): Query | undefined {
  const params: Query = {};
  if (filter.task !== undefined) params.task = filter.task;
  if (filter.room !== undefined) params.room = filter.room;
  if (filter.direct) params.direct = 1;
  return Object.keys(params).length > 0 ? params : undefined;
}

function buildTranscriptQuery(page: SessionTranscriptQuery): Query {
  return {
    after: page.after,
    ...(page.limit !== undefined ? { limit: page.limit } : {}),
    ...(page.agent !== undefined ? { agent: page.agent } : {}),
  };
}

/** Creates a typed client facade bound to `http` covering runner sessions, folders, branches, and external thread activity. */
export function createSessionsClient(http: SessionsHttp) {
  return {
    /** GET /api/runner/sessions: lists sessions on runners matching `filter`. */
    list: async (filter: SessionsFilter = {}, signal?: AbortSignal): Promise<RunnerSession[]> =>
      (
        await http.get<{ sessions: RunnerSession[] }>(
          RUNNER_SESSIONS_PATH,
          buildSessionsFilterQuery(filter),
          signal ? { signal } : undefined,
        )
      ).sessions,
    /** POST /api/runner/sessions: starts a new direct runner session. */
    start: (request: NewSessionRequest): Promise<NewSessionResult> =>
      http.post<NewSessionResult>(
        RUNNER_SESSIONS_PATH,
        { ...request, files: (request.files ?? []).map(fileForSend) },
        { timeoutMs: SESSIONS_START_TIMEOUT_MS },
      ),
    /** GET /api/runner/sessions/{id}/transcript: reads raw transcript steps after `page.after`. */
    transcript: (id: string, page: SessionTranscriptQuery, signal?: AbortSignal): Promise<SessionTranscript> =>
      http.get<SessionTranscript>(
        runnerSessionTranscriptPath(id),
        buildTranscriptQuery(page),
        signal ? { signal, timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS } : { timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS },
      ),
    /** POST /api/runner/sessions/{id}/send: sends a message (and normalized uploaded files) to a runner session. */
    send: (id: string, text: string, files: ChatFile[] = []): Promise<SessionSendResult> =>
      http.post<SessionSendResult>(
        runnerSessionSendPath(id),
        { text, files: files.map(fileForSend) },
        { timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS },
      ),
    /** POST /api/runner/sessions/{id}/interrupt: stops the currently running turn. */
    interrupt: (id: string): Promise<SessionControlReply> => http.post<SessionControlReply>(runnerSessionInterruptPath(id), {}),
    /** POST /api/runner/sessions/{id}/stop: stops the session and its queued turns. */
    stop: (id: string): Promise<SessionControlReply> => http.post<SessionControlReply>(runnerSessionStopPath(id), {}),
    /** POST /api/runner/sessions/{id}/settings: updates a session's model, effort, or title. */
    settings: (id: string, settings: SessionSettings): Promise<SessionSettingsReply> =>
      http.post<SessionSettingsReply>(runnerSessionSettingsPath(id), settings),
    /** POST /api/runner/sessions/{id}/task: moves a session to another open task. */
    moveToTask: (id: string, task: number): Promise<SessionMoved> => http.post<SessionMoved>(runnerSessionTaskPath(id), { task }),
    /** POST /api/runner/sessions/{id}/track: promotes an untracked direct session into an anchored task thread. */
    track: (id: string, request: TrackSessionRequest): Promise<TrackSessionReply> =>
      http.post<TrackSessionReply>(runnerSessionTrackPath(id), request, { timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS }),
    /** GET /api/runner/folders: lists root folders (no `path`) or a directory's subfolders on `machine`. */
    folders: <P extends string | undefined = undefined>(
      machine: RunnerMachine,
      path?: P,
      signal?: AbortSignal,
    ): Promise<P extends string ? FolderListing : FolderRoots> =>
      http.get<P extends string ? FolderListing : FolderRoots>(
        RUNNER_FOLDERS_PATH,
        path !== undefined ? { machine, path } : { machine },
        signal ? { signal, timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS } : { timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS },
      ),
    /** GET /api/runner/branches: lists branches for a repository on `machine`. */
    branches: (machine: RunnerMachine, cwd: string, signal?: AbortSignal): Promise<Branches> =>
      http.get<Branches>(
        RUNNER_BRANCHES_PATH,
        { machine, cwd },
        signal ? { signal, timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS } : { timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS },
      ),
    /** GET /api/t3/activity: reads an external thread's latest read-only activity. */
    externalThreadActivity: (machine: string, thread: string, signal?: AbortSignal): Promise<ExternalThreadActivity> =>
      http.get<ExternalThreadActivity>(
        EXTERNAL_THREAD_ACTIVITY_PATH,
        { machine, thread },
        signal ? { signal, timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS } : { timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS },
      ),
  };
}

export type SessionsClient = ReturnType<typeof createSessionsClient>;
