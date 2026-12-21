/** How a plain-text note reads in the Notes pane (W5.2): first line is the title, `- [ ]` lines are its to-dos. */

export interface NoteTodo {
  text: string;
  done: boolean;
  /** Its line in the note's text, so ticking it rewrites just that line. */
  line: number;
}

export interface NoteDoc {
  title: string;
  /** The other lines, in order; `**bold**` stays marked for the reader to draw. */
  body: string[];
  todos: NoteTodo[];
  /** One line for the list. */
  preview: string;
}

const TODO_LINE = /^\s*[-*]\s+\[( |x|X)\]\s+(.*)$/;
const TODO_HEADING = /^\s*(#+\s*)?to ?do:?\s*$/i;

export function readNote(text: string): NoteDoc {
  const lines = text.split("\n");
  let title = "";
  const body: string[] = [];
  const todos: NoteTodo[] = [];
  lines.forEach((raw, line) => {
    const todo = TODO_LINE.exec(raw);
    if (todo) {
      todos.push({ text: todo[2]!.trim(), done: todo[1] !== " ", line });
      return;
    }
    const trimmed = raw.trim();
    if (!trimmed) return;
    if (!title) {
      title = trimmed.replace(/^#+\s*/, "");
      return;
    }
    if (TODO_HEADING.test(trimmed)) return;
    body.push(trimmed);
  });
  const preview = (body[0] ?? todos[0]?.text ?? "").replace(/\*\*/g, "");
  return { title: title || todos[0]?.text || "Untitled note", body, todos, preview };
}

/** The note's text with one to-do ticked or unticked. */
export function setTodo(text: string, line: number, done: boolean): string {
  const lines = text.split("\n");
  const raw = lines[line];
  if (raw === undefined || !TODO_LINE.test(raw)) return text;
  lines[line] = raw.replace(/\[( |x|X)\]/, done ? "[x]" : "[ ]");
  return lines.join("\n");
}

/** Splits `**bold**` runs out of a line; odd parts are bold. */
export function boldRuns(line: string): string[] {
  return line.split(/\*\*(.+?)\*\*/);
}

function sameDay(a: Date, b: Date): boolean {
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
}

/** "2:05 PM" today, "Yesterday", "Dec 12", or "Dec 12, 2025". */
export function noteListWhen(at: string, now: Date = new Date()): string {
  const d = new Date(at);
  if (Number.isNaN(d.getTime())) return "";
  if (sameDay(d, now)) return d.toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" });
  const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1);
  if (sameDay(d, yesterday)) return "Yesterday";
  const opts: Intl.DateTimeFormatOptions =
    d.getFullYear() === now.getFullYear() ? { month: "short", day: "numeric" } : { month: "short", day: "numeric", year: "numeric" };
  return d.toLocaleDateString("en-US", opts);
}

/** "December 20, 2026 at 10:40 AM". */
export function noteDateLine(at: string): string {
  const d = new Date(at);
  if (Number.isNaN(d.getTime())) return "";
  const day = d.toLocaleDateString("en-US", { month: "long", day: "numeric", year: "numeric" });
  const time = d.toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" });
  return `${day} at ${time}`;
}
