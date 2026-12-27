// License: PolyForm-Noncommercial-1.0.0

import type {
  CheckDuplicateRequest,
  CheckDuplicateResponse,
  EnsureIssuesChannelRequest,
  EnsureIssuesChannelResponse,
  ResolveDuplicateRequest,
  TrackIssueReply,
  TrackIssueRequest,
} from "@opensecond/api-types";
import type { OpenSecondHttp } from "../http";

/** Structural HTTP surface required by the Space `# issues` tracker client helpers. */
export type IssuesHttp = Pick<OpenSecondHttp, "post">;

/** Route for idempotently ensuring a Space's `# issues` channel exists (`POST /api/issues/channel`). */
export const ISSUES_CHANNEL_PATH = "/api/issues/channel";

/** Route for checking candidate text against open issues (`POST /api/issues/check-duplicate`). */
export const ISSUES_CHECK_DUPLICATE_PATH = "/api/issues/check-duplicate";

/** Route for tracking a message or report in `# issues` (`POST /api/issues/track`). */
export const ISSUES_TRACK_PATH = "/api/issues/track";

/** Route for resolving an inline duplicate-check prompt (`POST /api/issues/resolve-duplicate`). */
export const ISSUES_RESOLVE_DUPLICATE_PATH = "/api/issues/resolve-duplicate";

/** Timeout used for issue tracking and duplicate resolution mutations. */
export const ISSUES_TRACK_TIMEOUT_MS = 30_000;

/** Creates a typed client facade bound to `http` covering Space `# issues` tracker endpoints. */
export function createIssuesClient(http: IssuesHttp) {
  return {
    /** POST /api/issues/channel: ensures the Space's `# issues` channel exists (restoring if archived). */
    ensureChannel: (request: EnsureIssuesChannelRequest = {}): Promise<EnsureIssuesChannelResponse> =>
      http.post<EnsureIssuesChannelResponse>(ISSUES_CHANNEL_PATH, request),
    /** POST /api/issues/check-duplicate: checks candidate text against open issues. */
    checkDuplicate: (request: CheckDuplicateRequest, signal?: AbortSignal): Promise<CheckDuplicateResponse> =>
      http.post<CheckDuplicateResponse>(ISSUES_CHECK_DUPLICATE_PATH, request, signal ? { signal } : undefined),
    /** POST /api/issues/track: tracks a message or report in `# issues` (or pauses when a duplicate matches). */
    track: (request: TrackIssueRequest): Promise<TrackIssueReply> =>
      http.post<TrackIssueReply>(ISSUES_TRACK_PATH, request, { timeoutMs: ISSUES_TRACK_TIMEOUT_MS }),
    /** POST /api/issues/resolve-duplicate: resolves an inline `issue_duplicate` prompt in `# issues`. */
    resolveDuplicate: (request: ResolveDuplicateRequest): Promise<TrackIssueReply> =>
      http.post<TrackIssueReply>(ISSUES_RESOLVE_DUPLICATE_PATH, request, { timeoutMs: ISSUES_TRACK_TIMEOUT_MS }),
  };
}

export type IssuesClient = ReturnType<typeof createIssuesClient>;
