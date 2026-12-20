import { amountText } from "@/features/approvals/model";
import type { CastRole } from "@/theme/warm";
import { castRoleFor } from "@/ui/cast";
import type { NeedsItem } from "./model";

// The Waiting deck's words around a card: whose face peeks over it, its meta line, and what its hold says.

/** Who asks: the teammate whose face peeks over the card, by name and cast role (your own assistant is the lead). */
export function askerOf(item: NeedsItem, agentName: string): { name: string; role: CastRole } {
  if (item.kind === "approval") {
    const name = item.agentLabel.trim() || agentName;
    return { name, role: name === agentName ? "lead" : castRoleFor({ id: item.approval.agent, name }) };
  }
  const name = item.row.who?.trim() || agentName;
  return { name, role: name === agentName ? "lead" : castRoleFor({ name }) };
}

/** The card's meta line: who asks and for which project ("Maya · Toronto trip"), and a stale ask's warning. */
export function cardMeta(item: NeedsItem, askerName: string, showProject: boolean): string {
  return [askerName, showProject ? item.projectName : null, item.stale ? "may be outdated" : null].filter(Boolean).join(" · ");
}

/** A payment's amount as its approval shows it ("$248.00 USD"), or null for anything else. */
function paymentAmount(item: NeedsItem): string | null {
  if (item.kind !== "approval" || item.approval.amountCents == null || item.approval.amountCents <= 0) return null;
  return amountText(item.approval.amountCents, item.currency);
}

/** Under a hold-to-confirm at rest, after a lock: what the hold does ("Press and hold to pay $248.00 USD"). */
export function holdHint(item: NeedsItem): string {
  const amount = paymentAmount(item);
  if (amount) return `Press and hold to pay ${amount}`;
  return item.kind === "approval" ? "Press and hold to approve" : "Press and hold to confirm";
}

/** Under it while it is held: letting go cancels, and nothing has gone out (been charged, for a payment) yet. */
export function holdingNote(item: NeedsItem): string {
  return paymentAmount(item) ? "Let go to cancel. Nothing is charged yet." : "Let go to cancel. Nothing is sent yet.";
}

/** The compact row of the next card peeking under the front one: its question, and why it waits (or its project). */
export function nextCardLines(item: NeedsItem): { title: string; subtitle: string } {
  return { title: item.headline, subtitle: item.whyNow?.trim() || item.projectName };
}
