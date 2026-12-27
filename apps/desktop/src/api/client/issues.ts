import { createIssuesClient } from "@opensecond/client-api/endpoints/issues";
import { toOpenSecondHttp } from "./httpAdapter.ts";
import type { ApiTransport } from "./transport.ts";

/** Space `# issues` tracker endpoints: idempotent channel ensure, duplicate check, tracking, and resolution. */
export function createIssuesEndpoints(t: ApiTransport) {
  const issues = createIssuesClient(toOpenSecondHttp(t));
  return {
    /** POST /api/issues/channel: ensures the Space's `# issues` channel exists (restoring if archived). */
    ensureIssuesChannel: issues.ensureChannel,
    /** POST /api/issues/check-duplicate: checks candidate text against open issues. */
    checkIssueDuplicate: issues.checkDuplicate,
    /** POST /api/issues/track: tracks a message or report in `# issues` (or pauses when a duplicate matches). */
    trackIssue: issues.track,
    /** POST /api/issues/resolve-duplicate: resolves an inline `issue_duplicate` prompt in `# issues`. */
    resolveIssueDuplicate: issues.resolveDuplicate,
  };
}

export type IssuesEndpoints = ReturnType<typeof createIssuesEndpoints>;
