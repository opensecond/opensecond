import type { SetStateAction } from "react";
import { minTap } from "@/theme/tokens";

export { appendSaid, busySendHint, composerActions, sendAction, slashMatches, type SlashShortcut } from "@opensecond/content-core/composer";

/** Each room's draft after a change to one room's: the others stay as they were, and an emptied one is dropped. */
export function setDraft(drafts: Readonly<Record<number, string>>, room: number, change: SetStateAction<string>): Record<number, string> {
  const next = typeof change === "function" ? change(drafts[room] ?? "") : change;
  const { [room]: _was, ...others } = drafts;
  return next === "" ? others : { ...others, [room]: next };
}

/** The hit slop on each side that gives a button of `size` points the app's minimum touch area (minTap). */
export const slopFor = (size: number): number => Math.max(0, (minTap - size) / 2);
