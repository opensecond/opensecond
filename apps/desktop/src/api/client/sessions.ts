import { createApprovalsClient } from "@opensecond/client-api/endpoints/approvals";
import { createSessionsClient } from "@opensecond/client-api/endpoints/sessions";
import type {
  FolderListing,
  FolderRoots,
  JobAction,
  JobsPage,
  MachinesPage,
  Reply,
  RunnerCode,
  RunnerMachine,
  RunnersPage,
} from "../types.ts";
import { toOpenSecondHttp } from "./httpAdapter.ts";
import type { ApiTransport } from "./transport.ts";
import { T30 } from "./types.ts";

export function createSessionsEndpoints(t: ApiTransport) {
  const http = toOpenSecondHttp(t);
  const sessions = createSessionsClient(http);
  const approvals = createApprovalsClient(http);
  return {
    listSessions: sessions.list,
    startSession: sessions.start,
    sessionTranscript: sessions.transcript,
    sendToSession: sessions.send,
    interruptSession: sessions.interrupt,
    stopSession: sessions.stop,
    sessionSettings: sessions.settings,
    moveSessionToTask: sessions.moveToTask,
    trackSession: sessions.track,
    listFolders<P extends string | undefined>(machine: RunnerMachine, path?: P): Promise<P extends string ? FolderListing : FolderRoots> {
      return sessions.folders(machine, path);
    },
    listBranches: sessions.branches,

    listApprovals: approvals.list,
    getApproval: approvals.get,
    decideApproval: approvals.decide,
    withdrawApproval: approvals.withdraw,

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
