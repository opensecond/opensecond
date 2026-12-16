import type { TaskArtifact, TaskMoment } from "@/api";
import { mediaKind } from "./threadState";

/**
 * Result rounds: a task's pictures and videos as numbered batches, the way a lab notebook keeps each try. The server
 * numbers each batch it is given (`round`, `position`); results attached before rounds are grouped by when they came,
 * so an older task with two batches reads as Round 1 and Round 2 too. The same reading as on the desktop.
 */

/** Results of one batch arrive together: a gap longer than this between two of them starts the next round. */
export const ROUND_GAP_MS = 60_000;

export interface ResultFrame {
  art: TaskArtifact;
  /** Its place in its round, from 0. */
  slot: number;
  /** Its number as shown: "01", "02", … */
  no: string;
  /** What it shows: its caption, or its file name made readable. */
  title: string;
  /** The raw file name, shown small beside the title. */
  file: string;
}

export interface ResultRound {
  /** Its number as shown, from 1, oldest first. */
  n: number;
  /** The server's number for it; none for a batch grouped by time. */
  serverRound: number | null;
  label: string | null;
  frames: ResultFrame[];
  /** When its first result came. */
  at: string;
  latest: boolean;
}

const extension = /\.[a-z0-9]{2,5}$/i;
const leadingNumber = /^\d+[-_ .]+/;

/** `01-grouped-working-dark.png` → `Grouped working · Dark`; a theme word at the end becomes its own part. */
export function humanizeFileName(name: string): string {
  const bare = (name.split(/[\\/]/).pop() ?? name).replace(extension, "").replace(leadingNumber, "");
  const parts = bare.split(/[-_\s]+/).filter(Boolean);
  if (parts.length === 0 || /^\d+$/.test(bare)) return name;
  let theme = "";
  const last = parts[parts.length - 1]!.toLowerCase();
  if (parts.length > 1 && last === "dark") {
    theme = "Dark";
    parts.pop();
  } else if (parts.length > 1 && last === "light") {
    theme = "Warm Light";
    parts.pop();
  }
  const words = parts.map((p) => (p.toLowerCase() === "plus" ? "+" : p)).join(" ");
  const sentence = words.charAt(0).toUpperCase() + words.slice(1);
  return theme ? `${sentence} · ${theme}` : sentence;
}

function stamp(at: string | null | undefined): number {
  const t = at ? Date.parse(at) : Number.NaN;
  return Number.isNaN(t) ? 0 : t;
}

/** Within a round: its own order (`position`), then the order the server kept them (`id`). Always 01 → n. */
function inOrder(a: TaskArtifact, b: TaskArtifact): number {
  return (a.position ?? 0) - (b.position ?? 0) || a.id - b.id;
}

function frames(arts: readonly TaskArtifact[]): ResultFrame[] {
  return [...arts].sort(inOrder).map((art, slot) => ({
    art,
    slot,
    no: String(slot + 1).padStart(2, "0"),
    title: art.caption?.trim() || humanizeFileName(art.name),
    file: art.name,
  }));
}

/**
 * The media of a task as rounds, oldest first (Round 1 … Round N), each in its logical 01 → N order. A result with a
 * `round` is in that round; those without are grouped by when they came ({@link ROUND_GAP_MS} apart starts the next).
 */
export function groupResultRounds(media: readonly TaskArtifact[], gapMs = ROUND_GAP_MS): ResultRound[] {
  const numbered = new Map<number, TaskArtifact[]>();
  const loose: TaskArtifact[] = [];
  for (const art of media) {
    if (typeof art.round === "number") numbered.set(art.round, [...(numbered.get(art.round) ?? []), art]);
    else loose.push(art);
  }
  const groups: { serverRound: number | null; arts: TaskArtifact[]; at: number }[] = [];
  const byTime = [...loose].sort((a, b) => stamp(a.at) - stamp(b.at) || a.id - b.id);
  let current: TaskArtifact[] = [];
  let lastAt = Number.NEGATIVE_INFINITY;
  for (const art of byTime) {
    const at = stamp(art.at);
    if (current.length > 0 && at - lastAt > gapMs) {
      groups.push({ serverRound: null, arts: current, at: stamp(current[0]!.at) });
      current = [];
    }
    current.push(art);
    lastAt = at;
  }
  if (current.length > 0) groups.push({ serverRound: null, arts: current, at: stamp(current[0]!.at) });
  // Batches grouped by time came before the server numbered rounds, so they read first; numbered ones keep its order.
  for (const [round, arts] of [...numbered].sort((a, b) => a[0] - b[0])) {
    groups.push({ serverRound: round, arts, at: Math.min(...arts.map((a) => stamp(a.at))) });
  }
  return groups.map((g, i) => {
    const shown = frames(g.arts);
    const label = g.arts.map((a) => a.roundLabel?.trim()).find(Boolean) ?? null;
    return {
      n: i + 1,
      serverRound: g.serverRound,
      label,
      frames: shown,
      at: shown[0]?.art.at ?? new Date(g.at).toISOString(),
      latest: i === groups.length - 1,
    };
  });
}

/** "Latest" for the newest round, "Superseded" for every one before it. */
export function roundState(round: Pick<ResultRound, "latest">): "Latest" | "Superseded" {
  return round.latest ? "Latest" : "Superseded";
}

/** "4 images", "1 image · 1 video". */
export function roundCount(round: Pick<ResultRound, "frames">): string {
  const videos = round.frames.filter((f) => mediaKind(f.art) === "video").length;
  const images = round.frames.length - videos;
  return [images ? `${images} ${images === 1 ? "image" : "images"}` : "", videos ? `${videos} ${videos === 1 ? "video" : "videos"}` : ""]
    .filter(Boolean)
    .join(" · ");
}

export interface FramePair {
  slot: number;
  before: ResultFrame;
  after: ResultFrame;
}

/** Two rounds frame by frame: 01 with 01, 02 with 02, …; frames only the later round has are new in it. */
export function pairRounds(before: ResultRound, after: ResultRound): { pairs: FramePair[]; added: ResultFrame[] } {
  const pairs: FramePair[] = [];
  const added: ResultFrame[] = [];
  for (const frame of after.frames) {
    const was = before.frames[frame.slot];
    if (was) pairs.push({ slot: frame.slot, before: was, after: frame });
    else added.push(frame);
  }
  return { pairs, added };
}

/** The round to compare the shown one with: the one before it, or the next when it is the first. */
export function compareRounds(rounds: readonly ResultRound[], shown: number): { before: ResultRound; after: ResultRound } | null {
  if (rounds.length < 2) return null;
  const at = Math.max(
    0,
    rounds.findIndex((r) => r.n === shown),
  );
  const afterAt = at === 0 ? 1 : at;
  return { before: rounds[afterAt - 1]!, after: rounds[afterAt]! };
}

/**
 * The round a conversation line published: its own `round`, or (a line written before rounds) the batch grouped by time
 * that came within {@link ROUND_GAP_MS} of it.
 */
export function roundOfMoment(
  moment: Pick<TaskMoment, "round" | "at">,
  rounds: readonly ResultRound[],
  gapMs = ROUND_GAP_MS,
): ResultRound | null {
  if (typeof moment.round === "number") return rounds.find((r) => r.serverRound === moment.round) ?? null;
  const at = stamp(moment.at);
  if (!at) return null;
  return rounds.find((r) => r.serverRound === null && Math.abs(stamp(r.at) - at) <= gapMs) ?? null;
}

/** The round shown: the one picked, else the latest (also when the picked one is gone). */
export function shownRound(rounds: readonly ResultRound[], picked: number | null): ResultRound | null {
  return rounds.find((r) => r.n === picked) ?? rounds[rounds.length - 1] ?? null;
}
