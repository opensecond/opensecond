import type { ChatFile, ChatMsg, PinnedMessage, RoomContextUsage } from "@/api";
import { clampContextPercent, formatTokenCount, hasDisplayableContext } from "./contextFormat";
import { pinnedPreviewText } from "./pinnedMessages";

/** The two sides of the room's Threads page, as on the desktop's right pane: its threads, and what it holds in mind. */
export type ThreadsContextTab = "threads" | "context";

export const TAB_LABEL: Readonly<Record<ThreadsContextTab, string>> = { threads: "Threads", context: "Context" };

/** The side a tap on the page's title goes to. */
export function otherTab(tab: ThreadsContextTab): ThreadsContextTab {
  return tab === "threads" ? "context" : "threads";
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
