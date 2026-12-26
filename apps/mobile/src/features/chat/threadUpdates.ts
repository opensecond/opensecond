import type { AgentRow, ChatFile, ChatMsg, DecisionCardBlock, Issue, MessageRef, RoomRow } from "@/api";
import type { CastRole } from "@/theme";
import { castRoleFor } from "@/ui/cast";
import { hasIncidentReportBlock } from "./opsBlocks";

export type ThreadUpdateKind = "done" | "ask" | "answered" | "stuck" | "stopped" | "resolved_ask" | "update";

export interface ThreadUpdateOption {
  label: string;
  choiceValue: string;
  detail: string | null;
  recommended: boolean;
}

export interface ThreadUpdateAttachment {
  kind: "file" | "link";
  name: string;
  url: string;
  file?: ChatFile;
  ref?: MessageRef;
  fileKind?: ChatFile["kind"];
  isHtmlReport?: boolean;
}

export interface ParsedLegacyRollup {
  parsedTitle: string | null;
  parsedVerb: string | null;
  rawBody: string;
  realWords: string | null;
}

export interface ThreadUpdateModel {
  kind: ThreadUpdateKind;
  title: string;
  taskId: number | null;
  taskKey: string | null;
  threadRoomId: number | null;
  agentId: string | null;
  agentName: string | null;
  agentRole: CastRole | null;
  hideAgent: boolean;
  lead: string;
  /** Real result text written by the agent (never empty, "Done", or the title repeated). */
  realWords: string | null;
  /** One-line reason shown under a stuck row. */
  reason: string | null;
  /** Question text for an `ask` card. */
  question: string | null;
  /** One-line explanation for why the question is asked. */
  why: string | null;
  /** Decision options (recommended filled; none filled when `recommend` is unset). */
  options: ThreadUpdateOption[];
  /** Chosen answer once answered. */
  chosenAnswer: string | null;
  /** Files or links produced by the thread (excludes `kind === "thread"` chips). */
  attachments: ThreadUpdateAttachment[];
}

export interface ResolveThreadUpdateInput {
  message: ChatMsg;
  issues?: readonly Issue[];
  agents?: readonly AgentRow[] | null;
  rooms?: readonly RoomRow[] | null;
  isDirectDm?: boolean;
  dmAgentId?: string | null;
  isLatestAskForThread?: boolean;
}

const LEGACY_THREAD_RE =
  /^Thread\s+"([^"]+)"\s+(finished|is blocked|needs your decision|was stopped|stopped|failed|is stuck|updated)(?::\s*([\s\S]*)|\.?\s*)$/i;

const BARE_DONE_RE = /^(?:done|finished)\.?$/i;

function stripTrailingPeriod(value: string): string {
  return value.trim().replace(/\.+$/, "").trim().toLowerCase();
}

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function threadRefOf(msg: ChatMsg): MessageRef | undefined {
  return msg.refs?.find((r) => r.kind === "thread" && (r.room != null || r.task != null));
}

function decisionBlockOf(msg: ChatMsg): DecisionCardBlock | undefined {
  const block = msg.blocks?.find((b) => b.kind === "decision");
  return block ? (block.payload as DecisionCardBlock) : undefined;
}

/** Whether a chat message represents a parent-chat thread update (roll-up) rendered as one row or card. */
export function isThreadUpdate(m: ChatMsg): boolean {
  if (m.mine || hasIncidentReportBlock(m.blocks)) return false;
  return m.rollup != null || (Boolean(m.event) && Boolean(threadRefOf(m)));
}

/** Strips legacy `Thread "<title>" <verb>:` and `<key> <verb>:` wrappers and drops empty/"Done"/title-only bodies. */
export function parseLegacyRollupText(text: string, fallbackTitle?: string | null, key?: string | null): ParsedLegacyRollup {
  const trimmed = text.trim();
  let parsedTitle: string | null = null;
  let parsedVerb: string | null = null;
  let rawBody = trimmed;

  const legacyMatch = LEGACY_THREAD_RE.exec(trimmed);
  if (legacyMatch) {
    parsedTitle = legacyMatch[1]!.trim() || null;
    parsedVerb = legacyMatch[2]!.toLowerCase();
    rawBody = (legacyMatch[3] ?? "").trim();
  } else if (key?.trim()) {
    const keyRe = new RegExp(
      `^${escapeRegExp(key.trim())}\\s+(done|finished|blocked|ask|needs your decision|stopped|failed|stuck|updated)(?::\\s*([\\s\\S]*)|\\.?\\s*)$`,
      "i",
    );
    const keyMatch = keyRe.exec(trimmed);
    if (keyMatch) {
      parsedVerb = keyMatch[1]!.toLowerCase();
      rawBody = (keyMatch[2] ?? "").trim();
    }
  }

  const normalizedBody = stripTrailingPeriod(rawBody);
  const matchesFallbackTitle = Boolean(fallbackTitle && normalizedBody && normalizedBody === stripTrailingPeriod(fallbackTitle));
  const matchesParsedTitle = Boolean(parsedTitle && normalizedBody && normalizedBody === stripTrailingPeriod(parsedTitle));
  const realWords = !rawBody || BARE_DONE_RE.test(rawBody) || matchesFallbackTitle || matchesParsedTitle ? null : rawBody;

  return { parsedTitle, parsedVerb, rawBody, realWords };
}

function inferTriggerFromVerb(verb: string | null): string | null {
  if (!verb) return null;
  if (verb === "finished" || verb === "done") return "done";
  if (verb === "needs your decision" || verb === "ask") return "ask";
  if (verb === "is blocked" || verb === "blocked" || verb === "is stuck" || verb === "stuck" || verb === "failed") return "blocked";
  if (verb === "was stopped" || verb === "stopped") return "stopped";
  if (verb === "updated") return "plan_step";
  return null;
}

function splitQuestionAndWhy(rawBody: string, fallbackTitle: string): { question: string; why: string | null } {
  const clean = rawBody.trim();
  if (!clean) return { question: fallbackTitle, why: null };
  const qIndex = clean.indexOf("?");
  if (qIndex >= 0) {
    const question = clean.slice(0, qIndex + 1).trim();
    const rest = clean.slice(qIndex + 1).trim();
    return { question: question || fallbackTitle, why: rest || null };
  }
  return { question: clean, why: null };
}

function normalizeOptions(
  source: Pick<DecisionCardBlock, "choices" | "options" | "notes" | "recommend"> | null | undefined,
): ThreadUpdateOption[] {
  if (!source) return [];
  const choices = source.choices ?? [];
  const options = source.options ?? [];
  const notes = source.notes ?? [];
  const out: ThreadUpdateOption[] = [];

  if (choices.length > 0) {
    for (let idx = 0; idx < choices.length; idx += 1) {
      const c = choices[idx]!;
      const choiceValue = c.label.trim();
      if (!choiceValue) continue;
      const fields = c.fields
        ?.map((f) => f.v.trim())
        .filter(Boolean)
        .join(" · ");
      out.push({
        label: c.title?.trim() || choiceValue,
        choiceValue,
        detail: c.summary?.trim() || fields || notes[idx]?.trim() || null,
        recommended: source.recommend != null && source.recommend === idx,
      });
    }
    return out;
  }

  for (let idx = 0; idx < options.length; idx += 1) {
    const raw = (options[idx] ?? "").trim();
    if (!raw) continue;
    out.push({
      label: raw,
      choiceValue: raw,
      detail: notes[idx]?.trim() || null,
      recommended: source.recommend != null && source.recommend === idx,
    });
  }
  return out;
}

function hasKey(a?: string | null, b?: string | null, c?: string | null, d?: string | null): boolean {
  return Boolean((a || b || c || d)?.trim());
}

export function threadUpdateTrigger(m: ChatMsg, matchedIssue?: Issue): string {
  const ref = threadRefOf(m);
  const rawTitle = m.rollup?.title ?? ref?.title ?? matchedIssue?.title ?? null;
  return (
    m.rollup?.trigger ??
    ref?.trigger ??
    inferTriggerFromVerb(parseLegacyRollupText(m.text, rawTitle, m.rollup?.key ?? null).parsedVerb) ??
    "done"
  ).toLowerCase();
}

export function hasUpdateAttachments(m: ChatMsg, matchedIssue: Issue | undefined): boolean {
  if (m.files?.some((f) => hasKey(f.url, f.name))) return true;
  if (m.refs?.some((r) => r.kind !== "thread" && hasKey(r.url, r.name, r.title, r.label))) return true;
  if (matchedIssue?.artifacts?.some((a) => hasKey(a.url, a.name))) return true;
  return false;
}

export interface LatestAskMap {
  byTask: Map<number, number>;
  byRoom: Map<number, number>;
}

export function latestAskIdByThread(chat: readonly ChatMsg[]): LatestAskMap {
  const byTask = new Map<number, number>();
  const byRoom = new Map<number, number>();
  for (const m of chat) {
    if (!isThreadUpdate(m) || threadUpdateTrigger(m) !== "ask") continue;
    const ref = threadRefOf(m);
    const taskId = m.rollup?.task ?? ref?.task ?? null;
    const roomId = m.rollup?.room ?? ref?.room ?? null;
    if (taskId != null) byTask.set(taskId, m.id);
    if (roomId != null) byRoom.set(roomId, m.id);
  }
  return { byTask, byRoom };
}

export function isLatestAskInTimeline(m: ChatMsg, latest: LatestAskMap): boolean {
  if (!isThreadUpdate(m) || threadUpdateTrigger(m) !== "ask") return true;
  const ref = threadRefOf(m);
  const taskId = m.rollup?.task ?? ref?.task ?? null;
  const roomId = m.rollup?.room ?? ref?.room ?? null;
  if (taskId != null && latest.byTask.get(taskId) !== m.id) return false;
  if (roomId != null && latest.byRoom.get(roomId) !== m.id) return false;
  return true;
}

function collectAttachments(msg: ChatMsg, matchedIssue: Issue | undefined): ThreadUpdateAttachment[] {
  const out: ThreadUpdateAttachment[] = [];
  const seen = new Set<string>();
  const push = (item: ThreadUpdateAttachment) => {
    const dedupeKey = (item.url || item.name).trim().toLowerCase();
    if (!dedupeKey || seen.has(dedupeKey)) return;
    seen.add(dedupeKey);
    out.push(item);
  };

  for (const file of msg.files ?? []) {
    push({ kind: "file", name: file.name, url: file.url, file, fileKind: file.kind });
  }
  for (const ref of msg.refs ?? []) {
    if (ref.kind === "thread") continue;
    const url = ref.url ?? "";
    const isFile = ref.kind === "file" || ref.kind === "report" || url.startsWith("/");
    push({
      kind: isFile ? "file" : "link",
      name: ref.name || ref.title || ref.label,
      url,
      ref,
      fileKind: isFile ? "file" : undefined,
      isHtmlReport: ref.kind === "report",
    });
  }
  for (const artifact of matchedIssue?.artifacts ?? []) {
    const isLink = artifact.kind === "link" || /^(?:https?|opensecond):\/\//i.test(artifact.url);
    const fileKind: ChatFile["kind"] = artifact.kind === "video" ? "video" : artifact.kind === "image" || artifact.thumb ? "image" : "file";
    push({
      kind: isLink ? "link" : "file",
      name: artifact.name,
      url: artifact.url,
      fileKind: isLink ? undefined : fileKind,
      isHtmlReport: !isLink && artifact.kind === "html",
    });
  }
  return out;
}

function findMatchedIssue(issues: readonly Issue[] | undefined, taskId: number | null, threadRoomId: number | null): Issue | undefined {
  if (!issues || issues.length === 0) return undefined;
  if (taskId != null) {
    const byTask = issues.find((i) => i.id === taskId);
    if (byTask) return byTask;
  }
  if (threadRoomId != null) {
    return issues.find((i) => i.threadRoom === threadRoomId);
  }
  return undefined;
}

function findMatchedRoom(rooms: readonly RoomRow[] | null | undefined, threadRoomId: number | null): RoomRow | undefined {
  if (!rooms || threadRoomId == null) return undefined;
  return rooms.find((r) => r.id === threadRoomId);
}

function resolveAgent(input: {
  msg: ChatMsg;
  matchedIssue: Issue | undefined;
  matchedRoom: RoomRow | undefined;
  agents: readonly AgentRow[] | null | undefined;
}): { agentId: string | null; agentName: string | null; agentRole: CastRole | null } {
  const { msg, matchedIssue, matchedRoom, agents } = input;
  const list = agents ?? [];
  const candidates: string[] = [];

  if (msg.authorAgentId?.trim()) candidates.push(msg.authorAgentId.trim());
  if (matchedIssue?.assigneeAgentId?.trim()) candidates.push(matchedIssue.assigneeAgentId.trim());
  if (matchedIssue?.agent?.trim()) candidates.push(matchedIssue.agent.trim());
  if (matchedRoom?.leadAgentId?.trim()) candidates.push(matchedRoom.leadAgentId.trim());
  if (matchedRoom?.agents && matchedRoom.agents.length === 1) {
    const solo = matchedRoom.agents[0]?.agent?.trim();
    if (solo) candidates.push(solo);
  }

  for (const candidate of candidates) {
    const lowered = candidate.toLowerCase();
    const byIdOrName = list.find((a) => a.id === candidate || a.name.trim().toLowerCase() === lowered);
    if (byIdOrName) {
      const name = byIdOrName.name.trim() || byIdOrName.id;
      return {
        agentId: byIdOrName.id,
        agentName: name,
        agentRole: castRoleFor({ id: byIdOrName.id, name, lead: byIdOrName.id === "main" }),
      };
    }
    const rosterMatch = matchedRoom?.agents?.find((r) => r.agent === candidate || (r.name?.trim().toLowerCase() ?? "") === lowered);
    if (rosterMatch) {
      const name = rosterMatch.name?.trim() || rosterMatch.agent;
      return {
        agentId: rosterMatch.agent,
        agentName: name,
        agentRole: castRoleFor({ id: rosterMatch.agent, name, lead: rosterMatch.agent === "main" }),
      };
    }
    // Avoid showing raw slugs as agent names when not resolved from roster/agents; if it came from matchedIssue.agent name, use it.
    if (matchedIssue?.agent?.trim() === candidate) {
      return {
        agentId: candidate,
        agentName: candidate,
        agentRole: castRoleFor({ id: candidate, name: candidate, lead: candidate === "main" }),
      };
    }
  }

  return { agentId: null, agentName: null, agentRole: null };
}

function leadFor(kind: ThreadUpdateKind, agentName: string | null, hideAgent: boolean): string {
  const showName = !hideAgent && agentName !== null;
  switch (kind) {
    case "done":
      return showName ? `${agentName} finished` : "Finished";
    case "stuck":
      return showName ? `${agentName} is stuck` : "Stuck";
    case "stopped":
      return showName ? `${agentName} was stopped` : "Stopped";
    case "resolved_ask":
      return showName ? `${agentName} asked` : "Answered";
    case "update":
      return showName ? `${agentName} updated` : "Updated";
    case "ask":
      return showName ? `${agentName} asks` : "";
    case "answered":
      return "";
  }
}

/** Resolves a thread update message into the single-row or single-card view model without falling back to the room lead. */
export function resolveThreadUpdate(input: ResolveThreadUpdateInput): ThreadUpdateModel {
  const { message, issues, agents, rooms, isDirectDm = false, dmAgentId = null, isLatestAskForThread = true } = input;
  const threadRef = threadRefOf(message);
  const taskId = message.rollup?.task ?? threadRef?.task ?? null;
  const threadRoomId = message.rollup?.room ?? threadRef?.room ?? null;
  const taskKey = message.rollup?.key ?? null;
  const matchedIssue = findMatchedIssue(issues, taskId, threadRoomId);
  const matchedRoom = findMatchedRoom(rooms, threadRoomId);
  const rawTitle = message.rollup?.title ?? threadRef?.title ?? matchedIssue?.title ?? null;
  const parsed = parseLegacyRollupText(message.text, rawTitle, taskKey);
  const title = (rawTitle || parsed.parsedTitle || taskKey || threadRef?.label || "Thread").trim();

  const { agentId, agentName, agentRole } = resolveAgent({ msg: message, matchedIssue, matchedRoom, agents });
  const hideAgent = agentName === null || (Boolean(isDirectDm) && dmAgentId != null && agentId === dmAgentId);

  const decisionBlock = decisionBlockOf(message);
  const trigger = threadUpdateTrigger(message, matchedIssue);
  const attachments = collectAttachments(message, matchedIssue);

  let kind: ThreadUpdateKind;
  let reason: string | null = null;
  let question: string | null = null;
  let why: string | null = null;
  let options: ThreadUpdateOption[] = [];
  let chosenAnswer: string | null = null;
  let realWords: string | null = parsed.realWords;

  if (decisionBlock?.state === "answered" || decisionBlock?.state === "resolved") {
    const choice = decisionBlock.answeredChoice?.trim();
    if (choice) {
      kind = "answered";
      chosenAnswer = choice;
    } else {
      kind = "resolved_ask";
    }
    realWords = null;
  } else if (trigger === "ask") {
    const parsedSplit = splitQuestionAndWhy(parsed.rawBody, title);
    if (!isLatestAskForThread) {
      kind = "resolved_ask";
      realWords = null;
    } else if (decisionBlock) {
      kind = "ask";
      question = decisionBlock.question?.trim() || parsedSplit.question;
      why = decisionBlock.context?.trim() || decisionBlock.brief?.[0]?.trim() || parsedSplit.why;
      options = normalizeOptions(decisionBlock);
      realWords = null;
    } else if (matchedIssue) {
      if (matchedIssue.status === "waiting") {
        kind = "ask";
        const issueDecision = matchedIssue.decision;
        question = issueDecision?.question?.trim() || matchedIssue.action?.trim() || parsedSplit.question;
        why = issueDecision?.context?.trim() || issueDecision?.brief?.[0]?.trim() || parsedSplit.why;
        options = normalizeOptions(issueDecision);
      } else {
        kind = "resolved_ask";
      }
      realWords = null;
    } else if (issues !== undefined) {
      kind = "resolved_ask";
      realWords = null;
    } else {
      kind = "ask";
      question = parsedSplit.question;
      why = parsedSplit.why;
      options = [];
      realWords = null;
    }
  } else if (trigger === "blocked" || trigger === "stuck" || trigger === "failed") {
    kind = "stuck";
    reason = parsed.realWords || matchedIssue?.action?.trim() || null;
    realWords = null;
  } else if (trigger === "stopped" || trigger === "canceled" || trigger === "cancelled") {
    kind = "stopped";
    realWords = null;
  } else if (trigger === "plan_step") {
    kind = "update";
  } else {
    kind = "done";
  }

  return {
    kind,
    title,
    taskId,
    taskKey,
    threadRoomId,
    agentId,
    agentName,
    agentRole,
    hideAgent,
    lead: leadFor(kind, agentName, hideAgent),
    realWords,
    reason,
    question,
    why,
    options,
    chosenAnswer,
    attachments,
  };
}

/** Whether a thread update is a bare finished row eligible for folding when 3+ appear in a row. */
export function isFoldableFinishedUpdate(m: ChatMsg, issues?: readonly Issue[]): boolean {
  if (!isThreadUpdate(m)) return false;
  if (m.blocks?.some((b) => b.kind === "decision")) return false;
  const threadRef = threadRefOf(m);
  const taskId = m.rollup?.task ?? threadRef?.task ?? null;
  const roomId = m.rollup?.room ?? threadRef?.room ?? null;
  const matchedIssue = findMatchedIssue(issues, taskId, roomId);
  const rawTitle = m.rollup?.title ?? threadRef?.title ?? matchedIssue?.title ?? null;
  const parsed = parseLegacyRollupText(m.text, rawTitle, m.rollup?.key ?? null);
  const trigger = (m.rollup?.trigger ?? threadRef?.trigger ?? inferTriggerFromVerb(parsed.parsedVerb) ?? "done").toLowerCase();
  if (trigger !== "done") return false;
  if (parsed.realWords !== null) return false;
  return !hasUpdateAttachments(m, matchedIssue);
}
