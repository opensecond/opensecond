import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { Button, Icon, TEAMMATE_CAST, TeammateAvatar, cn } from "@/design-system/index.ts";
import { markForConnector } from "@/features/connections/connectorMarks.ts";
import { HoldToConfirmButton } from "./HoldToConfirmButton.tsx";
import { NeedsYouHeader } from "./NeedsYouHeader.tsx";
import { UNDO_WINDOW_MS, UndoStrip } from "./UndoStrip.tsx";
import { arrangeWaitingCards, editorialHeading, type WaitingAsker, type WaitingCard } from "./waitingCards.ts";
import type { NeedsItem } from "./needsModel.ts";

export interface WaitingForYesProps {
  cards: readonly WaitingCard[];
  /** Item ids being sent to the server right now. */
  submitting: ReadonlySet<string>;
  onChoose: (item: NeedsItem, choice: string) => void;
  onApproval: (item: NeedsItem, decision: "approve" | "reject") => void;
  /** Opens the asker's room (to ask it something, or to change what it wrote). */
  onOpenAsker: (asker: WaitingAsker, item: NeedsItem) => void;
  /** Opens the full queue (Later, Focus and filters) in place of the cards. */
  onShowQueue?: () => void;
}

const CARD = "relative rounded-[20px] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)] px-[22px] pt-5 pb-[22px]";
const BTN = "text-body! tracking-[-0.01em]!";
const QUIET = "text-body! tracking-[-0.01em]! px-3! text-[var(--eh-text-muted)]! hover:bg-transparent! hover:text-[var(--eh-text)]!";

/** Unified Needs You card header (28px chip + context + live tabular-nums "Waiting N min"). */
function FromLine({ card }: { card: WaitingCard }) {
  return (
    <NeedsYouHeader
      agentName={card.asker.name}
      role={card.asker.role}
      context={card.context}
      askedAt={card.item.askedAt}
      trailing={card.kind === "pay" && card.when ? <span>{card.when}</span> : undefined}
    />
  );
}

function Actions({ children, push = false }: { children: ReactNode; push?: boolean }) {
  return <div className={cn("flex flex-wrap items-center gap-2", push ? "mt-auto pt-4" : "mt-4")}>{children}</div>;
}

function CompareCard({
  card,
  busy,
  onChoose,
  onOpenAsker,
}: { card: Extract<WaitingCard, { kind: "compare" }>; busy: boolean } & Pick<WaitingForYesProps, "onChoose" | "onOpenAsker">) {
  const [picked, setPicked] = useState(card.recommended);
  const chosen = card.options[picked] ?? card.options[0]!;
  const other = card.options.find((_, i) => i !== picked);
  return (
    <>
      <h2 className="mt-2.5 text-lead leading-[1.35] font-semibold tracking-[-0.022em] text-[var(--eh-text)]">{card.question}</h2>
      <div
        role="radiogroup"
        aria-label={card.question}
        className="mt-3.5 grid gap-3"
        style={{ gridTemplateColumns: `repeat(${Math.min(card.options.length, 3)}, minmax(0, 1fr))` }}
      >
        {card.options.map((opt, i) => {
          const on = i === picked;
          return (
            <button
              key={opt.label}
              type="button"
              role="radio"
              aria-checked={on}
              data-testid={`waiting-option-${i}`}
              onClick={() => setPicked(i)}
              className={cn(
                "rounded-[15px] border bg-[var(--eh-sidebar-bg)] px-[17px] pt-[15px] pb-[9px] text-left transition-[border-color,box-shadow] duration-150",
                "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]",
                on
                  ? "border-[var(--eh-text)] shadow-[inset_0_0_0_1px_var(--eh-text)]"
                  : "border-[var(--eh-border-subtle)] hover:border-[var(--eh-border)]",
              )}
            >
              <span className="flex items-baseline justify-between gap-3 text-body-lg font-semibold text-[var(--eh-text)]">
                <span className="truncate">{opt.label}</span>
                {opt.price && <span className="shrink-0 text-card-title tracking-[-0.03em] tabular-nums">{opt.price}</span>}
              </span>
              {opt.note && <span className="-mt-0.5 block text-caption text-[var(--eh-text-faint)]">{opt.note}</span>}
              {opt.rows.length > 0 && (
                <dl className="mt-[9px]">
                  {opt.rows.map((row) => (
                    <div key={row.k} className="flex justify-between gap-3 border-t border-[var(--eh-border-subtle)] py-1.5 text-body">
                      <dt className="text-[var(--eh-text-muted)]">{row.k}</dt>
                      <dd className="font-medium text-[var(--eh-text)]">{row.v}</dd>
                    </div>
                  ))}
                </dl>
              )}
            </button>
          );
        })}
      </div>
      <Actions>
        <Button
          variant="yes"
          size="lg"
          className={BTN}
          loading={busy}
          data-testid="waiting-yes"
          onClick={() => onChoose(card.item, chosen.label)}
        >
          Yes, go with {chosen.label}
        </Button>
        {other && (
          <Button variant="secondary" size="lg" className={BTN} disabled={busy} onClick={() => onChoose(card.item, other.label)}>
            Pick {other.label}
          </Button>
        )}
        <Button variant="ghost" size="lg" className={QUIET} onClick={() => onOpenAsker(card.asker, card.item)}>
          Ask {card.asker.name} something
        </Button>
      </Actions>
    </>
  );
}

function PayCard({
  card,
  busy,
  onApproval,
}: { card: Extract<WaitingCard, { kind: "pay" }>; busy: boolean } & Pick<WaitingForYesProps, "onApproval">) {
  return (
    <>
      <div className="mt-3 flex items-center gap-3.5">
        <span className="grid h-[42px] w-[42px] shrink-0 place-items-center rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)] text-[var(--eh-text)]">
          <Icon name="credit-card" className="h-5 w-5" aria-hidden="true" />
        </span>
        <div className="min-w-0">
          <b className="block text-card-title leading-tight font-semibold tracking-[-0.03em] text-[var(--eh-text)] tabular-nums">
            {card.amount}
          </b>
          <p className="text-body leading-[1.45] text-[var(--eh-text-muted)]">{card.detail}</p>
        </div>
      </div>
      {card.safety && (
        <div className="mt-[13px] flex items-center gap-2 text-list text-[var(--eh-text-muted)]">
          <Icon name="lock" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
          <span>{card.safety}</span>
        </div>
      )}
      <Actions push>
        <HoldToConfirmButton
          tone="sun"
          label={`Hold to pay ${card.amount}`}
          loading={busy}
          icon={<Icon name="alarm" className="h-4 w-4" aria-hidden="true" />}
          data-testid="waiting-hold-pay"
          onConfirm={() => onApproval(card.item, "approve")}
        />
        <Button variant="ghost" size="lg" className={QUIET} disabled={busy} onClick={() => onApproval(card.item, "reject")}>
          Let it go
        </Button>
      </Actions>
    </>
  );
}

function MessageCard({
  card,
  busy,
  onApproval,
  onOpenAsker,
}: { card: Extract<WaitingCard, { kind: "message" }>; busy: boolean } & Pick<WaitingForYesProps, "onApproval" | "onOpenAsker">) {
  const mark = card.connector ? markForConnector(card.connector) : null;
  return (
    <>
      <h2 className="mt-2.5 flex items-center gap-2.5 text-lead leading-[1.35] font-semibold tracking-[-0.022em] text-[var(--eh-text)]">
        {mark?.logo ? (
          <img src={mark.logo} alt="" className="h-5 w-5 shrink-0 object-contain" />
        ) : (
          <Icon name="mail" className="h-5 w-5 shrink-0" aria-hidden="true" />
        )}
        <span>{card.title}</span>
      </h2>
      {card.quote && (
        <p className="mt-3 border-l-2 border-[var(--eh-border)] pl-3.5 text-body leading-normal text-[var(--eh-text-muted)]">
          {`\u201c${card.quote}\u201d`}
        </p>
      )}
      <Actions push>
        <Button
          variant="yes"
          size="lg"
          className={BTN}
          loading={busy}
          data-testid="waiting-send"
          onClick={() => onApproval(card.item, "approve")}
        >
          Yes, send it
        </Button>
        <Button variant="secondary" size="lg" className={BTN} disabled={busy} onClick={() => onOpenAsker(card.asker, card.item)}>
          Change it
        </Button>
      </Actions>
    </>
  );
}

function AskCard({
  card,
  busy,
  onChoose,
  onApproval,
}: { card: Extract<WaitingCard, { kind: "ask" }>; busy: boolean } & Pick<WaitingForYesProps, "onChoose" | "onApproval">) {
  const options = card.options.length > 0 ? card.options : ["Yes"];
  return (
    <>
      <h2 className="mt-2.5 text-lead leading-[1.35] font-semibold tracking-[-0.022em] text-[var(--eh-text)]">{card.question}</h2>
      <Actions push>
        {options.map((opt, i) => (
          <Button
            key={opt}
            variant={i === 0 ? "yes" : "secondary"}
            size="lg"
            className={BTN}
            loading={busy && i === 0}
            disabled={busy}
            onClick={() => (card.item.approval ? onApproval(card.item, i === 0 ? "approve" : "reject") : onChoose(card.item, opt))}
          >
            {opt}
          </Button>
        ))}
      </Actions>
    </>
  );
}

function CardBody({ card, props }: { card: WaitingCard; props: WaitingForYesProps }) {
  const busy = props.submitting.has(card.item.id);
  switch (card.kind) {
    case "compare":
      return <CompareCard card={card} busy={busy} onChoose={props.onChoose} onOpenAsker={props.onOpenAsker} />;
    case "pay":
      return <PayCard card={card} busy={busy} onApproval={props.onApproval} />;
    case "message":
      return <MessageCard card={card} busy={busy} onApproval={props.onApproval} onOpenAsker={props.onOpenAsker} />;
    default:
      return <AskCard card={card} busy={busy} onChoose={props.onChoose} onApproval={props.onApproval} />;
  }
}

/** The Lead peeking over the first card, both hands on its edge. */
function LeadPeek() {
  const hand = TEAMMATE_CAST.lead.deep;
  return (
    <>
      <span
        aria-hidden="true"
        className="pointer-events-none absolute right-[40px] bottom-[calc(100%-20px)] z-0"
        data-testid="waiting-lead-peek"
      >
        <TeammateAvatar role="lead" size={146} decorative />
      </span>
      <span aria-hidden="true" className="absolute inset-0 z-[1] rounded-[19px] bg-[var(--eh-card-bg)]" />
      <i aria-hidden="true" className="absolute -top-2 right-[82px] z-[2] h-4 w-4 rounded-full" style={{ background: hand }} />
      <i aria-hidden="true" className="absolute -top-2 right-[128px] z-[2] h-4 w-4 rounded-full" style={{ background: hand }} />
    </>
  );
}

type PendingUndo = { label: string; remainingSec: number; commit: () => void };

/**
 * "Waiting for your yes" when only a few things wait: an editorial line that counts them ("Three quick answers, then
 * you're clear."), the Lead peeking over the first card, and each ask as a card answered in place.
 * Tier 1/2 confirmations show a 5s mint Undo strip before committing; Tier 3 payments use 1.2s Hold.
 */
export function WaitingForYes(props: WaitingForYesProps) {
  const { hero, rest } = arrangeWaitingCards(props.cards);
  const heading = editorialHeading(props.cards.length);
  const [pending, setPending] = useState<Record<string, PendingUndo>>({});
  const timersRef = useRef<Record<string, { timeout: number; interval: number }>>({});

  const clearCardTimer = useCallback((id: string) => {
    const t = timersRef.current[id];
    if (!t) return;
    window.clearTimeout(t.timeout);
    window.clearInterval(t.interval);
    delete timersRef.current[id];
  }, []);

  useEffect(
    () => () => {
      for (const id of Object.keys(timersRef.current)) {
        const t = timersRef.current[id];
        if (!t) continue;
        window.clearTimeout(t.timeout);
        window.clearInterval(t.interval);
      }
      timersRef.current = {};
    },
    [],
  );

  const scheduleUndo = useCallback(
    (id: string, label: string, commit: () => void) => {
      clearCardTimer(id);
      const startedAt = Date.now();
      const finish = () => {
        clearCardTimer(id);
        setPending((prev) => {
          const next = { ...prev };
          delete next[id];
          return next;
        });
        commit();
      };
      setPending((prev) => ({ ...prev, [id]: { label, remainingSec: UNDO_WINDOW_MS / 1000, commit: finish } }));
      const interval = window.setInterval(() => {
        const left = Math.max(0, (UNDO_WINDOW_MS - (Date.now() - startedAt)) / 1000);
        setPending((prev) => (prev[id] ? { ...prev, [id]: { ...prev[id], remainingSec: left } } : prev));
      }, 250);
      const timeout = window.setTimeout(finish, UNDO_WINDOW_MS);
      timersRef.current[id] = { timeout, interval };
    },
    [clearCardTimer],
  );

  const cancelUndo = useCallback(
    (id: string) => {
      clearCardTimer(id);
      setPending((prev) => {
        const next = { ...prev };
        delete next[id];
        return next;
      });
    },
    [clearCardTimer],
  );

  const wrappedProps: WaitingForYesProps = {
    ...props,
    onChoose: (item, choice) => scheduleUndo(item.id, `Approved · ${choice}`, () => props.onChoose(item, choice)),
    onApproval: (item, decision) => {
      if (decision === "approve" && item.tier !== 3) {
        const label = item.approval?.summary || item.title;
        scheduleUndo(item.id, `Approved · ${label}`, () => props.onApproval(item, decision));
        return;
      }
      props.onApproval(item, decision);
    },
  };

  const renderCardInner = (card: WaitingCard) => {
    const undo = pending[card.item.id];
    return (
      <>
        {undo && (
          <div className="mt-3">
            <UndoStrip label={undo.label} remainingSec={undo.remainingSec} onUndo={() => cancelUndo(card.item.id)} />
          </div>
        )}
        <div className={undo ? "hidden" : undefined}>
          <CardBody card={card} props={wrappedProps} />
        </div>
      </>
    );
  };

  return (
    <div data-testid="waiting-for-yes" className="min-h-0 flex-1 overflow-y-auto">
      <div className="mx-auto w-full max-w-[920px] px-6 pt-[34px] pb-12">
        <h1 className="text-title leading-[1.15] font-semibold tracking-[-0.035em] text-[var(--eh-text)]" data-testid="waiting-heading">
          {heading.lead}
          <span className="eh-serif-accent tracking-[-0.02em]" style={{ fontSize: "1.12em" }}>
            {heading.tail}
          </span>
        </h1>
        <p className="mt-1.5 text-body-lg text-[var(--eh-text-muted)]">
          Everything else is handled. Nothing is sent, booked or paid without your yes.
        </p>
        {hero && (
          <section className={cn(CARD, "mt-[30px]")} data-testid={`waiting-card-${hero.kind}`} aria-label={hero.asker.name}>
            <LeadPeek />
            <div className="relative z-[1]">
              <FromLine card={hero} />
              {renderCardInner(hero)}
            </div>
          </section>
        )}
        {rest.length > 0 && (
          <div className="mt-4 grid grid-cols-1 gap-4 md:grid-cols-2">
            {rest.map((card) => (
              <section
                key={card.item.id}
                className={cn(CARD, "flex flex-col")}
                data-testid={`waiting-card-${card.kind}`}
                aria-label={card.asker.name}
              >
                <FromLine card={card} />
                {renderCardInner(card)}
              </section>
            ))}
          </div>
        )}
        {props.onShowQueue && (
          <div className="mt-6 flex justify-center">
            <Button variant="ghost" size="sm" data-testid="waiting-show-queue" onClick={props.onShowQueue}>
              See them as a list
            </Button>
          </div>
        )}
      </div>
    </div>
  );
}
