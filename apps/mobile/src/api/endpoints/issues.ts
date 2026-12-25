import type { OpenSecondHttp } from "../http";
import type {
  CheckDuplicateRequest,
  CheckDuplicateResponse,
  EnsureIssuesChannelRequest,
  EnsureIssuesChannelResponse,
  ResolveDuplicateRequest,
  TrackIssueReply,
  TrackIssueRequest,
} from "../types";

/** Space `# issues` tracker endpoints: idempotent channel creation, duplicate check, tracking, and resolution. */
export function issueEndpoints(http: OpenSecondHttp) {
  return {
    /** POST /api/issues/channel: ensures the Space's `# issues` channel exists (restoring if archived). */
    ensureChannel(request: EnsureIssuesChannelRequest = {}): Promise<EnsureIssuesChannelResponse> {
      return http.post<EnsureIssuesChannelResponse>("/api/issues/channel", request);
    },
    /** POST /api/issues/check-duplicate: checks candidate text against open issues. */
    checkDuplicate(request: CheckDuplicateRequest, signal?: AbortSignal): Promise<CheckDuplicateResponse> {
      return http.post<CheckDuplicateResponse>("/api/issues/check-duplicate", request, { signal });
    },
    /** POST /api/issues/track: tracks a message or report in `# issues` (or pauses when a duplicate matches). */
    track(request: TrackIssueRequest): Promise<TrackIssueReply> {
      return http.post<TrackIssueReply>("/api/issues/track", request, { timeoutMs: 30_000 });
    },
    /** POST /api/issues/resolve-duplicate: resolves an inline `issue_duplicate` prompt in `# issues`. */
    resolveDuplicate(request: ResolveDuplicateRequest): Promise<TrackIssueReply> {
      return http.post<TrackIssueReply>("/api/issues/resolve-duplicate", request, { timeoutMs: 30_000 });
    },
  };
}
