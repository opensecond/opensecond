import { createSessionsClient } from "@opensecond/client-api/endpoints/sessions";
import { agentStep } from "../agentSteps";
import type { OpenSecondHttp } from "../http";
import type { SessionTranscript } from "../types";

export function sessionEndpoints(http: OpenSecondHttp) {
  const client = createSessionsClient(http);
  return {
    list: client.list,
    /** One of your own sessions, on the machine and folder you picked. */
    start: client.start,
    /**
     * Steps after `after` (0: the newest `limit`, 400 by default). `agent` (a sub-agent's call id) keeps only that agent's
     * own steps: the server narrows a worker's, and a runner session's are narrowed here (agentStep).
     */
    async transcript(
      id: string,
      page: { after: number; limit?: number; agent?: string },
      signal?: AbortSignal,
    ): Promise<SessionTranscript> {
      const transcript = await client.transcript(id, page, signal);
      if (page.agent === undefined) return transcript;
      const events = transcript.events.flatMap((step) => agentStep(id, page.agent, step) ?? []);
      return { ...transcript, events };
    },
    send: client.send,
    /** Stops the turn it is in. */
    interrupt: client.interrupt,
    /** Stops it, its queued turns too. */
    stop: client.stop,
    settings: client.settings,
    /**
     * Moves it to another open task (a server that keeps plans): its next turns work on that one. Refused with the
     * server's reason: 404 for a session or task it doesn't have, 400 for a task that's done or archived.
     */
    moveToTask: client.moveToTask,
    /** POST /api/runner/sessions/{id}/track: promote an untracked direct session into an anchored task thread. */
    trackSession: client.track,
    /** Where to start picking a folder (no path), or one folder's folders. */
    folders: client.folders,
    branches: client.branches,
    /** An external thread's activity, read-only. */
    externalThreadActivity: client.externalThreadActivity,
  };
}
