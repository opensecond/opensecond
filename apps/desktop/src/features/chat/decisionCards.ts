import type { DecisionCardBlock, MessageBlock } from "@/api/types.ts";

type DecisionMessageLike = {
  mine: boolean;
  text: string;
  blocks?: readonly MessageBlock[] | null;
};

const LEGACY_RECHECK_RE = /^re-?checked(?::|\s|$)/i;

/** True when text is a legacy standalone re-check notice rather than a real message. */
export function isLegacyRecheckText(text: string): boolean {
  return LEGACY_RECHECK_RE.test(text.trim());
}

/** True when a stored message is a historical legacy "Re-checked: ..." bubble with no structured card. */
export function isLegacyRecheckMessage(msg: DecisionMessageLike): boolean {
  return !msg.mine && !(msg.blocks && msg.blocks.length > 0) && isLegacyRecheckText(msg.text);
}

/** Formats an ISO timestamp as a quiet waiting age (`since Nov 5`, adding year only across years). */
export function formatWaitingSince(iso: string | null | undefined, now: Date = new Date()): string | null {
  if (!iso) return null;
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return null;
  const opts: Intl.DateTimeFormatOptions =
    date.getFullYear() === now.getFullYear() ? { month: "short", day: "numeric" } : { month: "short", day: "numeric", year: "numeric" };
  return `since ${date.toLocaleDateString("en-US", opts)}`;
}

/** Returns all task ids that have an open inline `DecisionCardBlock` with selectable options in `messages`. */
export function inlineDecisionTaskIds(messages: readonly Pick<DecisionMessageLike, "mine" | "blocks">[] | undefined): Set<number> {
  const ids = new Set<number>();
  if (!messages || messages.length === 0) return ids;
  for (const msg of messages) {
    if (msg.mine || !msg.blocks?.length) continue;
    for (const block of msg.blocks) {
      if (block.kind !== "decision") continue;
      const card = block.payload as DecisionCardBlock | undefined;
      if (!card || card.taskId == null) continue;
      if (card.state === "answered" || card.state === "resolved") continue;
      const hasOptions = (card.options?.length ?? 0) > 0 || (card.choices?.length ?? 0) > 0;
      if (hasOptions) ids.add(card.taskId);
    }
  }
  return ids;
}

/** Whether a message list already contains an open inline `DecisionCardBlock` with selectable options. */
export function hasOpenInlineDecision(
  messages: readonly Pick<DecisionMessageLike, "mine" | "blocks">[] | undefined,
  taskId?: number | null,
): boolean {
  if (!messages || messages.length === 0) return false;
  for (const msg of messages) {
    if (msg.mine || !msg.blocks?.length) continue;
    for (const block of msg.blocks) {
      if (block.kind !== "decision") continue;
      const card = block.payload as DecisionCardBlock | undefined;
      if (!card) continue;
      if (card.state === "answered" || card.state === "resolved") continue;
      if (taskId != null && card.taskId != null && card.taskId !== taskId) continue;
      const hasOptions = (card.options?.length ?? 0) > 0 || (card.choices?.length ?? 0) > 0;
      if (hasOptions) return true;
    }
  }
  return false;
}

/** Maps raw server option strings to friendly button labels (`Done` -> `I did it`). */
export function decisionOptionLabel(option: string): string {
  return option.trim().toLowerCase() === "done" ? "I did it" : option;
}

export interface NormalizedDecisionOption {
  choiceValue: string;
  title: string;
  subtitle: string | null;
  footerNote: string | null;
  badge: string | null;
  ctaLabel: string;
  recommended: boolean;
}

/** Normalizes a `DecisionCardBlock`'s rich `choices` or plain `options` into renderable option cards. */
export function normalizeDecisionOptions(block: DecisionCardBlock): NormalizedDecisionOption[] {
  const choices = block.choices ?? [];
  const options = block.options ?? [];
  const notes = block.notes ?? [];
  const hasChoices = choices.length > 0;
  const count = hasChoices ? choices.length : options.length;
  const out: NormalizedDecisionOption[] = [];

  for (let i = 0; i < count; i += 1) {
    const choice = hasChoices ? choices[i] : undefined;
    const rawLabel = choice?.label ?? options[i] ?? "";
    const choiceValue = rawLabel.trim();
    if (!choiceValue) continue;
    const title = choice?.title?.trim() || choiceValue;
    const fieldLine = choice?.fields
      ?.map((f) => f.v.trim())
      .filter(Boolean)
      .join(" · ");
    const subtitle = choice?.summary?.trim() || fieldLine || notes[i]?.trim() || null;
    const footerNote = choice?.why?.trim() || choice?.then?.trim() || null;
    const recommended = block.recommend === i;
    const badge = recommended ? "Recommended" : choice?.badge?.trim() || null;
    out.push({
      choiceValue,
      title,
      subtitle,
      footerNote,
      badge,
      ctaLabel: decisionOptionLabel(choiceValue),
      recommended,
    });
  }

  return out;
}

/** Returns false when the bubble prose already displays the decision question verbatim. */
export function shouldShowDecisionQuestion(messageText: string | undefined, question: string | undefined): boolean {
  const q = (question ?? "").trim();
  if (!q) return false;
  const body = (messageText ?? "").trim();
  if (!body) return true;
  return !body.toLowerCase().includes(q.toLowerCase());
}
