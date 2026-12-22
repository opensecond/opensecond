import type { AgentRow, DecisionChoice } from "@/api/types.ts";
import type { TeammateRole } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import type { NeedsItem } from "./needsModel.ts";

/**
 * "Waiting for your yes" as a few calm cards (the W1 layout): when only a handful of things wait, each one is a card you
 * answer in place. A pick between quotes is a comparison, a payment is held until you hold to pay, a message to send
 * shows what will go out, and anything else is its question with its answers.
 */
export const EDITORIAL_MAX_ITEMS = 4;

export interface WaitingAsker {
  name: string;
  role: TeammateRole;
  /** Its room, where "Ask … something" and "Change it" lead. */
  roomId: number | null;
}

interface CardBase {
  item: NeedsItem;
  asker: WaitingAsker;
  /** What it is about ("Home & Reno"), when it belongs somewhere. */
  context: string | null;
  /** "8 min ago", or how long a hold lasts ("Held until midnight"). */
  when: string | null;
}

export interface CompareOption {
  label: string;
  price: string | null;
  note: string | null;
  rows: { k: string; v: string }[];
}

export type WaitingCard =
  | (CardBase & { kind: "compare"; question: string; options: CompareOption[]; recommended: number })
  | (CardBase & { kind: "pay"; amount: string; detail: string; safety: string | null })
  | (CardBase & { kind: "message"; title: string; quote: string | null; connector: string | null })
  | (CardBase & { kind: "ask"; question: string; options: string[] });

const NUMBER_WORDS = ["", "One", "Two", "Three", "Four"] as const;

/** "Three quick answers," and its serif tail "then you're clear." */
export function editorialHeading(count: number): { lead: string; tail: string } {
  const word = NUMBER_WORDS[count] ?? String(count);
  return { lead: `${word} quick ${count === 1 ? "answer" : "answers"}, `, tail: "then you\u2019re clear." };
}

/** Short enough for the calm cards: a few things, none parked for later and none a sign-in to fix. */
export function fitsEditorial(active: readonly NeedsItem[], laterCount: number): boolean {
  if (active.length === 0 || active.length > EDITORIAL_MAX_ITEMS || laterCount > 0) return false;
  return active.every((it) => !it.connectionAlert && it.gate !== "handoff" && it.gate !== "verify");
}

/** "just now", "8 min ago", "2 hr ago", "yesterday", "3 days ago". */
export function agoLabel(iso: string | null | undefined, now = Date.now()): string | null {
  const t = iso ? Date.parse(iso) : Number.NaN;
  if (!Number.isFinite(t)) return null;
  const min = Math.max(0, Math.round((now - t) / 60_000));
  if (min < 1) return "just now";
  if (min < 60) return `${min} min ago`;
  const hr = Math.round(min / 60);
  if (hr < 24) return `${hr} hr ago`;
  const days = Math.round(hr / 24);
  return days === 1 ? "yesterday" : `${days} days ago`;
}

/** How long a held payment waits: "Held until midnight", or "Held until 6:00 PM". */
export function heldUntilLabel(iso: string | null | undefined): string | null {
  const t = iso ? new Date(iso) : null;
  if (!t || Number.isNaN(t.getTime())) return null;
  if (t.getHours() === 23 && t.getMinutes() >= 30) return "Held until midnight";
  if (t.getHours() === 0 && t.getMinutes() === 0) return "Held until midnight";
  return `Held until ${t.toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" })}`;
}

/** Whole dollars without cents ("$248"), cents when there are some ("$12.50"). */
export function moneyLabel(cents: number, currency?: string | null): string {
  const code = (currency ?? "USD").toUpperCase();
  const whole = cents % 100 === 0;
  try {
    return new Intl.NumberFormat("en-US", {
      style: "currency",
      currency: code,
      minimumFractionDigits: whole ? 0 : 2,
      maximumFractionDigits: whole ? 0 : 2,
    }).format(cents / 100);
  } catch {
    return `${(cents / 100).toFixed(whole ? 0 : 2)} ${code}`;
  }
}

function askerFor(
  agentId: string | null | undefined,
  fallbackName: string | null | undefined,
  agents: readonly AgentRow[],
  lead: WaitingAsker,
): WaitingAsker {
  if (!agentId || agentId === "main") return lead;
  const agent = agents.find((a) => a.id === agentId);
  if (!agent) return { name: fallbackName?.trim() || agentId, role: castRoleFor({ id: agentId, name: fallbackName }), roomId: null };
  return { name: agent.name, role: castRoleFor(agent), roomId: agent.dmRoomId ?? agent.room ?? null };
}

function compareOptions(choices: readonly DecisionChoice[] | null | undefined): CompareOption[] {
  return (choices ?? []).map((c) => ({
    label: c.title?.trim() || c.label,
    price: c.badge?.trim() || null,
    note: c.summary?.trim() || c.why?.trim() || null,
    rows: (c.fields ?? []).filter((f) => f.k && f.v),
  }));
}

/** The connector a message goes out through, from an approval target like `gmail:Maya Patel`. */
function connectorOf(target: string): string | null {
  const head = target.split(":")[0]?.trim().toLowerCase();
  return head && head !== target.trim().toLowerCase() ? head : null;
}

export function buildWaitingCards(
  items: readonly NeedsItem[],
  opts: { agents: readonly AgentRow[]; leadName: string; leadRoomId: number | null; now?: number },
): WaitingCard[] {
  const lead: WaitingAsker = { name: opts.leadName, role: "lead", roomId: opts.leadRoomId };
  const now = opts.now ?? Date.now();
  return items.map<WaitingCard>((item) => {
    const context = item.projectName && item.projectName !== "Other" ? item.projectName : null;
    const appr = item.approval;
    if (appr) {
      const asker = askerFor(appr.agent, appr.agentName, opts.agents, lead);
      if (typeof appr.amountCents === "number" && appr.amountCents > 0) {
        return {
          kind: "pay",
          item,
          asker,
          context,
          when: heldUntilLabel(appr.expiresAt) ?? agoLabel(appr.createdAt, now),
          amount: moneyLabel(appr.amountCents, appr.amountCurrency),
          detail: appr.summary,
          safety: appr.text?.trim() || null,
        };
      }
      return {
        kind: "message",
        item,
        asker,
        context,
        when: agoLabel(appr.createdAt, now),
        title: appr.summary,
        quote: appr.text?.trim() || null,
        connector: connectorOf(appr.target),
      };
    }
    const asker = askerFor(item.issue?.agent, null, opts.agents, lead);
    const when = agoLabel(item.askedAt, now);
    const decision = item.decision;
    const options = compareOptions(decision?.choices);
    if (item.gate === "choose" && options.length >= 2) {
      const rec =
        typeof decision?.recommend === "number" && decision.recommend >= 0 && decision.recommend < options.length ? decision.recommend : 0;
      return { kind: "compare", item, asker, context, when, question: decision?.question ?? item.title, options, recommended: rec };
    }
    return {
      kind: "ask",
      item,
      asker,
      context,
      when,
      question: decision?.question ?? item.title,
      options: (decision?.options ?? []).filter(Boolean).slice(0, 3),
    };
  });
}

/** The big card first (a comparison when there is one), then the rest two to a row. */
export function arrangeWaitingCards(cards: readonly WaitingCard[]): { hero: WaitingCard | null; rest: WaitingCard[] } {
  const heroIdx = Math.max(
    0,
    cards.findIndex((c) => c.kind === "compare"),
  );
  const hero = cards[heroIdx] ?? null;
  const rest = cards.filter((_, i) => i !== heroIdx);
  // Money first, then what goes out in your name, then anything else; the order the queue gave them otherwise.
  const rank: Record<WaitingCard["kind"], number> = { pay: 0, message: 1, compare: 2, ask: 3 };
  return {
    hero,
    rest: rest
      .map((c, i) => ({ c, i }))
      .sort((a, b) => rank[a.c.kind] - rank[b.c.kind] || a.i - b.i)
      .map(({ c }) => c),
  };
}
