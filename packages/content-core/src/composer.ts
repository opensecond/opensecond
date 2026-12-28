import { stripMentionMarks } from "./mentions";

export type SendActionKind = "send" | "stop" | "wait" | "none";

export type ComposerBusySendMode = "queue" | "interrupt";

export interface SendActionInput {
  text: string;
  files: number;
  sending: boolean;
  working: boolean;
}

export interface ComposerActionsInput extends SendActionInput {
  keepStopVisible?: boolean;
}

export interface ComposerActionState {
  showStop: boolean;
  showSend: boolean;
  sendDisabled: boolean;
  wait: boolean;
}

/** A "/" shortcut the composer offers: its command, what it asks in a few words, and the text it inserts. */
export interface SlashShortcut {
  command: string;
  label: string;
  text: string;
}

/** Appends dictated words after what is already typed, inserting a single space when needed. */
export function appendSaid(typed: string, said: string): string {
  if (!said) return typed;
  return typed === "" || /\s$/.test(typed) ? typed + said : `${typed} ${said}`;
}

/** Determines the single primary action for the composer button: send, stop, wait, or none. */
export function sendAction(input: SendActionInput): SendActionKind {
  if (input.sending) return "wait";
  if (input.text.trim() !== "" || input.files > 0) return "send";
  return input.working ? "stop" : "none";
}

/** Dual-control layout for composers where Stop can stay visible beside Send while work is active. */
export function composerActions(input: ComposerActionsInput): ComposerActionState {
  const hasContent = input.text.trim() !== "" || input.files > 0;
  if (input.keepStopVisible && input.working) {
    return {
      showStop: true,
      showSend: hasContent,
      sendDisabled: input.sending,
      wait: input.sending,
    };
  }
  const single = sendAction(input);
  return {
    showStop: single === "stop",
    showSend: single === "send" || single === "wait" || single === "none",
    sendDisabled: single !== "send",
    wait: single === "wait",
  };
}

/** Hint label describing what sending will do while the room is already working. */
export function busySendHint(working: boolean, mode: ComposerBusySendMode): string | undefined {
  if (!working) return undefined;
  return mode === "interrupt" ? "Interrupt & send" : "Queue message";
}

/** Returns shortcuts whose command starts with the lone `/word` currently typed. */
export function slashMatches<T extends SlashShortcut>(text: string, slash: readonly T[]): T[] {
  if (!/^\/\S*$/.test(text)) return [];
  const needle = text.toLowerCase();
  return slash.filter((shortcut) => shortcut.command.toLowerCase().startsWith(needle));
}

/** Normalizes draft text by stripping mention control marks, normalizing line endings to LF, and trimming outer whitespace. */
export function normalizeDraftText(text: string): string {
  return stripMentionMarks(text).replace(/\r\n?/g, "\n").trim();
}
