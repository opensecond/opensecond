import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { Icon, TeammateAvatar, cn, useToast } from "@/design-system/index.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { decideIssue, issueConfirmationText } from "./decideIssue.ts";
import { IssueStatusGlyph, TeammateFaceRing } from "./IssueIcons.tsx";
import { nextTeammateNeedingYou, RING_STATE_WORDS, type RingIssue, type TeammateRingSummary } from "./ringsModel.ts";

export interface TeammateIssuesPopoverProps {
  agentId: string;
  anchorRect: { top: number; left: number; right: number; bottom: number };
  orderedAgentIds: readonly string[];
  rings: ReadonlyMap<string, TeammateRingSummary>;
  visitedIds: ReadonlySet<string>;
  onSelectAgent: (nextAgentId: string, anchorFromSidebar?: boolean) => void;
  onOpenChat: (roomId: number) => void;
  onOpenThread?: (issue: RingIssue) => void;
  onClose: (restoreFocus?: boolean) => void;
}

const POPOVER_WIDTH = 380;
const EDGE_GAP = 12;

/**
 * Floating issues popover anchored beside a teammate's ring in the sidebar or Peek card
 * (matching approved desktop frame TDGZESJv1Y / 03-ring-open.png).
 */
export function TeammateIssuesPopover({
  agentId,
  anchorRect,
  orderedAgentIds,
  rings,
  visitedIds,
  onSelectAgent,
  onOpenChat,
  onOpenThread,
  onClose,
}: TeammateIssuesPopoverProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const ring = rings.get(agentId) ?? null;
  const dialogRef = useRef<HTMLDivElement | null>(null);
  const openedAtRef = useRef<number>(Date.now());
  const autoAdvanceRef = useRef<number | null>(null);
  const [expandedTaskId, setExpandedTaskId] = useState<number | null>(null);
  const [busyTaskId, setBusyTaskId] = useState<number | null>(null);
  const [confirmation, setConfirmation] = useState<{ taskId: number; text: string } | null>(null);
  const [liveMsg, setLiveMsg] = useState("");
  const [lastAgentId, setLastAgentId] = useState(agentId);
  const [height, setHeight] = useState(320);

  if (agentId !== lastAgentId) {
    setLastAgentId(agentId);
    setExpandedTaskId(null);
    setBusyTaskId(null);
    setConfirmation(null);
    openedAtRef.current = Date.now();
  }

  useEffect(() => {
    openedAtRef.current = Date.now();
    return () => {
      if (autoAdvanceRef.current !== null) window.clearTimeout(autoAdvanceRef.current);
    };
  }, [agentId]);

  useEffect(() => {
    const node = dialogRef.current;
    if (!node) return undefined;
    const measure = () => setHeight(node.offsetHeight || 320);
    measure();
    if (typeof ResizeObserver === "undefined") return undefined;
    const ro = new ResizeObserver(measure);
    ro.observe(node);
    return () => ro.disconnect();
  }, [agentId, ring?.issues.length, confirmation, expandedTaskId]);

  // Focus first primary button (or first issue header) when opening or switching teammate.
  useEffect(() => {
    const node = dialogRef.current;
    if (!node) return;
    const primary =
      node.querySelector<HTMLElement>("[data-ring-primary-option='true']") ??
      node.querySelector<HTMLElement>("[data-ring-issue-toggle='true']") ??
      node.querySelector<HTMLElement>("button:not([disabled])");
    primary?.focus({ preventScroll: true });
  }, [agentId]);

  // Outside click / Escape dismissal.
  useEffect(() => {
    const onPointerDown = (e: MouseEvent) => {
      const target = e.target as HTMLElement | null;
      if (!target) return;
      if (dialogRef.current?.contains(target)) return;
      if (target.closest?.("[data-ring-button='true']")) return;
      onClose(false);
    };
    const onKeyDown = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose(true);
      }
    };
    document.addEventListener("mousedown", onPointerDown, true);
    document.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("mousedown", onPointerDown, true);
      document.removeEventListener("keydown", onKeyDown, true);
    };
  }, [onClose]);

  const issues = useMemo(() => ring?.issues ?? [], [ring?.issues]);
  const effectiveExpandedId = useMemo(() => {
    if (confirmation) return null;
    if (expandedTaskId !== null) return expandedTaskId;
    const firstNeeds = issues.find((i) => i.state === "needs");
    return (firstNeeds ?? issues[0])?.taskId ?? null;
  }, [confirmation, expandedTaskId, issues]);

  const nextAgentId = useMemo(() => {
    const seen = new Set(visitedIds);
    seen.add(agentId);
    return nextTeammateNeedingYou(agentId, orderedAgentIds, rings, seen);
  }, [agentId, orderedAgentIds, rings, visitedIds]);

  const nextName = nextAgentId ? (rings.get(nextAgentId)?.name ?? null) : null;
  const remainingIssues = useMemo(
    () => (confirmation ? issues.filter((i) => i.taskId !== confirmation.taskId) : issues),
    [confirmation, issues],
  );
  const moreNeedsHere = remainingIssues.some((i) => i.state === "needs");

  if (!ring) return null;

  const viewportW = typeof window === "undefined" ? 1440 : window.innerWidth;
  const viewportH = typeof window === "undefined" ? 900 : window.innerHeight;
  const left = Math.max(EDGE_GAP, Math.min(anchorRect.right + 8, viewportW - POPOVER_WIDTH - EDGE_GAP));
  const top = Math.max(EDGE_GAP, Math.min(anchorRect.top - 14, viewportH - height - EDGE_GAP));

  const advance = () => {
    if (autoAdvanceRef.current !== null) {
      window.clearTimeout(autoAdvanceRef.current);
      autoAdvanceRef.current = null;
    }
    if (moreNeedsHere) {
      setConfirmation(null);
      setExpandedTaskId(null);
      return;
    }
    if (nextAgentId) {
      onSelectAgent(nextAgentId, true);
      return;
    }
    onClose(true);
  };

  const handleAnswer = async (issue: RingIssue, choice: string) => {
    if (Date.now() - openedAtRef.current < 250 || busyTaskId !== null) return;
    setBusyTaskId(issue.taskId);
    try {
      await decideIssue(store, issue, choice);
      const reply = issueConfirmationText(choice);
      setConfirmation({ taskId: issue.taskId, text: reply });
      setLiveMsg(`${ring.name}: ${reply}`);
      const prefersReduced = typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
      if (!prefersReduced) {
        autoAdvanceRef.current = window.setTimeout(() => {
          advance();
        }, 2000);
      }
    } catch (err) {
      pushToast({
        title: "Could not save answer",
        description: err instanceof Error ? err.message : "Request failed",
        tone: "danger",
      });
    } finally {
      setBusyTaskId(null);
    }
  };

  const handleDialogKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const node = dialogRef.current;
    if (!node) return;
    if (e.key === "Tab") {
      const focusable = Array.from(node.querySelectorAll<HTMLElement>("button:not([disabled]), [tabindex]:not([tabindex='-1'])"));
      if (focusable.length === 0) return;
      const idx = focusable.indexOf(document.activeElement as HTMLElement);
      e.preventDefault();
      const next = focusable[(idx + (e.shiftKey ? -1 : 1) + focusable.length) % focusable.length];
      next?.focus();
      return;
    }
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      const dir = e.key === "ArrowDown" ? 1 : -1;
      const items = Array.from(node.querySelectorAll<HTMLElement>("button:not([disabled])")).filter((b) => {
        const grp = b.closest("[data-ring-group='true']");
        if (!grp) return true;
        return grp.querySelector("button:not([disabled])") === b;
      });
      if (items.length === 0) return;
      const active = document.activeElement as HTMLElement | null;
      const idx = items.findIndex((b) => b === active || b.closest("[data-ring-group='true']")?.contains(active));
      const next = items[idx < 0 ? (dir > 0 ? 0 : items.length - 1) : Math.max(0, Math.min(items.length - 1, idx + dir))];
      if (next) {
        e.preventDefault();
        next.focus();
      }
      return;
    }
    if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
      const grp = (document.activeElement as HTMLElement | null)?.closest("[data-ring-group='true']");
      if (!grp) return;
      const buttons = Array.from(grp.querySelectorAll<HTMLElement>("button:not([disabled])"));
      const idx = buttons.indexOf(document.activeElement as HTMLElement);
      const next = buttons[idx + (e.key === "ArrowRight" ? 1 : -1)];
      if (next) {
        e.preventDefault();
        next.focus();
      }
    }
  };

  const content = (
    <div
      ref={dialogRef}
      role="dialog"
      aria-label={`${ring.name}'s issues`}
      data-testid="teammate-issues-popover"
      onKeyDown={handleDialogKeyDown}
      style={{ left, top, width: POPOVER_WIDTH, maxHeight: "calc(100vh - 24px)" }}
      className="eh-no-drag eh-ring-pop-enter eh-ring-pop-move fixed z-[65] flex flex-col overflow-hidden rounded-[18px] border border-[var(--eh-border-heavy)] bg-[var(--eh-surface-popover)] text-[var(--eh-text)] shadow-[var(--eh-shadow-lg)]"
    >
      <div className="flex shrink-0 items-center gap-[13px] px-[18px] py-3.5 pr-3">
        <div className="-my-0.5 -ml-1">
          <TeammateFaceRing role={ring.role} name={ring.name} ring={ring} size="md" interactive={false} />
        </div>
        <div className="min-w-0 flex-1">
          <h2 className="truncate text-chat leading-5 font-semibold tracking-[-0.01em] text-[var(--eh-text)]">{ring.name}</h2>
          <p className="truncate text-meta text-[var(--eh-text-muted)]">{ring.countsText}</p>
        </div>
        <button
          type="button"
          aria-label="Close"
          data-testid="teammate-issues-close"
          onClick={() => onClose(true)}
          className="grid h-7 w-7 shrink-0 place-items-center rounded-[8px] text-[var(--eh-text-faint)] transition-colors hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
        >
          <Icon name="x" className="h-4 w-4" aria-hidden="true" />
        </button>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto border-t border-[var(--eh-border-subtle)]">
        {confirmation && (
          <div data-testid="teammate-issues-confirmation" className="flex items-center gap-2.5 px-4 py-4 text-chat leading-[22px]">
            <span className="eh-ring-reply-hop shrink-0">
              <TeammateAvatar role={ring.role} state="happy" size={44} decorative />
            </span>
            <span className="line-clamp-2 min-w-0 flex-1 text-[var(--eh-text)]">{confirmation.text}</span>
          </div>
        )}
        {remainingIssues.length === 0 && !confirmation ? (
          <p className="px-4 py-4 text-body text-[var(--eh-text-muted)]">Nothing open right now.</p>
        ) : (
          remainingIssues.map((issue, idx) => {
            const open = !confirmation && effectiveExpandedId === issue.taskId;
            return (
              <div key={issue.taskId} className={cn((idx > 0 || Boolean(confirmation)) && "border-t border-[var(--eh-border-subtle)]")}>
                <button
                  type="button"
                  data-ring-issue-toggle="true"
                  data-testid={`ring-issue-toggle-${issue.taskId}`}
                  aria-expanded={open}
                  onClick={() => {
                    if (confirmation) {
                      if (autoAdvanceRef.current !== null) {
                        window.clearTimeout(autoAdvanceRef.current);
                        autoAdvanceRef.current = null;
                      }
                      setConfirmation(null);
                      setExpandedTaskId(issue.taskId);
                      return;
                    }
                    setExpandedTaskId(open ? 0 : issue.taskId);
                  }}
                  className="flex min-h-[44px] w-full items-center gap-2.5 px-4 py-2.5 text-left text-body transition-colors hover:bg-[var(--eh-nav-hover)] focus-visible:outline-2 focus-visible:outline-offset-[-3px] focus-visible:outline-[var(--eh-focus-ring)]"
                >
                  <IssueStatusGlyph state={issue.state} />
                  <span
                    className={cn(
                      "min-w-0 flex-1",
                      open
                        ? "line-clamp-2 text-chat leading-5 font-semibold [overflow-wrap:anywhere] [hyphens:auto]"
                        : "truncate font-medium",
                    )}
                  >
                    {issue.title}
                  </span>
                  <span className="shrink-0 text-meta whitespace-nowrap text-[var(--eh-text-muted)]">{RING_STATE_WORDS[issue.state]}</span>
                </button>
                {open && (
                  <div className="px-4 pb-3.5 pl-[42px] text-body text-[var(--eh-text-muted)]">
                    {issue.body && <p className="line-clamp-3 [overflow-wrap:anywhere] [hyphens:auto]">{issue.body}</p>}
                    {issue.state === "needs" && issue.options.length > 0 && (
                      <div data-ring-group="true" role="group" aria-label="Answer" className="mt-3 flex flex-wrap gap-2">
                        {issue.options.map((opt, optIdx) => {
                          const primary = opt.recommended || (optIdx === 0 && !issue.options.some((o) => o.recommended));
                          return (
                            <button
                              key={opt.choiceValue}
                              type="button"
                              data-ring-primary-option={primary ? "true" : undefined}
                              data-testid={`ring-issue-opt-${issue.taskId}-${optIdx}`}
                              disabled={busyTaskId !== null}
                              onClick={() => {
                                handleAnswer(issue, opt.choiceValue).catch(() => undefined);
                              }}
                              className={cn(
                                "inline-flex h-9 items-center gap-1.5 rounded-full px-4 text-tab font-semibold whitespace-nowrap transition-colors focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]",
                                primary
                                  ? "bg-[var(--eh-sun)] text-[var(--eh-sun-ink)] hover:bg-[var(--eh-sun-hover)]"
                                  : "border border-[var(--eh-border)] text-[var(--eh-text)] hover:border-[var(--eh-border-heavy)] hover:bg-[var(--eh-nav-hover)]",
                              )}
                            >
                              {opt.label}
                            </button>
                          );
                        })}
                      </div>
                    )}
                    <div className="mt-2 flex items-center justify-between gap-2 text-meta text-[var(--eh-text-faint)]">
                      <span className="truncate">{issue.channelName ? `${issue.key} · ${issue.channelName}` : issue.key}</span>
                      {onOpenThread && (
                        <button
                          type="button"
                          onClick={() => {
                            onClose(false);
                            onOpenThread(issue);
                          }}
                          className="shrink-0 font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)] hover:underline"
                        >
                          Open issue
                        </button>
                      )}
                    </div>
                  </div>
                )}
              </div>
            );
          })
        )}
      </div>

      <div
        data-ring-group="true"
        className="flex min-h-[47px] shrink-0 items-center justify-between border-t border-[var(--eh-border-subtle)] px-2.5 py-2"
      >
        {confirmation ? (
          moreNeedsHere ? (
            <>
              <span />
              <button
                type="button"
                data-testid="teammate-issues-next"
                onClick={advance}
                className="inline-flex h-[30px] items-center gap-1.5 rounded-full px-2.5 text-list font-medium text-[var(--eh-text-muted)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]"
              >
                Next
                <Icon name="arrow-right" className="h-3.5 w-3.5" aria-hidden="true" />
              </button>
            </>
          ) : nextName ? (
            <>
              <span />
              <button
                type="button"
                data-testid="teammate-issues-next"
                onClick={advance}
                className="inline-flex h-[30px] items-center gap-1.5 rounded-full px-2.5 text-list font-medium text-[var(--eh-text-muted)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]"
              >
                {`Next: ${nextName}`}
                <Icon name="arrow-right" className="h-3.5 w-3.5" aria-hidden="true" />
              </button>
            </>
          ) : (
            <>
              <span className="pl-2 text-list text-[var(--eh-text-muted)]">Nothing else needs you</span>
              <button
                type="button"
                data-testid="teammate-issues-next"
                onClick={advance}
                className="inline-flex h-[30px] items-center rounded-full px-2.5 text-list font-medium text-[var(--eh-text-muted)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]"
              >
                Done
              </button>
            </>
          )
        ) : (
          <>
            <button
              type="button"
              data-testid="teammate-issues-open-chat"
              onClick={() => {
                onClose(false);
                onOpenChat(ring.room);
              }}
              className="inline-flex h-[30px] items-center rounded-full px-2.5 text-list font-medium text-[var(--eh-text-muted)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]"
            >
              Open chat
            </button>
            {nextAgentId && nextName && (
              <button
                type="button"
                data-testid="teammate-issues-next"
                onClick={() => onSelectAgent(nextAgentId, true)}
                className="inline-flex h-[30px] items-center gap-1.5 rounded-full px-2.5 text-list font-medium text-[var(--eh-text-muted)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]"
              >
                {`Next: ${nextName}`}
                <Icon name="arrow-right" className="h-3.5 w-3.5" aria-hidden="true" />
              </button>
            )}
          </>
        )}
      </div>
      <div className="sr-only" aria-live="polite">
        {liveMsg}
      </div>
    </div>
  );

  return typeof document === "undefined" ? content : createPortal(content, document.body);
}
