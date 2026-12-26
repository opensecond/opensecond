import type { SetStateAction } from "react";
import type { BusySendMode } from "@/api";
import { minTap } from "@/theme/tokens";

/** Each room's draft after a change to one room's: the others stay as they were, and an emptied one is dropped. */
export function setDraft(drafts: Readonly<Record<number, string>>, room: number, change: SetStateAction<string>): Record<number, string> {
  const next = typeof change === "function" ? change(drafts[room] ?? "") : change;
  const { [room]: _was, ...others } = drafts;
  return next === "" ? others : { ...others, [room]: next };
}

/** Dictated words after what's typed, a space between. */
export function appendSaid(typed: string, said: string): string {
  return typed === "" || /\s$/.test(typed) ? typed + said : `${typed} ${said}`;
}

/** What the send button does: send, stop OpenSecond's answer (nothing typed while it works), or nothing yet. */
export function sendAction(input: { text: string; files: number; sending: boolean; working: boolean }): "send" | "stop" | "wait" | "none" {
  if (input.sending) return "wait";
  if (input.text.trim() !== "" || input.files > 0) return "send";
  return input.working ? "stop" : "none";
}

/** Dual-control layout for thread composers where Stop stays visible beside Send while busy. */
export function composerActions(input: { text: string; files: number; sending: boolean; working: boolean; keepStopVisible?: boolean }): {
  showStop: boolean;
  showSend: boolean;
  sendDisabled: boolean;
  wait: boolean;
} {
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

/** Label reflecting what sending will do while the room is already working. */
export function busySendHint(working: boolean, mode: BusySendMode): string | undefined {
  if (!working) return undefined;
  return mode === "interrupt" ? "Interrupt & send" : "Queue message";
}

/** The hit slop on each side that gives a button of `size` points the app's minimum touch area (minTap). */
export const slopFor = (size: number): number => Math.max(0, (minTap - size) / 2);

/** A "/" shortcut the composer offers: its command, what it asks in a few words, and the words it writes in. */
export interface SlashShortcut {
  /** "/test". */
  command: string;
  label: string;
  text: string;
}

/** The shortcuts that start with what's typed, while it's a lone "/word". */
export function slashMatches(text: string, slash: readonly SlashShortcut[]): SlashShortcut[] {
  if (!/^\/\S*$/.test(text)) return [];
  return slash.filter((s) => s.command.startsWith(text.toLowerCase()));
}
