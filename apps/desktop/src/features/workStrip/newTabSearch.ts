import type { Issue } from "@/api/types.ts";

/** A task as the New tab lists it: whether it lives in this channel decides ties. */
export interface NewTabTask {
  issue: Issue;
  /** It belongs to this channel. */
  here: boolean;
}

export interface NewTabGroup {
  id: "needs" | "working" | "recent";
  label: string;
  tasks: Issue[];
}

/** How many tasks each shortcut group shows, and how many matches a search lists. */
export const GROUP_LIMIT = 4;
export const RESULT_LIMIT = 8;
/** A match at least this good is "clean": Enter opens it. Anything weaker leaves Enter on Create task. */
export const CLEAN_SCORE = 40;

const closed = (i: Issue) => i.section === "archived";
const finished = (i: Issue) => i.status === "done" || i.status === "canceled";
const needsYou = (i: Issue) => !finished(i) && (i.status === "waiting" || i.section === "needs_you");
const working = (i: Issue) => !finished(i) && (i.status === "working" || i.section === "running");

const fold = (text: string) => text.toLowerCase().normalize("NFKD");

/**
 * How well one task matches a query: its key first (`E-12`, `e12` or just `12`), then its title from the start, at a
 * word, anywhere, then every word of the query across title and project. 0 is no match.
 */
export function matchScore(issue: Issue, query: string): number {
  const q = fold(query.trim());
  if (!q) return 0;
  const key = fold(issue.key);
  const bareKey = key.replace(/[^a-z0-9]/g, "");
  const bareQ = q.replace(/[^a-z0-9]/g, "");
  const digits = key.replace(/\D/g, "");
  if (key === q || (bareQ && bareKey === bareQ) || (/^\d+$/.test(q) && (digits === q || String(issue.id) === q))) return 100;
  const keyPrefix = bareKey.startsWith(bareQ) || (/^\d+$/.test(bareQ) && digits.startsWith(bareQ));
  if (bareQ.length >= 2 && /\d/.test(bareQ) && keyPrefix) return 80;
  const title = fold(issue.title);
  if (title.startsWith(q)) return 70;
  if (new RegExp(`(^|[^a-z0-9])${q.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`).test(title)) return 60;
  if (title.includes(q)) return 45;
  const project = fold(issue.project ?? "");
  if (project && project.startsWith(q)) return 30;
  const words = q.split(/\s+/).filter(Boolean);
  const hay = `${key} ${title} ${project}`;
  if (words.length > 1 && words.every((w) => hay.includes(w))) return 35;
  if (project.includes(q)) return 20;
  return 0;
}

const newer = (a: Issue, b: Issue) => (b.updated ?? "").localeCompare(a.updated ?? "");

/**
 * The tasks a query finds, best first: the match's strength, then open before finished, this channel before others,
 * then the most recently touched. Archived tasks never show.
 */
export function searchTasks(tasks: readonly NewTabTask[], query: string, limit = RESULT_LIMIT): { issue: Issue; score: number }[] {
  if (!query.trim()) return [];
  const scored: { issue: Issue; score: number; rank: number }[] = [];
  for (const { issue, here } of tasks) {
    if (closed(issue)) continue;
    const score = matchScore(issue, query);
    if (!score) continue;
    scored.push({ issue, score, rank: score + (finished(issue) ? -12 : 0) + (here ? 4 : 0) });
  }
  scored.sort((a, b) => b.rank - a.rank || newer(a.issue, b.issue));
  return scored.slice(0, limit).map(({ issue, score }) => ({ issue, score }));
}

/**
 * The New tab's shortcuts with nothing typed: what needs you, what is working, then what you opened lately (most recent
 * first) and other recently touched tasks. This channel's tasks lead each group; a task shows in one group only.
 */
export function shortcutGroups(tasks: readonly NewTabTask[], recentIds: readonly number[], limit = GROUP_LIMIT): NewTabGroup[] {
  const open = tasks.filter((t) => !closed(t.issue));
  const byHere = (a: NewTabTask, b: NewTabTask) => Number(b.here) - Number(a.here) || newer(a.issue, b.issue);
  const taken = new Set<number>();
  const pick = (list: NewTabTask[]) => {
    const out: Issue[] = [];
    for (const t of list) {
      if (out.length >= limit) break;
      if (taken.has(t.issue.id)) continue;
      taken.add(t.issue.id);
      out.push(t.issue);
    }
    return out;
  };
  const needs = pick(open.filter((t) => needsYou(t.issue)).sort(byHere));
  const work = pick(open.filter((t) => working(t.issue)).sort(byHere));
  const byId = new Map(open.map((t) => [t.issue.id, t]));
  const visited = recentIds.map((id) => byId.get(id)).filter((t): t is NewTabTask => Boolean(t && !finished(t.issue)));
  const touched = open.filter((t) => !finished(t.issue)).sort((a, b) => newer(a.issue, b.issue));
  const recent = pick([...visited, ...touched]);
  const groups: NewTabGroup[] = [
    { id: "needs", label: "Needs you", tasks: needs },
    { id: "working", label: "Working", tasks: work },
    { id: "recent", label: "Recent", tasks: recent },
  ];
  return groups.filter((g) => g.tasks.length > 0);
}

/** Whether a task waits on you or is under way (for its row's quiet glyph). */
export function taskMood(issue: Issue): "needs" | "working" | "done" | "idle" {
  if (needsYou(issue)) return "needs";
  if (working(issue)) return "working";
  return finished(issue) ? "done" : "idle";
}
