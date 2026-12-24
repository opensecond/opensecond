import type { AgentAvailabilityStatus, AgentMode, AgentRow, ChatMsg, ExternalConnection, ScopeAgent } from "@/api";

/** One name the `@` typeahead offers: an Agent or a person, in the Scope already or elsewhere in the Space. */
export interface MentionCandidate {
  /** The Agent's id, or the person's address. */
  id: string;
  name: string;
  kind: "agent" | "person";
  /** In this Scope already (its roster, or a person let into it); else one of the Space's other Agents. */
  here: boolean;
  /** What goes after the `@`: the name with dashes for spaces, as the server reads a mention. */
  handle: string;
  /** Optional W13 metadata from `/api/rooms/{id}/mention-candidates`. */
  mode?: AgentMode;
  isLead?: boolean;
  isGuest?: boolean;
  homeSpaceName?: string;
  role?: string | null;
  availabilityStatus?: AgentAvailabilityStatus;
  defaultSharePastMessages?: boolean;
  fromServer?: boolean;
}

/** The `@` being typed at the end of `text` (or before `caret`): where it starts and what follows it, or null. */
export function mentionAt(text: string, caret = text.length): { start: number; query: string } | null {
  const head = text.slice(0, caret);
  const match = /(^|[^\p{L}\p{N}_.@])@([\p{L}\p{N}_-]*)$/u.exec(head);
  if (!match) return null;
  return { start: head.length - match[2]!.length - 1, query: match[2]! };
}

/** A name as a mention's handle: the words joined with dashes (`@Client-Desk`). */
export function handleOf(name: string): string {
  return name.trim().replace(/\s+/g, "-");
}

/**
 * The typeahead's names, best first: the Scope's Agents and the people let into it, then the Space's other Agents (the
 * owner's assistant as `main`, by `assistant`); each matched by `query` against its name, handle or id.
 */
export function mentionCandidates(
  query: string,
  roster: readonly ScopeAgent[],
  guests: readonly ExternalConnection[],
  agents: readonly AgentRow[] | null | undefined,
  assistant: string,
): MentionCandidate[] {
  const nameOf = (id: string, given?: string | null) =>
    id === "main" ? (given && given !== "Main" ? given : assistant) : given || agents?.find((a) => a.id === id)?.name || id;
  const agentHandle = (id: string, name: string) => (id === "main" && name === "Your assistant" ? "main" : handleOf(name));
  const out: MentionCandidate[] = [];
  const seen = new Set<string>();
  const add = (c: MentionCandidate) => {
    if (seen.has(`${c.kind}:${c.id}`)) return;
    seen.add(`${c.kind}:${c.id}`);
    out.push(c);
  };
  for (const a of roster) {
    const name = nameOf(a.agent, a.name);
    add({ id: a.agent, name, kind: "agent", here: true, handle: agentHandle(a.agent, name) });
  }
  for (const g of guests) {
    const name = g.name?.trim() || g.address;
    add({ id: g.address, name, kind: "person", here: true, handle: handleOf(g.name?.trim() || g.address.split("@")[0]!) });
  }
  const space = [{ id: "main", name: assistant }, ...(agents ?? []).filter((a) => a.id !== "main" && a.enabled)];
  for (const a of space) {
    const name = nameOf(a.id, a.name);
    add({ id: a.id, name, kind: "agent", here: false, handle: agentHandle(a.id, name) });
  }
  const q = query.trim().toLowerCase();
  if (q === "") return out;
  return out.filter((c) => [c.name, c.handle, c.id].some((w) => w.toLowerCase().includes(q)));
}

/** `text` with the `@` typed at `start` (and what follows it, up to `caret`) as the chosen mention and a space after it. */
export function insertMention(text: string, start: number, handle: string, caret = text.length): string {
  return `${text.slice(0, start)}@${handle} ${text.slice(caret).replace(/^\s+/, "")}`;
}

/**
 * Who an Agent's reply answers: the person who `@mention`ed it in the message just before (yours: "you"), for the
 * `replying to @…` line; null when nothing mentioned it.
 */
export function replyingTo(messages: readonly ChatMsg[], index: number, handles: readonly string[]): string | null {
  const reply = messages[index];
  if (!reply || reply.mine || reply.event) return null;
  for (let i = index - 1; i >= 0; i -= 1) {
    const before = messages[i]!;
    if (before.event) continue;
    if (!before.mine) return null;
    const said = before.text.toLowerCase();
    const named = handles.some((h) => new RegExp(`(^|[^\\p{L}\\p{N}_.])@${escape(h.toLowerCase())}(?![\\p{L}\\p{N}_-])`, "u").test(said));
    return named ? "you" : null;
  }
  return null;
}

function escape(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/** Finds all candidates currently mentioned in `text`, preserving first-seen order without duplicates. */
export function extractMentions(text: string, candidates: readonly MentionCandidate[]): MentionCandidate[] {
  const lower = text.toLowerCase();
  const seen = new Set<string>();
  const out: MentionCandidate[] = [];
  for (const c of candidates) {
    const key = `${c.kind}:${c.id}`;
    if (seen.has(key)) continue;
    if (new RegExp(`(^|[^\\p{L}\\p{N}_.])@${escape(c.handle.toLowerCase())}(?![\\p{L}\\p{N}_-])`, "u").test(lower)) {
      seen.add(key);
      out.push(c);
    }
  }
  return out;
}

/** Removes `@handle` (and a single adjacent space) from the draft. */
export function removeMentionHandle(text: string, handle: string): string {
  return text
    .replace(new RegExp(`(^|\\s)@${escape(handle)}(?![\\p{L}\\p{N}_-])\\s?`, "giu"), "$1")
    .replace(/[ \t]{2,}/g, " ")
    .replace(/^\s+/, "");
}

/** Finds a trailing `@handle` (optionally followed by one space) at the end of `text` for atomic Backspace deletion. */
export function trailingMentionToken(text: string, handles: readonly string[]): { handle: string; start: number; end: number } | null {
  const clean = [...new Set(handles.map((h) => h.trim()).filter(Boolean))].sort((a, b) => b.length - a.length);
  for (const handle of clean) {
    const match = new RegExp(`(^|\\s)(@${escape(handle)})(\\s?)$`, "iu").exec(text);
    if (!match) continue;
    const leadLen = match[1]?.length ?? 0;
    return { handle, start: match.index + leadLen, end: text.length };
  }
  return null;
}
