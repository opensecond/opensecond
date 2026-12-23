import type {
  Approval,
  ApprovalDecision,
  ApprovalReply,
  ApprovalsPage,
  ApprovalsQuery,
  Branches,
  ChatFile,
  FolderListing,
  FolderRoots,
  JobAction,
  JobsPage,
  MachinesPage,
  NewSessionRequest,
  NewSessionResult,
  Reply,
  RunnerCode,
  RunnerMachine,
  RunnerSession,
  RunnersPage,
  SessionHead,
  SessionMoved,
  SessionSendResult,
  SessionSettings,
  SessionTranscript,
  TrackSessionReply,
  TrackSessionRequest,
} from "../types.ts";
import { SESSION_TASK_ROUTE } from "../wire.ts";
import type { ApiTransport } from "./transport.ts";
import { T30, T60, enc, filesFor } from "./types.ts";

export function createSessionsEndpoints(t: ApiTransport) {
  return {
    async listSessions(filter: { task?: number; room?: number; direct?: boolean } = {}): Promise<RunnerSession[]> {
      const page = await t.get<{ sessions: RunnerSession[] }>("runner/sessions", {
        task: filter.task,
        room: filter.room,
        direct: filter.direct ? 1 : undefined,
      });
      return page.sessions;
    },

    startSession(request: NewSessionRequest): Promise<NewSessionResult> {
      return t.post<NewSessionResult>("runner/sessions", { ...request, files: filesFor(request.files) }, T60);
    },

    sessionTranscript(id: string, page: { after: number; limit?: number; agent?: string }): Promise<SessionTranscript> {
      return t.get<SessionTranscript>(`runner/sessions/${enc(id)}/transcript`, page, T30);
    },

    sendToSession(id: string, text: string, files: ChatFile[] = []): Promise<SessionSendResult> {
      return t.post<SessionSendResult>(`runner/sessions/${enc(id)}/send`, { text, files: filesFor(files) }, T30);
    },

    interruptSession(id: string): Promise<Reply & { running?: boolean }> {
      return t.post(`runner/sessions/${enc(id)}/interrupt`, {});
    },

    stopSession(id: string): Promise<Reply & { running?: boolean }> {
      return t.post(`runner/sessions/${enc(id)}/stop`, {});
    },

    sessionSettings(id: string, settings: SessionSettings): Promise<Reply & { session: SessionHead }> {
      return t.post(`runner/sessions/${enc(id)}/settings`, settings);
    },

    moveSessionToTask(id: string, task: number): Promise<SessionMoved> {
      return t.post<SessionMoved>(`runner/sessions/${enc(id)}/${SESSION_TASK_ROUTE}`, { task });
    },

    trackSession(id: string, request: TrackSessionRequest): Promise<TrackSessionReply> {
      return t.post<TrackSessionReply>(`runner/sessions/${enc(id)}/track`, request, T30);
    },

    listFolders<P extends string | undefined>(machine: RunnerMachine, path?: P): Promise<P extends string ? FolderListing : FolderRoots> {
      return t.get("runner/folders", { machine, path }, T30);
    },

    listBranches(machine: RunnerMachine, cwd: string): Promise<Branches> {
      return t.get<Branches>("runner/branches", { machine, cwd }, T30);
    },

    async listApprovals(query: ApprovalsQuery = {}, signal?: AbortSignal): Promise<Approval[]> {
      const page = await t.get<ApprovalsPage>("approvals", { state: query.state, agent: query.agent }, { signal });
      return page.approvals;
    },

    async getApproval(id: number, signal?: AbortSignal): Promise<Approval> {
      const reply = await t.get<ApprovalReply>(`approvals/${id}`, undefined, { signal });
      return reply.approval;
    },

    async decideApproval(id: number, decision: ApprovalDecision, payloadHash: string, reason?: string): Promise<Approval> {
      const reply = await t.post<ApprovalReply>(`approvals/${id}/decision`, {
        decision,
        payloadHash,
        ...(reason ? { reason } : {}),
      });
      return reply.approval;
    },

    async withdrawApproval(id: number, reason?: string): Promise<Approval> {
      const reply = await t.post<ApprovalReply>(`approvals/${id}/withdraw`, reason ? { reason } : {});
      return reply.approval;
    },

    listMachines(signal?: AbortSignal, options: { history?: boolean } = {}): Promise<MachinesPage> {
      return t.get<MachinesPage>("machines", options.history === false ? { history: 0 } : undefined, { signal });
    },

    listJobs(signal?: AbortSignal, options: { fresh?: boolean } = {}): Promise<JobsPage> {
      return t.get<JobsPage>("jobs", options.fresh ? { fresh: 1 } : undefined, { signal });
    },

    stopJob(action: JobAction | { id: string }): Promise<JobsPage | Reply> {
      return t.post<JobsPage | Reply>("jobs/stop", { id: action.id }, T30);
    },

    clearJob(id: string): Promise<JobsPage | Reply> {
      return t.post<JobsPage | Reply>("jobs/clear", { id }, T30);
    },

    listRunners(signal?: AbortSignal): Promise<RunnersPage> {
      return t.get<RunnersPage>("runners", undefined, { signal });
    },

    createRunnerCode(server?: string | null): Promise<RunnerCode> {
      return t.post<RunnerCode>("runners/codes", server ? { server } : {});
    },
  };
}

export type SessionsEndpoints = ReturnType<typeof createSessionsEndpoints>;
