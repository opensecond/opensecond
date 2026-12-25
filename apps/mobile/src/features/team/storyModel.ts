import type { StoryIssue, TeammateRingSummary } from "./rings";

export interface StorySession {
  teammateId: string;
  queue: readonly StoryIssue[];
  index: number;
  confirmation: { text: string; token: number } | null;
  /** Teammates already viewed in this story run so Next never loops back. */
  visitedIds?: readonly string[];
}

const CLOSING_RE = /^(leave it|not now|no|hold it|not yet)$/i;

/** Opens a teammate's issue story at their highest-priority open issue, or `null` when clear. */
export function openTeammateStory(teammateId: string, rings: ReadonlyMap<string, TeammateRingSummary>): StorySession | null {
  const summary = rings.get(teammateId);
  if (!summary || summary.issues.length === 0) return null;
  return { teammateId, queue: summary.issues, index: 0, confirmation: null, visitedIds: [teammateId] };
}

/**
 * Steps backward or forward inside a story session.
 * Going backward clamps at index 0.
 * Going forward past a teammate's last issue jumps directly to the next unvisited teammate who
 * still needs the owner (`needsCount > 0`), or closes the story (`null`) when nobody else waits.
 */
export function stepStory(session: StorySession, delta: -1 | 1, orderedTeammates: readonly TeammateRingSummary[]): StorySession | null {
  if (delta < 0) {
    return { ...session, index: Math.max(0, session.index - 1), confirmation: null };
  }
  if (session.index + 1 < session.queue.length) {
    return { ...session, index: session.index + 1, confirmation: null };
  }
  const visited = new Set(session.visitedIds ?? [session.teammateId]);
  visited.add(session.teammateId);
  const seen = new Set(session.queue.map((i) => i.taskId));
  const next = orderedTeammates.find(
    (tm) => !visited.has(tm.agentId) && tm.needsCount > 0 && tm.issues.some((i) => i.state === "needs" && !seen.has(i.taskId)),
  );
  if (!next) return null;
  return {
    teammateId: next.agentId,
    queue: next.issues,
    index: 0,
    confirmation: null,
    visitedIds: [...visited, next.agentId],
  };
}

/** Short, calm human confirmation line shown right after answering an issue inside the story. */
export function storyConfirmationText(choice: string): string {
  const trimmed = choice.trim();
  if (/^(done|send it|ship it|sent)$/i.test(trimmed)) return "Done.";
  if (CLOSING_RE.test(trimmed)) return "On hold until you say so.";
  if (/^approve$/i.test(trimmed)) return "Approved.";
  return `Got it — ${trimmed}.`;
}
