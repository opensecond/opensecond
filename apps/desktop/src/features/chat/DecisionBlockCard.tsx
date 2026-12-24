import { useState } from "react";
import type { DecisionCardBlock } from "@/api/types.ts";
import { Icon, cn, useToast } from "@/design-system/index.ts";
import { copyToClipboard } from "@/features/phase3Data.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { normalizeDecisionOptions, shouldShowDecisionQuestion } from "./decisionCards.ts";
import { canonicalThreadRef, sendToThread, tryThreadRoute } from "./sidebar/sendToThread.ts";

export interface DecisionBlockCardProps {
  block: DecisionCardBlock;
  messageText?: string;
  roomId: number;
  onDecisionAnswered?: () => void;
}

/**
 * Interactive ask-linked decision option cards rendered directly inside the agent's message bubble.
 * Reads option content and resolution state from the hydrated `DecisionCardBlock` and resolves the
 * underlying ask record directly so inline state, header pill, and Needs you stay in sync.
 */
export function DecisionBlockCard({ block, messageText, roomId, onDecisionAnswered }: DecisionBlockCardProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const taskStatus = useWorkspace((s) => (block.taskId != null ? s.state?.issues?.find((i) => i.id === block.taskId)?.status : undefined));
  const [submitting, setSubmitting] = useState<string | null>(null);
  const [optimisticChoice, setOptimisticChoice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copiedDraft, setCopiedDraft] = useState(false);

  const options = normalizeDecisionOptions(block);
  const answeredChoice = optimisticChoice ?? block.answeredChoice ?? null;
  const isAnswered = block.state === "answered" || optimisticChoice !== null;
  const resolvedFromStore = block.state == null && taskStatus != null && taskStatus !== "waiting";
  const isResolved = isAnswered || block.state === "resolved" || resolvedFromStore;
  const showQuestion = shouldShowDecisionQuestion(messageText, block.question);

  const handlePick = async (choice: string) => {
    if (isResolved || submitting !== null) return;
    setError(null);
    setSubmitting(choice);
    setOptimisticChoice(choice);
    try {
      const client = store.getState().connectionMode === "preview" ? null : store.getState().getClient();
      const targetRoom = block.threadId ?? roomId;
      if (client) {
        if (block.sessionId) {
          await sendToThread(
            client,
            {
              threadRoomId: block.threadId ?? targetRoom,
              parentRoomId: roomId,
              taskId: block.taskId ?? null,
              sessionId: block.sessionId,
              isWorking: true,
            },
            { text: choice, files: [] },
          );
        } else if (block.taskId != null || block.threadId != null) {
          const ref = canonicalThreadRef({
            threadRoomId: block.threadId ?? null,
            taskId: block.taskId ?? null,
            sessionId: null,
          });
          await tryThreadRoute(ref, client.updateThreadWork && ((r) => client.updateThreadWork(r, { decideChoice: choice })), async () => {
            if (block.taskId != null) {
              await client.applySettings({ taskDecide: block.taskId, choice });
            } else {
              await client.steerThread(targetRoom, { text: choice, files: [] });
            }
          });
        }
        await store.getState().refreshRoomState();
        if (typeof client.history === "function") {
          const page = await client.history(targetRoom, { after: 0 }).catch(() => null);
          if (page?.chat?.length) {
            store.getState().appendRoomMessages(targetRoom, page.chat);
          }
        }
      }
      onDecisionAnswered?.();
    } catch (err) {
      setOptimisticChoice(null);
      const message = err instanceof Error ? err.message : "Could not record your answer";
      setError(message);
      pushToast({ title: "Could not send decision", description: message, tone: "danger" });
    } finally {
      setSubmitting(null);
    }
  };

  const handleCopyDraft = () => {
    if (!block.draft) return;
    copyToClipboard(block.draft)
      .then((ok) => {
        if (!ok) return;
        setCopiedDraft(true);
        window.setTimeout(() => setCopiedDraft(false), 1800);
      })
      .catch(() => undefined);
  };

  return (
    <div data-testid="inline-decision-card" className="mt-2.5 flex flex-col gap-1.5">
      {showQuestion && <p className="text-chat leading-snug text-[var(--eh-text)]">{block.question}</p>}

      {block.context?.trim() && <p className="text-caption leading-snug text-[var(--eh-text-muted)]">{block.context.trim()}</p>}

      {block.brief && block.brief.length > 0 && (
        <ul className="text-caption flex flex-col gap-1 leading-snug text-[var(--eh-text-muted)]">
          {block.brief.map((item) => (
            <li key={item} className="flex gap-1.5">
              <span aria-hidden="true">•</span>
              <span>{item}</span>
            </li>
          ))}
        </ul>
      )}

      {block.draft?.trim() && (
        <div className="mt-0.5 flex flex-col gap-1 rounded-xl border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3 py-2">
          <div className="flex items-center justify-between text-micro text-[var(--eh-text-faint)]">
            <span className="font-semibold">Draft message</span>
            <button
              type="button"
              onClick={handleCopyDraft}
              className="font-semibold text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]"
            >
              {copiedDraft ? "Copied" : "Copy"}
            </button>
          </div>
          <p className="whitespace-pre-wrap text-caption text-[var(--eh-text)]">{block.draft}</p>
        </div>
      )}

      {options.length > 0 && (
        <div className="mt-1 flex flex-col gap-2">
          {options.map((opt, idx) => {
            const chosen = answeredChoice !== null && opt.choiceValue.toLowerCase() === answeredChoice.toLowerCase();
            const dimmed = isResolved && answeredChoice !== null && !chosen;
            const useRec = !isResolved && opt.recommended;
            const cls = cn(
              "flex w-full flex-col rounded-xl border px-3 py-2.5 text-left transition-opacity duration-150",
              !chosen && !useRec && "border-[var(--eh-border)] bg-[var(--eh-surface-raised)]",
              useRec && "bg-[var(--eh-sun-soft)]",
              !isResolved && "cursor-pointer active:opacity-90",
              dimmed && "opacity-50",
              submitting !== null && "opacity-75",
            );
            const cardStyle = chosen
              ? {
                  borderWidth: 1.5,
                  borderColor: "color-mix(in srgb, var(--eh-success) 42%, transparent)",
                  backgroundColor: "color-mix(in srgb, var(--eh-success) 12%, transparent)",
                }
              : useRec
                ? {
                    borderWidth: 1.5,
                    borderColor: "color-mix(in srgb, var(--eh-sun) 38%, transparent)",
                  }
                : undefined;

            const body = (
              <>
                <div className="flex items-center justify-between gap-2">
                  <span
                    className={cn(
                      "text-list min-w-0 flex-1 leading-snug tracking-tight text-[var(--eh-text)]",
                      useRec || chosen ? "font-bold" : "font-semibold",
                    )}
                  >
                    {opt.title}
                  </span>
                  {chosen ? (
                    <span
                      className="text-micro inline-flex shrink-0 items-center gap-1 rounded-full border px-2 py-0.5 font-bold text-[var(--eh-success)]"
                      style={{ borderColor: "color-mix(in srgb, var(--eh-success) 42%, transparent)" }}
                    >
                      <Icon name="check" className="h-3 w-3" aria-hidden="true" />
                      Chosen
                    </span>
                  ) : useRec ? (
                    <span
                      className="text-micro shrink-0 rounded-full px-2 py-0.5 font-bold whitespace-nowrap text-[var(--eh-sun-text)]"
                      style={{ backgroundColor: "color-mix(in srgb, var(--eh-sun) 22%, transparent)" }}
                    >
                      Recommended
                    </span>
                  ) : !isResolved ? (
                    <span className="text-micro inline-flex h-6 shrink-0 items-center gap-0.5 rounded-full border border-[var(--eh-border)] bg-[var(--eh-card-bg)] pr-2 pl-2.5 font-semibold text-[var(--eh-text)]">
                      <span>{opt.ctaLabel}</span>
                      <Icon name="chevron-right" className="h-3 w-3" aria-hidden="true" />
                    </span>
                  ) : null}
                </div>

                {opt.subtitle && <div className="text-caption mt-0.5 text-[var(--eh-text-muted)] tabular-nums">{opt.subtitle}</div>}

                {useRec && (
                  <div
                    className="mt-2 flex items-center justify-between gap-2 border-t pt-2"
                    style={{ borderTopColor: "color-mix(in srgb, var(--eh-sun) 34%, transparent)" }}
                  >
                    <span className="text-micro min-w-0 flex-1 font-medium text-[var(--eh-text-muted)]">{opt.footerNote ?? ""}</span>
                    <span className="text-micro inline-flex h-6 shrink-0 items-center gap-0.5 rounded-full bg-[var(--eh-sun)] pr-2 pl-2.5 font-bold text-[var(--eh-sun-ink)]">
                      <span>{opt.ctaLabel}</span>
                      <Icon name="chevron-right" className="h-3 w-3" aria-hidden="true" />
                    </span>
                  </div>
                )}
              </>
            );

            if (isResolved) {
              return (
                <div
                  key={`${opt.choiceValue}-${idx}`}
                  data-testid={`inline-decision-option-${idx}`}
                  aria-disabled="true"
                  className={cls}
                  style={cardStyle}
                >
                  {body}
                </div>
              );
            }

            return (
              <button
                key={`${opt.choiceValue}-${idx}`}
                type="button"
                disabled={submitting !== null}
                data-testid={`inline-decision-option-${idx}`}
                onClick={() => {
                  handlePick(opt.choiceValue).catch(() => undefined);
                }}
                className={cls}
                style={cardStyle}
              >
                {body}
              </button>
            );
          })}
        </div>
      )}

      {isAnswered && options.length === 0 && answeredChoice && (
        <div
          data-testid="inline-decision-resolved"
          className="text-caption mt-1 inline-flex items-center gap-1.5 self-start rounded-full border px-2.5 py-1 font-semibold text-[var(--eh-success)]"
          style={{
            borderColor: "color-mix(in srgb, var(--eh-success) 42%, transparent)",
            backgroundColor: "color-mix(in srgb, var(--eh-success) 12%, transparent)",
          }}
        >
          <Icon name="check" className="h-3 w-3" aria-hidden="true" />
          <span>Chosen · {answeredChoice}</span>
        </div>
      )}

      {isResolved && !isAnswered && (
        <div
          data-testid="inline-decision-resolved"
          className="mt-1 inline-flex items-center gap-1.5 self-start rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-2.5 py-1 text-caption font-medium text-[var(--eh-text-muted)]"
        >
          <span>Resolved</span>
        </div>
      )}

      {error && (
        <p data-testid="inline-decision-error" className="text-caption text-[var(--eh-danger)]">
          {error}
        </p>
      )}

      {!isResolved && options.length > 0 && (
        <span className="text-micro mt-1 font-medium text-[var(--eh-text-faint)]">Tap an option or reply below</span>
      )}
    </div>
  );
}
