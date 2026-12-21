import type { ChatFile, ChatMsg, LivePlanItem, PinnedMessage, RoomContextUsage } from "@/api";
import { clampContextPercent, formatTokenCount, hasDisplayableContext } from "./contextFormat";
import { pinnedPreviewText } from "./pinnedMessages";
import type { RoomThread } from "./roomThreads";

/** The two sides of the room's sheet, as on the desktop's right pane: its threads, and what it holds in mind. */
export type ThreadsContextTab = "threads" | "context";

export const THREADS_CONTEXT_TABS: readonly { value: ThreadsContextTab; label: string }[] = [
  { value: "threads", label: "Threads" },
  { value: "context", label: "Context" },
];

/** A step of the working thread's plan as its checklist draws it. */
export interface InlineStep {
  id: string;
  title: string;
  mark: "done" | "doing" | "todo" | "skipped" | "failed";
}

/** The thread working now: the first one running (the list has them first), else none. */
export function workingThread(threads: readonly RoomThread[]): RoomThread | null {
  return threads.find((t) => t.running) ?? null;
}

/** The live turn's plan as checklist rows: what's done ticked, the step on now as doing, the rest still to do. */
export function inlinePlan(items: readonly LivePlanItem[] | null | undefined): InlineStep[] {
  return (items ?? []).map((item) => ({
    id: item.id,
    title: item.status === "in_progress" ? (item.activeLabel ?? item.title) : item.title,
    mark:
      item.status === "done"
        ? "done"
        : item.status === "skipped"
          ? "skipped"
          : item.status === "failed"
            ? "failed"
            : item.status === "in_progress"
              ? "doing"
              : "todo",
  }));
}

/** A thread's second line: what it's on and its ticks ("Writing the tests · 2/5"), or why it's there. */
export function threadLine(
  thread: Pick<RoomThread, "step" | "planDone" | "planTotal" | "waiting" | "finished" | "running" | "place">,
): string {
  const ticks = thread.planTotal != null && thread.planTotal > 0 ? `${thread.planDone ?? 0}/${thread.planTotal}` : null;
  const lead = thread.waiting ? "Waiting on you" : thread.finished ? "Finished" : (thread.step ?? (thread.running ? "Working" : null));
  return [lead, ticks, thread.running ? thread.place : null].filter(Boolean).join(" · ");
}

/** The Context side's lines: how full the conversation's memory is, its model, the room's Space and its agents. */
export function contextFacts(input: {
  usage: RoomContextUsage | null | undefined;
  space?: string | null;
  agents?: readonly string[];
}): { label: string; value: string }[] {
  const facts: { label: string; value: string }[] = [];
  if (input.space) facts.push({ label: "Space", value: input.space });
  if (input.agents && input.agents.length > 0) facts.push({ label: "Teammates here", value: input.agents.join(", ") });
  if (hasDisplayableContext(input.usage)) {
    const u = input.usage;
    facts.push({
      label: "Conversation memory",
      value: `${clampContextPercent(u.percent)}% · ${formatTokenCount(u.usedTokens)} of ${formatTokenCount(u.maxTokens)} tokens`,
    });
    if (u.model) facts.push({ label: "Model", value: u.model });
  }
  return facts;
}

/** A pinned message as a chip on the Context side: a few words of it, to jump back to it. */
export function pinnedChips(pinned: readonly PinnedMessage[] | null | undefined, max = 32): { id: number; label: string }[] {
  return (pinned ?? []).map((p) => {
    const words = pinnedPreviewText(p);
    return { id: p.id, label: words.length > max ? `${words.slice(0, max - 1).trimEnd()}…` : words };
  });
}

/** A file sent in the conversation, as the Context side lists it: its name, what it is and who sent it. */
export interface ContextFile {
  key: string;
  file: ChatFile;
  line: string;
}

/** The files sent in the conversation, newest first and each once, at most `limit`. */
export function chatFiles(chat: readonly ChatMsg[] | null | undefined, from: string, limit = 6): ContextFile[] {
  const seen = new Set<string>();
  const out: ContextFile[] = [];
  for (let i = (chat?.length ?? 0) - 1; i >= 0 && out.length < limit; i -= 1) {
    const m = chat![i]!;
    for (const file of m.files ?? []) {
      if (seen.has(file.url) || out.length >= limit) continue;
      seen.add(file.url);
      const kind = file.kind === "image" ? "Picture" : file.kind === "video" ? "Video" : "File";
      out.push({ key: file.url, file, line: `${kind} · from ${m.mine ? "you" : from}` });
    }
  }
  return out;
}

/** One Agent's turn in the room's discussion: who, and the last thing it said or is doing. */
export interface DiscussionLine {
  id: string;
  name: string;
  line: string;
}

/** The last sentence of what a turn has said so far, else what it is doing; trimmed to a couple of lines. */
function latestWords(text: string, doing: string | null | undefined, max = 140): string {
  const said = text.replace(/\s+/g, " ").trim();
  const sentences = said.match(/[^.!?]+[.!?]*/g) ?? [];
  const last = sentences.at(-1)?.trim() ?? "";
  const words = last !== "" ? last : (doing?.trim() ?? "");
  return words.length > max ? `${words.slice(0, max - 1).trimEnd()}…` : words;
}

/**
 * The Agents talking in the room at once, as the Context side's "Agents discussing" card: two or more live turns, each
 * with its last words. One turn alone is the room's own work, not a discussion: none then.
 */
export function discussion<T extends { text: string; doing: string | null }>(
  turns: readonly T[],
  nameOf: (turn: T) => { id: string; name: string },
): DiscussionLine[] {
  if (turns.length < 2) return [];
  return turns.map((t) => ({ ...nameOf(t), line: latestWords(t.text, t.doing) })).filter((t) => t.line !== "");
}
