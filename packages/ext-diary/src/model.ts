import type { Note, NoteAuthor } from "@opensecond/api-types";

/** Maximum length accepted by the server for a trimmed Diary note in UTF-16 code units. */
export const DIARY_MAX_NOTE_LENGTH = 20_000;

/** Author value for notes written by the workspace owner. */
export const DIARY_OWNER_AUTHOR: NoteAuthor = "owner";

/** Author value for daily diary entries written by the assistant. */
export const DIARY_ASSISTANT_AUTHOR: NoteAuthor = "assistant";

// Unicode White_Space matching Rust's str::trim (excludes BOM, unlike String.prototype.trim).
const UNICODE_SPACE = "\\t\\n\\v\\f\\r \\u0085\\u00A0\\u1680\\u2000-\\u200A\\u2028\\u2029\\u202F\\u205F\\u3000";
const TRIM_EDGES_RE = new RegExp(`^[${UNICODE_SPACE}]+|[${UNICODE_SPACE}]+$`, "gu");

function clipScalars(text: string, maxLength: number): string {
  if (maxLength <= 0) return "";
  const scalars = Array.from(text);
  if (scalars.length <= maxLength) return text;
  if (maxLength === 1) return "…";
  return `${scalars
    .slice(0, maxLength - 1)
    .join("")
    .trimEnd()}…`;
}

/** Trims Unicode whitespace from the edges of a note, matching server-side Rust `str::trim`. */
export function trimDiaryNoteText(text: string): string {
  return text.replace(TRIM_EDGES_RE, "");
}

/** Returns `true` when `text` contains non-whitespace content after trimming. */
export function isNonEmptyDiaryNote(text: string): boolean {
  return trimDiaryNoteText(text).length > 0;
}

/** Returns how many UTF-16 units exceed `maxLength` after trimming, or `null` when within limit. */
export function diaryNoteOverLimit(text: string, maxLength = DIARY_MAX_NOTE_LENGTH): number | null {
  const over = trimDiaryNoteText(text).length - maxLength;
  return over > 0 ? over : null;
}

/** Returns `true` when the note was authored by the assistant. */
export function isAssistantDiaryNote(note: Pick<Note, "who">): boolean {
  return note.who === DIARY_ASSISTANT_AUTHOR;
}

/** Extracts the first non-empty trimmed line from a note as a concise title. */
export function extractDiaryNoteTitle(note: Pick<Note, "text">, maxLength = 80): string {
  for (const line of note.text.split(/\r?\n/)) {
    const trimmed = trimDiaryNoteText(line);
    if (trimmed.length > 0) {
      return clipScalars(trimmed, maxLength);
    }
  }
  return "";
}

/** Extracts a single-line preview snippet by collapsing whitespace runs and clipping to `maxLength`. */
export function extractDiaryNotePreview(note: Pick<Note, "text">, maxLength = 140): string {
  const normalized = trimDiaryNoteText(note.text).replace(/\s+/g, " ");
  return clipScalars(normalized, maxLength);
}

/** Returns a non-mutating copy of `notes` sorted newest first by `at`, tie-breaking ascending by `uid`. */
export function sortDiaryNotesNewestFirst<T extends Pick<Note, "at" | "uid">>(notes: readonly T[]): T[] {
  return [...notes].sort((a, b) => {
    if (a.at < b.at) return 1;
    if (a.at > b.at) return -1;
    if (a.uid < b.uid) return -1;
    if (a.uid > b.uid) return 1;
    return 0;
  });
}

/** Counts total, owner, and assistant notes in a Diary note list. */
export function countDiaryNotesByAuthor(notes: readonly Pick<Note, "who">[]): {
  readonly total: number;
  readonly owner: number;
  readonly assistant: number;
} {
  let owner = 0;
  let assistant = 0;
  for (const note of notes) {
    if (isAssistantDiaryNote(note)) {
      assistant += 1;
    } else if (note.who === DIARY_OWNER_AUTHOR) {
      owner += 1;
    }
  }
  return { total: notes.length, owner, assistant };
}
