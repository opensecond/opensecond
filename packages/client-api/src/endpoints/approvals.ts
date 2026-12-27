// License: PolyForm-Noncommercial-1.0.0

import type { Approval, ApprovalDecision, ApprovalReply, ApprovalsPage, ApprovalsQuery } from "@opensecond/api-types";
import type { Query } from "../fetch";
import type { OpenSecondHttp } from "../http";

/** Structural HTTP surface required by the approvals client helpers. */
export type ApprovalsHttp = Pick<OpenSecondHttp, "get" | "post">;

/** Route for listing approval requests (`GET /api/approvals`). */
export const APPROVALS_PATH = "/api/approvals";

/** Path helper for `GET /api/approvals/{id}`. */
export function approvalPath(id: number): string {
  return `${APPROVALS_PATH}/${encodeURIComponent(String(id))}`;
}

/** Path helper for `POST /api/approvals/{id}/decision`. */
export function approvalDecisionPath(id: number): string {
  return `${approvalPath(id)}/decision`;
}

/** Path helper for `POST /api/approvals/{id}/withdraw`. */
export function approvalWithdrawPath(id: number): string {
  return `${approvalPath(id)}/withdraw`;
}

function buildApprovalsQuery(query: ApprovalsQuery): Query | undefined {
  const params: Query = {};
  if (query.state !== undefined) params.state = query.state;
  if (query.agent !== undefined) params.agent = query.agent;
  return Object.keys(params).length > 0 ? params : undefined;
}

/** Creates a typed client facade bound to `http` covering approval listing, lookup, decision, and withdrawal routes. */
export function createApprovalsClient(http: ApprovalsHttp) {
  const listPage = (query: ApprovalsQuery = {}, signal?: AbortSignal): Promise<ApprovalsPage> => {
    return http.get<ApprovalsPage>(APPROVALS_PATH, buildApprovalsQuery(query), signal ? { signal } : undefined);
  };

  return {
    /** GET /api/approvals?state=&agent=: returns the raw `ApprovalsPage` envelope. */
    listPage,
    /** GET /api/approvals?state=&agent=: the requests, newest first; without a filter, every one. */
    list: async (query: ApprovalsQuery = {}, signal?: AbortSignal): Promise<Approval[]> => {
      const page = await listPage(query, signal);
      return page.approvals;
    },
    /** GET /api/approvals/{id}: one request as it is now. */
    get: async (id: number, signal?: AbortSignal): Promise<Approval> => {
      const reply = await http.get<ApprovalReply>(approvalPath(id), undefined, signal ? { signal } : undefined);
      return reply.approval;
    },
    /**
     * POST /api/approvals/{id}/decision: your yes or no, on the payload hash you were shown. A 409 means the request changed
     * or was already decided; the answer is the request as it is after the decision.
     */
    decide: async (id: number, decision: ApprovalDecision, payloadHash: string, reason?: string): Promise<Approval> => {
      const reply = await http.post<ApprovalReply>(approvalDecisionPath(id), {
        decision,
        payloadHash,
        ...(reason ? { reason } : {}),
      });
      return reply.approval;
    },
    /** POST /api/approvals/{id}/withdraw: takes a pending request back; nothing it covers goes out. */
    withdraw: async (id: number, reason?: string): Promise<Approval> => {
      const reply = await http.post<ApprovalReply>(approvalWithdrawPath(id), reason ? { reason } : {});
      return reply.approval;
    },
  };
}

export type ApprovalsClient = ReturnType<typeof createApprovalsClient>;
