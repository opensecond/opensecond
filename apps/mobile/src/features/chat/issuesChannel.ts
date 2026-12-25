import type { AgentRow, Issue, RoomNotificationIcon, RoomRow } from "@/api";
import { visible } from "@/features/approvals/model";
import { ringIssueStateOf } from "@/features/team/rings";

export const ISSUES_CHANNEL_NAME = "issues";

/** Default concentric Sky emblem (`#0284C7` light / `#38BDF8` dark). */
export const ISSUES_CHANNEL_DEFAULT_ICON: RoomNotificationIcon = {
  kind: "geometry",
  shape: "concentric",
  color: "#0284C7",
};

/** Returns `true` when `room` is an ongoing `# issues` channel (never a task thread or DM). */
export function isIssuesChannel(room: Pick<RoomRow, "name" | "task" | "kind"> | null | undefined): boolean {
  if (!room || room.task != null || room.kind === "direct") return false;
  return room.name.trim().toLowerCase() === ISSUES_CHANNEL_NAME;
}

/** Live Space-level issue counts and preview line for the `# issues` row on Home. */
export function issuesChannelSummary(
  issues: readonly Issue[] | undefined,
  gone: ReadonlySet<number>,
  space: number | null = null,
): { openCount: number; needsCount: number; preview: string } {
  let openCount = 0;
  let needsCount = 0;
  for (const issue of issues ?? []) {
    if (space !== null && issue.spaceId != null && issue.spaceId !== space) continue;
    const st = ringIssueStateOf(issue, gone);
    if (!st) continue;
    openCount += 1;
    if (st === "needs") needsCount += 1;
  }
  if (openCount === 0) return { openCount: 0, needsCount: 0, preview: "No open issues" };
  if (needsCount > 0) {
    return {
      openCount,
      needsCount,
      preview: `${needsCount} need${needsCount === 1 ? "s" : ""} you, ${openCount} open`,
    };
  }
  return { openCount, needsCount: 0, preview: `${openCount} open, nothing needs you` };
}

/** Quick-ask chips shown above the composer inside `# issues`. */
export function issueQuickChips(agents: readonly AgentRow[] | undefined): string[] {
  const first = (agents ?? []).find((a) => a.id !== "main" && a.enabled);
  const chips = ["What is open?", "What needs me?", "What shipped?"];
  if (first) chips.push(`What is ${visible(first.name)} on?`);
  return chips;
}

const STOPWORDS = new Set([
  "the",
  "and",
  "for",
  "with",
  "this",
  "that",
  "from",
  "have",
  "been",
  "just",
  "some",
  "into",
  "your",
  "ours",
  "please",
  "issue",
  "bug",
  "problem",
  "broken",
  "thing",
  "when",
  "what",
  "will",
  "can",
  "not",
  "are",
  "was",
  "were",
  "has",
  "had",
  "does",
  "did",
  "but",
  "you",
  "our",
  "out",
  "about",
  "also",
  "more",
  "than",
  "very",
  "still",
  "need",
  "needs",
  "want",
  "make",
  "like",
  "gets",
  "getting",
  "here",
  "there",
  "they",
  "them",
  "their",
  "then",
  "now",
  "after",
  "before",
  "over",
  "under",
  "again",
  "only",
  "one",
  "two",
  "new",
  "fix",
  "fixed",
  "track",
  "report",
  "log",
]);

function normalize(text: string): string {
  return text
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, " ")
    .trim();
}

function stem(token: string): string {
  if (token.length >= 7 && token.endsWith("ing")) return token.slice(0, -3);
  if (token.length >= 6 && token.endsWith("ies")) return `${token.slice(0, -3)}y`;
  if (token.length >= 6 && token.endsWith("es")) return token.slice(0, -2);
  if (token.length >= 6 && token.endsWith("ed")) return token.slice(0, -2);
  if (token.length >= 5 && token.endsWith("s") && !token.endsWith("ss")) return token.slice(0, -1);
  return token;
}

function stemsOf(text: string): Set<string> {
  const out = new Set<string>();
  for (const tok of normalize(text).split(/\s+/)) {
    if (!tok) continue;
    const isCode = /\d/.test(tok) && tok.length >= 2;
    if ((isCode || tok.length >= 3) && !STOPWORDS.has(tok)) out.add(stem(tok));
  }
  return out;
}

export interface LocalDuplicateMatch {
  id: number;
  key: string;
  title: string;
  status: Issue["status"];
  threadRoom: number | null;
  scoreBps: number;
}

/** Client-side mirror of `opensecond_core::issues::find_duplicates` used as fallback on older servers. */
export function findLocalDuplicates(
  text: string,
  issues: readonly Issue[] | undefined,
  space: number | null = null,
): LocalDuplicateMatch[] {
  const normQuery = normalize(text);
  const queryStems = stemsOf(text);
  if (!normQuery || (queryStems.size === 0 && normQuery.length < 6)) return [];

  const matches: LocalDuplicateMatch[] = [];
  for (const issue of issues ?? []) {
    if (issue.kind === "finding" || issue.status === "done" || issue.status === "canceled") continue;
    if (space !== null && issue.spaceId != null && issue.spaceId !== space) continue;
    const normTitle = normalize(issue.title);
    const titleStems = stemsOf(issue.title);
    const bodyStems = stemsOf(issue.body ?? "");
    const exactTitle = normQuery.length >= 6 && normTitle.length > 0 && (normTitle.includes(normQuery) || normQuery.includes(normTitle));

    let hits = 0;
    let weighted = 0;
    let hasLong = false;
    for (const s of queryStems) {
      const inTitle = titleStems.has(s);
      const inBody = bodyStems.has(s);
      if (inTitle || inBody) {
        hits += 1;
        weighted += inTitle ? 2 : 1;
        if (s.length >= 5) hasLong = true;
      }
    }
    const maxW = Math.max(1, queryStems.size) * 2;
    const containment = Math.floor((weighted * 10_000) / maxW);
    const union = new Set([...titleStems, ...queryStems]).size || 1;
    let inter = 0;
    for (const s of queryStems) if (titleStems.has(s)) inter += 1;
    const jaccard = Math.floor((inter * 10_000) / union);
    const scoreBps = Math.min(10_000, exactTitle ? Math.max(9_200, containment, jaccard) : Math.max(containment, jaccard));

    if (exactTitle || hits >= 2 || (scoreBps >= 3_500 && hasLong && hits > 0)) {
      matches.push({
        id: issue.id,
        key: issue.key,
        title: issue.title,
        status: issue.status,
        threadRoom: issue.threadRoom ?? null,
        scoreBps,
      });
    }
  }
  return matches.sort((a, b) => b.scoreBps - a.scoreBps || b.id - a.id).slice(0, 3);
}
