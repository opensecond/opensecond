import type {
  CheckDuplicateRequest,
  CheckDuplicateResponse,
  EnsureIssuesChannelRequest,
  EnsureIssuesChannelResponse,
  ResolveDuplicateRequest,
  TrackIssueReply,
  TrackIssueRequest,
} from "../types.ts";
import type { ApiTransport } from "./transport.ts";

/** Space `# issues` tracker endpoints: idempotent channel ensure, duplicate check, tracking, and resolution. */
export function createIssuesEndpoints(t: ApiTransport) {
  return {
    /** POST /api/issues/channel: ensures the Space's `# issues` channel exists (restoring if archived). */
    ensureIssuesChannel(body: EnsureIssuesChannelRequest = {}): Promise<EnsureIssuesChannelResponse> {
      return t.post<EnsureIssuesChannelResponse>("issues/channel", body);
    },

    /** POST /api/issues/check-duplicate: checks candidate text against open issues. */
    checkIssueDuplicate(body: CheckDuplicateRequest, signal?: AbortSignal): Promise<CheckDuplicateResponse> {
      return t.post<CheckDuplicateResponse>("issues/check-duplicate", body, signal ? { signal } : undefined);
    },

    /** POST /api/issues/track: tracks a message or report in `# issues` (or pauses when a duplicate matches). */
    trackIssue(body: TrackIssueRequest): Promise<TrackIssueReply> {
      return t.post<TrackIssueReply>("issues/track", body, { timeoutMs: 30_000 });
    },

    /** POST /api/issues/resolve-duplicate: resolves an inline `issue_duplicate` prompt in `# issues`. */
    resolveIssueDuplicate(body: ResolveDuplicateRequest): Promise<TrackIssueReply> {
      return t.post<TrackIssueReply>("issues/resolve-duplicate", body, { timeoutMs: 30_000 });
    },
  };
}

export type IssuesEndpoints = ReturnType<typeof createIssuesEndpoints>;
