// Shared zero-I/O text selection and cleaning rules for teammate issue rings and stories
// on Mobile and Desktop (keeps the raw worker brief and tool noise off the story surface).

export type StoryKind = "needs" | "moving" | "paused" | "waiting" | "done";

export interface StoryTextSource {
  question?: string | null;
  action?: string | null;
  planCurrentTitle?: string | null;
  waitingOn?: string | null;
  statusSummary?: string | null;
  idleMessage?: string | null;
  last?: string | null;
  body?: string | null;
  /** True only when the task belongs directly to the owner (their own note, not a worker brief). */
  isPersonal?: boolean;
}

export interface StoryLineResult {
  text: string;
  cut: boolean;
}

export const STORY_LINE_MAX_CHARS = 110;
export const STORY_TITLE_ASIDE_THRESHOLD = 48;
export const STORY_BODY_MAX_FONT_SCALE = 1.6;

const FILLER_RE = /^(not started|working|done|new thread|waiting for your reply|\d+ repl(y|ies))$/i;
const LIST_OR_HEADING_PREFIX_RE = /^\s*(#{1,6}|[-*>]|\d+\.)\s+/;
const CLOSING_ASIDE_RE = /\s*\([^()]*\)\s*$/;
const TRAILING_PUNCT_RE = /[\s,.;:(]+$/;
const SENTENCE_RE = /.+?[.!?…](?=\s|$)|.+$/g;

// Matches `isSystemMoment` bookkeeping lines in `apps/mobile/src/features/tasks/threadState.ts`.
const SYSTEM_WORDS = new Set([
  "Started",
  "Back to to do",
  "Waiting on the owner",
  "Done",
  "Canceled",
  "Archived by the owner",
  "Unarchived by the owner",
  "Created",
  "Created by OpenSecond",
  "Created by the assistant",
  "A worker started on it",
]);

const SYSTEM_PREFIXES = [
  "Plan set",
  "Plan updated",
  "Ticked",
  "Step ",
  "Created by",
  "Moved to",
  "Run ",
  "Worker ",
  "Session ",
  "Requested by ",
  "Re-checked",
  "Rechecked",
];

const TRACE_OPENINGS_RE =
  /^(created\b|plan\b|ticked\b|step\b|started\b|stopped\b|run\b|moved\b|linked\b|branched\b|parked\b|archived\b|reopened\b|renamed\b|changed the description\b|turned ultra mode\b|note on\b|runner session\b|replied in runner session\b|requested by\b|an? (worker|run)\b.*\b(started|finished|stopped|ended)\b|re-?checked\b|now (to do|todo|working|waiting|done|canceled|cancelled|archived|landed|blocked|ready|in review|in progress|running on|answering with|in)\b|all its subtasks are done\b|filed as a finding\b|looked at\b)/i;

/** Returns true when `text` is system bookkeeping rather than a human-facing status update. */
export function isSystemStoryLine(text: string): boolean {
  const trimmed = text.trim();
  if (!trimmed) return false;
  return SYSTEM_WORDS.has(trimmed) || SYSTEM_PREFIXES.some((prefix) => trimmed.startsWith(prefix)) || TRACE_OPENINGS_RE.test(trimmed);
}

/** Strips markdown formatting, links, heading/list prefixes, and collapses whitespace to one clean line. */
export function cleanStoryText(raw: string | null | undefined): string {
  if (!raw) return "";
  const lines = raw
    .split(/\r?\n/)
    .filter((line) => !/^\s*```/.test(line))
    .map((line) => line.replace(LIST_OR_HEADING_PREFIX_RE, "").trim())
    .filter(Boolean);
  if (lines.length === 0) return "";
  return lines
    .join(" ")
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/~~([^~]+)~~/g, "$1")
    .replace(/(^|[\s([{"'])\*([^*\s](?:[^*]*[^*\s])?)\*(?=$|[\s.,!?;:)\]}"'])/g, "$1$2")
    .replace(/(^|[\s([{"'])_([^_\s](?:[^_]*[^_\s])?)_(?=$|[\s.,!?;:)\]}"'])/g, "$1$2")
    .replace(/(\*\*|__|`)/g, "")
    .replace(/\s+/g, " ")
    .trim();
}

/** Splits cleaned text into whole sentences while keeping versions (`v0.1.0`) and numbers (`$1,450`) intact. */
export function splitStorySentences(text: string): string[] {
  const trimmed = text.trim();
  if (!trimmed) return [];
  const matches = trimmed.match(SENTENCE_RE);
  if (!matches) return [trimmed];
  return matches.map((part) => part.trim()).filter(Boolean);
}

/**
 * Cuts `text` to at most `maxChars` after a whole word with a trailing ellipsis.
 * Leaves a single unbroken word untouched so platform wrapping/hyphenation can handle it.
 */
export function cutAfterWholeWord(text: string, maxChars: number): string {
  const trimmed = text.trim();
  if (trimmed.length <= maxChars) return trimmed;
  const words = trimmed.split(" ").filter(Boolean);
  if (words.length <= 1) return trimmed;
  while (words.length > 1) {
    const candidate = words.join(" ").replace(TRAILING_PUNCT_RE, "");
    if (candidate.length + 1 <= maxChars) return `${candidate}…`;
    words.pop();
  }
  const first = words[0]!.replace(TRAILING_PUNCT_RE, "");
  return `${first || words[0]!}…`;
}

/**
 * Picks the first clean, non-filler, owner-facing line for a story kind.
 * Never reads `live.doing`, and never reads `body` unless `isPersonal` is true.
 */
export function selectStoryTextSource(kind: StoryKind, source: StoryTextSource): string {
  const cleanWaitingOn = cleanStoryText(source.waitingOn);
  const validLast = source.last && source.last.trim() && !isSystemStoryLine(source.last) ? source.last : null;
  if (kind === "paused") {
    if (cleanWaitingOn) return `Paused · waiting on ${cleanWaitingOn}`;
    const cleanedLast = cleanStoryText(validLast);
    if (cleanedLast && !FILLER_RE.test(cleanedLast)) return `Paused · ${cleanedLast}`;
    const cleanedIdle = cleanStoryText(source.idleMessage);
    if (cleanedIdle && !FILLER_RE.test(cleanedIdle)) return `Paused · ${cleanedIdle}`;
    return "Paused · no active run";
  }

  const personalBody = source.isPersonal ? source.body : null;

  const candidates =
    kind === "needs"
      ? [source.question, source.action, personalBody]
      : kind === "moving"
        ? [source.planCurrentTitle, cleanWaitingOn ? `Waiting on ${cleanWaitingOn}` : null, validLast, personalBody]
        : [source.statusSummary, validLast, personalBody];

  for (const raw of candidates) {
    const cleaned = cleanStoryText(raw);
    if (cleaned && !FILLER_RE.test(cleaned)) return cleaned;
  }
  return "";
}

/** Fits cleaned story copy to the character budget for the given font scale. */
export function fitStoryLine(kind: StoryKind, cleanedWhole: string, fontScale = 1): StoryLineResult {
  const cleaned = cleanStoryText(cleanedWhole);
  if (!cleaned) return { text: "", cut: false };

  const safeScale = Number.isFinite(fontScale) ? fontScale : 1;
  const clampedScale = Math.min(Math.max(safeScale, 1), STORY_BODY_MAX_FONT_SCALE);
  const room = Math.round(STORY_LINE_MAX_CHARS / clampedScale);

  if (cleaned.length <= room) {
    return { text: cleaned, cut: false };
  }

  const parts = splitStorySentences(cleaned);
  if (kind === "needs") {
    for (let i = parts.length - 1; i >= 0; i -= 1) {
      const part = parts[i]!;
      if (part.endsWith("?")) {
        return { text: cutAfterWholeWord(part, room), cut: true };
      }
    }
  }

  let text = parts[0] ?? cleaned;
  for (let i = 1; i < parts.length; i += 1) {
    const next = `${text} ${parts[i]!}`;
    if (next.length > room) break;
    text = next;
  }

  if (text.length > room) {
    return { text: cutAfterWholeWord(text, room), cut: true };
  }
  return { text, cut: true };
}

/** Selects, cleans, and fits the single short story line for a ring item or story screen. */
export function storyLine(kind: StoryKind, source: StoryTextSource, fontScale = 1): StoryLineResult {
  return fitStoryLine(kind, selectStoryTextSource(kind, source), fontScale);
}

/** Normalizes a story title and drops a closing `(aside)` when the title exceeds 48 characters. */
export function storyTitle(rawTitle: string): string {
  const normalized = rawTitle.replace(/\s+/g, " ").trim();
  if (normalized.length <= STORY_TITLE_ASIDE_THRESHOLD) return normalized;
  const trimmed = normalized.replace(CLOSING_ASIDE_RE, "").trim();
  return trimmed || normalized;
}
