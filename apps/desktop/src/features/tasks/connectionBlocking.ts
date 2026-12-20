import type { ConnectionView, TaskPage } from "@/api/types.ts";

const CONNECTION_PREFIX = "connection:";

/** Extracts the connection id from a structured plan-step `blockedReason` (`connection:<id>`). */
export function parseConnectionBlocker(blockedReason?: string | null): string | null {
  if (!blockedReason || !blockedReason.startsWith(CONNECTION_PREFIX)) return null;
  const id = blockedReason.slice(CONNECTION_PREFIX.length).trim();
  return id.length > 0 ? id : null;
}

export interface BlockedStepRef {
  stepId: number;
  title: string;
  note?: string | null;
}

export interface BlockedConnectionGroup {
  connectionId: string;
  connection?: ConnectionView;
  steps: BlockedStepRef[];
  note?: string | null;
}

/** Collects blocking connections referenced by a task's plan steps or connection outage impact lists. */
export function collectBlockedConnections(
  task: Pick<TaskPage, "id" | "fullPlan" | "plan"> | null,
  connections: readonly ConnectionView[],
): BlockedConnectionGroup[] {
  if (!task) return [];
  const byConnId = new Map<string, ConnectionView>(connections.map((c) => [c.id, c]));
  const groups = new Map<string, BlockedConnectionGroup>();

  const ensureGroup = (connectionId: string): BlockedConnectionGroup => {
    const existing = groups.get(connectionId);
    if (existing) return existing;
    const created: BlockedConnectionGroup = {
      connectionId,
      connection: byConnId.get(connectionId),
      steps: [],
      note: null,
    };
    groups.set(connectionId, created);
    return created;
  };

  for (const step of task.fullPlan?.steps ?? []) {
    if (step.state !== "blocked") continue;
    const connId = parseConnectionBlocker(step.blockedReason);
    if (!connId) continue;
    const g = ensureGroup(connId);
    if (!g.steps.some((s) => s.stepId === step.id)) {
      g.steps.push({ stepId: step.id, title: step.title, note: step.note ?? null });
    }
    if (!g.note && step.note) g.note = step.note;
  }

  for (const conn of connections) {
    if (conn.state !== "needs_you" && conn.state !== "paused") continue;
    const impacted = conn.impact?.tasks.some((t) => t.id === task.id) || conn.impact?.steps.some((s) => s.task === task.id && s.blocked);
    if (!impacted) continue;
    const g = ensureGroup(conn.id);
    if (!g.connection) g.connection = conn;
    for (const st of conn.impact?.steps ?? []) {
      if (st.task !== task.id || !st.blocked) continue;
      if (!g.steps.some((s) => s.stepId === st.step)) {
        g.steps.push({ stepId: st.step, title: st.title, note: null });
      }
    }
  }

  return [...groups.values()];
}

/** Formats a plain-language label for a connection's outage state. */
export function connectionOutageLabel(conn?: ConnectionView | null): string {
  if (!conn) return "Unavailable";
  if (conn.state === "needs_you") return "Sign-in expired";
  if (conn.state === "paused") return "Paused";
  if (conn.state === "asleep") return "Offline";
  return conn.state;
}
