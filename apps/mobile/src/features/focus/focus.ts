/**
 * Focus in Settings: on or off, and how it stands now. How it reads messages is the Built-in AI setting's
 * (`@/features/settings/builtinAi`). Kept pure for the tests; FocusScreen.tsx draws it.
 */

import type { FocusConfigUpdate, FocusConfigView, FocusExtractionMode, FocusExtractionStatusView, FocusReadingMode } from "@/api";
import type { ChipTone } from "@/ui";

/** What Focus is, in two plain lines. */
export const focusExplainer = [
  "Focus keeps track of what you're working on in each channel.",
  "It follows your messages, task plans and anything you pin, so replies stay on track.",
] as const;

/** The one action while Focus is off. */
export const turnOnFocus = "Turn on Focus";

/** The quiet link to where how Focus reads messages is chosen. */
export const builtinAiLinkLabel = "Uses Built-in AI & Privacy settings →";

/** Where that link goes: the Privacy group, opened at its Built-in AI section. */
export const builtinAiPlace = { group: "privacy", focus: "builtin-ai" } as const;

/** Each way of reading by the name the server gives it. */
const modeLabels: Record<FocusReadingMode, string> = {
  auto_lite: "Ember Lite",
  perceive_local: "Local on this device",
  custom_endpoint: "Your own model",
  manual_and_tasks_only: "Manual only",
};

/** A mode in effect as one of the four ways: an older server's `llm_structured` is a custom model. */
export function readingMode(mode: FocusExtractionMode): FocusReadingMode {
  return mode === "llm_structured" ? "custom_endpoint" : mode;
}

/** The label a way goes by. */
export function modeLabel(mode: FocusExtractionMode): string {
  return modeLabels[readingMode(mode)];
}

/** Whether Focus is on: the config and its status agree, and an older status without the flag counts as on. */
export function focusOn(config: Pick<FocusConfigView, "enabled" | "status">): boolean {
  return config.enabled && config.status.enabled !== false;
}

/** What turning Focus on or off sends. */
export function toggleUpdate(on: boolean): FocusConfigUpdate {
  return { enabled: on };
}

export interface FocusStatusLine {
  /** `Using Ember Lite`, `Manual only · task plans and pins`, `Off`. */
  text: string;
  tone: ChipTone;
  /** Why what runs isn't what was picked, when it isn't. */
  hint: string | null;
}

/** How Focus stands, in a line: what reads messages now, and a hint when that isn't what was picked. */
export function focusStatusLine(status: FocusExtractionStatusView): FocusStatusLine {
  if (status.enabled === false) return { text: "Off", tone: "muted", hint: null };
  const now = readingMode(status.mode);
  const label = status.label.trim() || modeLabel(now);
  const falling = status.configuredMode !== undefined && status.configuredMode !== now;
  const hint = status.hint?.trim() || null;
  if (now === "manual_and_tasks_only") {
    return { text: `${label} · task plans and pins`, tone: falling ? "warning" : "muted", hint };
  }
  return { text: `Using ${label}`, tone: falling ? "warning" : "done", hint };
}

/** The health line: how many messages Focus passed over lately, and why; null when none. */
export function focusHealthLine(status: Pick<FocusExtractionStatusView, "abstainedTurns" | "lastAbstainReason">): string | null {
  const n = status.abstainedTurns;
  if (n <= 0) return null;
  const reason = status.lastAbstainReason?.trim();
  return `Passed over ${n} ${n === 1 ? "message" : "messages"}${reason ? ` · last: ${reason}` : ""}`;
}

export interface ReadingNotice {
  title: string;
  line: string;
  /** The one button, and where it goes: the Account screen to sign in, or Privacy's Built-in AI section. */
  action: { label: string; to: "Account" | typeof builtinAiPlace };
}

/**
 * Why Focus isn't reading messages on its own, with one tap to fix it: while the picked Built-in AI can't run
 * (Ember Lite without a sign-in, a custom model without an address) and nothing else reads them. Null when
 * Focus is off, or something reads messages (signed in, or local on this device).
 */
export function readingNotice(status: FocusExtractionStatusView, hasAccount: boolean): ReadingNotice | null {
  const hint = status.hint?.trim();
  if (status.enabled === false || !hint || readingMode(status.mode) !== "manual_and_tasks_only") return null;
  const line = "Until then, Focus follows task plans and anything you pin.";
  if (status.configuredMode === "auto_lite" && hasAccount) {
    return { title: "Sign in to turn on automatic Focus via Ember Lite", line, action: { label: "Sign in", to: "Account" } };
  }
  return { title: hint, line, action: { label: "Built-in AI settings", to: builtinAiPlace } };
}
