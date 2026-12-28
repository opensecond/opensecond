export const NBSP = "\u00A0";
export const FSI = "\u2068";
export const PDI = "\u2069";
export const RTL_RE = /[\u0590-\u08FF\uFB1D-\uFDFF\uFE70-\uFEFC]/;
const SIMPLE_HANDLE_NAME_RE = /^[\p{L}\p{N}_\- ]+$/u;

export interface MentionTagEntry {
  id: string;
  name: string;
  handle?: string;
}

export interface MentionSpan<T extends MentionTagEntry = MentionTagEntry> {
  start: number;
  end: number;
  raw: string;
  entry: T;
}

export interface FormatMentionTokenOptions {
  keepTogether?: boolean;
  rtl?: boolean;
}

export interface ActiveMentionQuery {
  start: number;
  end: number;
  query: string;
}

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function wordPattern(name: string): string {
  return name
    .trim()
    .split(/[\s\u00A0-]+/)
    .filter(Boolean)
    .map(escapeRegExp)
    .join("[ \\u00A0-]+");
}

/** Converts spaces in a display name into dashes for the server wire format. */
export function handleOf(name: string): string {
  return name.trim().replace(/\s+/g, "-");
}

/** Wire token sent to the server: `@Product-Designer` for safe names, spaced `@Dr. Ada` otherwise, `@main` for default assistant. */
export function wireMentionToken(entry: MentionTagEntry): string {
  if (entry.id === "main" && entry.name === "Your assistant") return "@main";
  const clean = entry.name.trim().replace(/^@/, "");
  return SIMPLE_HANDLE_NAME_RE.test(clean) ? `@${handleOf(clean)}` : `@${clean}`;
}

/** Removes bidi isolate marks and converts non-breaking spaces back to plain spaces. */
export function stripMentionMarks(text: string): string {
  return text.replace(/[\u2068\u2069]/g, "").replace(/\u00A0/g, " ");
}

/** Normalizes `@Name`, `@Name-With-Dashes`, and bidi-isolated NBSP names to one lowercase lookup key. */
export function normalizeMentionKey(raw: string): string {
  return stripMentionMarks(raw)
    .trim()
    .replace(/^@/, "")
    .replace(/[ \u00A0-]+/g, " ")
    .toLowerCase();
}

/** Replaces inline and fenced backtick code spans with equal-length backtick runs so indices stay aligned. */
export function maskCodeSpans(text: string): string {
  if (!text.includes("`")) return text;
  let out = "";
  let i = 0;
  while (i < text.length) {
    if (text[i] === "`") {
      let ticks = 1;
      while (i + ticks < text.length && text[i + ticks] === "`") ticks += 1;
      const fence = "`".repeat(ticks);
      let close = -1;
      let search = i + ticks;
      while (search < text.length) {
        const idx = text.indexOf(fence, search);
        if (idx === -1) break;
        const beforeOk = idx === 0 || text[idx - 1] !== "`";
        const afterOk = idx + ticks >= text.length || text[idx + ticks] !== "`";
        if (beforeOk && afterOk) {
          close = idx + ticks;
          break;
        }
        search = idx + 1;
      }
      const end = close === -1 ? text.length : close;
      out += "`".repeat(end - i);
      i = end;
    } else {
      out += text[i] ?? "";
      i += 1;
    }
  }
  return out;
}

/** Finds all known mention spans in `text`, longest name first, ignoring code spans. */
export function findMentionSpans<T extends MentionTagEntry>(text: string, entries: readonly T[]): MentionSpan<T>[] {
  if (!text || entries.length === 0) return [];
  const byKey = new Map<string, T>();
  const patternEntries: { raw: string; pattern: string }[] = [];
  const seenPattern = new Set<string>();
  const addPattern = (rawValue: string) => {
    const clean = rawValue.trim().replace(/^@/, "");
    const pattern = wordPattern(clean);
    if (pattern && !seenPattern.has(pattern.toLowerCase())) {
      seenPattern.add(pattern.toLowerCase());
      patternEntries.push({ raw: clean, pattern });
    }
  };
  const sorted = [...entries].sort((a, b) => b.name.length - a.name.length);
  for (const entry of sorted) {
    const key = normalizeMentionKey(entry.name);
    if (key) {
      if (!byKey.has(key)) byKey.set(key, entry);
      addPattern(entry.name);
    }
    if (entry.handle) {
      const handleKey = normalizeMentionKey(entry.handle);
      if (handleKey && !byKey.has(handleKey)) byKey.set(handleKey, entry);
      addPattern(entry.handle);
    }
    if (entry.id && !entry.id.includes("@")) {
      const idKey = normalizeMentionKey(entry.id);
      if (idKey && !byKey.has(idKey)) byKey.set(idKey, entry);
      addPattern(entry.id);
    }
  }
  patternEntries.sort((a, b) => b.raw.length - a.raw.length);
  const patterns = patternEntries.map((item) => item.pattern);
  if (patterns.length === 0) return [];
  const masked = maskCodeSpans(text);
  const re = new RegExp(`(^|[^\\p{L}\\p{N}_.])(\\u2068?@(${patterns.join("|")})\\u2069?)(?![\\p{L}\\p{N}_-])`, "giu");
  const out: MentionSpan<T>[] = [];
  let match: RegExpExecArray | null;
  while ((match = re.exec(masked)) !== null) {
    const lead = match[1] ?? "";
    const token = match[2] ?? "";
    const inner = match[3] ?? "";
    const start = match.index + lead.length;
    const raw = text.slice(start, start + token.length);
    const entry = byKey.get(normalizeMentionKey(inner));
    if (entry) {
      out.push({ start, end: start + raw.length, raw, entry });
    }
    re.lastIndex = start + raw.length;
  }
  return out;
}

/** Exact characters stored in the draft for a tag (NBSP when kept together, FSI/PDI inside RTL text). */
export function formatMentionToken(name: string, options: FormatMentionTokenOptions = {}): string {
  const keepTogether = options.keepTogether ?? true;
  const rtl = options.rtl ?? false;
  const clean = name.trim().replace(/^@/, "");
  const body = `@${keepTogether ? clean.replace(/\s+/g, NBSP) : clean}`;
  return rtl ? `${FSI}${body}${PDI}` : body;
}

/** Returns true when `text` contains any right-to-left script character. */
export function isRtlText(text: string): boolean {
  return RTL_RE.test(text);
}

/** Extracts the active `@query` immediately before `caret`, ignoring emails and code spans. */
export function extractActiveMentionQuery(
  text: string,
  caret = text.length,
  candidates?: readonly (Pick<MentionTagEntry, "name"> | string)[],
): ActiveMentionQuery | null {
  const end = Math.max(0, Math.min(text.length, caret));
  const head = text.slice(0, end);
  const maskedHead = maskCodeSpans(head);
  const at = maskedHead.lastIndexOf("@");
  if (at < 0) return null;
  if (at > 0 && /[\p{L}\p{N}_.]/u.test(head[at - 1] ?? "")) return null;
  const query = stripMentionMarks(head.slice(at + 1));
  if (query.length > 40 || /[\n@]|^\s|\s{2}/.test(query)) return null;
  if (/\s/.test(query)) {
    if (!candidates || candidates.length === 0) return null;
    const lower = query.toLowerCase();
    const stillMatches = candidates.some((candidate) =>
      (typeof candidate === "string" ? candidate : candidate.name).toLowerCase().startsWith(lower),
    );
    if (!stillMatches) return null;
  }
  return { start: at, end, query };
}

/** Filters mention candidates against `query`, preserving input order with an optional result cap. */
export function filterMentionCandidates<T extends MentionTagEntry>(candidates: readonly T[], query: string, limit?: number): T[] {
  const normalized = stripMentionMarks(query).trim().toLowerCase();
  let matched: T[];
  if (!normalized) {
    matched = [...candidates];
  } else if (/\s/.test(normalized)) {
    matched = candidates.filter((candidate) => candidate.name.toLowerCase().startsWith(normalized));
  } else {
    matched = candidates.filter((candidate) => {
      const handle = candidate.handle ?? handleOf(candidate.name);
      return (
        candidate.name.toLowerCase().includes(normalized) ||
        handle.toLowerCase().includes(normalized) ||
        candidate.id.toLowerCase().includes(normalized)
      );
    });
  }
  return limit !== undefined && limit >= 0 ? matched.slice(0, limit) : matched;
}
