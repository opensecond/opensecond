import type { ChatMsg } from "@/api";

const TOOL_PREFIX_RE = /^(?:bash|read|write|edit|grep|glob|ls|search|fetch|websearch|webfetch|mcp__[^\s:]+|tool)\s*[:(]/i;
const PATH_RE = /(?:^|\s)(?:\/(?:home|Users|tmp|var|etc|opt|usr)\/|(?:crates|apps|packages|src)\/[A-Za-z0-9._-]+\/)/;

/**
 * Picks one calm, human-readable line describing what the agent is doing right now in a thread.
 * Filters out raw tool names and file paths, falling back to the current plan step or a plain
 * default phrase.
 */
export function resolveThreadLiveLine(input: { doing?: string | null; planStep?: string | null; starting?: boolean }): string {
  const candidates = [input.doing, input.planStep];
  for (const raw of candidates) {
    const clean = (raw ?? "").replace(/\s+/g, " ").trim();
    if (!clean) continue;
    if (TOOL_PREFIX_RE.test(clean) || PATH_RE.test(clean)) continue;
    return clean;
  }
  return input.starting ? "Starting up" : "Reading your message";
}

/**
 * Returns true when a legacy assistant message is a raw copied worker brief (`# T-NNN: ...`)
 * that should stay behind the thread info sheet instead of showing as a chat bubble.
 */
export function isLegacyWorkerBriefMessage(msg: Pick<ChatMsg, "mine" | "text">, brief?: string | null): boolean {
  if (msg.mine) return false;
  const text = (msg.text ?? "").trim();
  if (!text) return false;
  if (text.includes("Update this task's state and plan only through the MCP task/plan tools")) {
    return true;
  }
  if (!/^#\s*T-\d+\s*:/.test(text)) {
    return false;
  }
  if (text.includes("Do not post directly to chat rooms.")) {
    return true;
  }
  const flatBrief = (brief ?? "").replace(/\s+/g, " ").trim();
  const flatText = text.replace(/\s+/g, " ").trim();
  if (flatBrief.length >= 24) {
    const sample = flatBrief.slice(0, Math.min(80, flatBrief.length));
    if (flatText.includes(sample)) return true;
  }
  return false;
}

/** Composer placeholder inside a thread chat. */
export function threadComposerPlaceholder(agentName: string, waitingQuestion: boolean): string {
  const who = agentName.trim() || "assistant";
  return waitingQuestion ? `Or answer ${who} here` : `Message ${who}`;
}

/** Human-readable status phrase shown under the thread title inside the info sheet. */
export function threadStatusPhrase(state: "running" | "waiting" | "done" | "failed" | "stopped" | "ready"): string {
  switch (state) {
    case "running":
      return "is working";
    case "waiting":
      return "needs your answer";
    case "done":
      return "finished";
    case "failed":
      return "is stuck";
    case "stopped":
      return "was stopped";
    case "ready":
      return "is ready";
  }
}
