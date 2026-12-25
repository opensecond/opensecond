import { Suspense, lazy, useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { isMissingRoute } from "@/api/client.ts";
import type {
  ChatFile,
  ChatMsg,
  CloudVmSnapshot,
  DelegationGroupBlock,
  DelegationGroupSummary,
  IncidentReportBlock,
  Issue,
  SessionStep,
  TaskPage,
  ThreadDetail,
} from "@/api/types.ts";
import type { DesktopRoute } from "@/app/routes.ts";
import {
  Button,
  CastTile,
  Checkbox,
  ContextMenu,
  DropdownMenu,
  Icon,
  IconButton,
  Markdown,
  Textarea,
  cn,
  useToast,
  type IconName,
} from "@/design-system/index.ts";
import { copyToClipboard } from "@/features/phase3Data.ts";
import {
  createInitialSessionState,
  followSessionLive,
  reduceSessionStream,
  type LiveSessionState,
} from "@/features/sessions/sessionStream.ts";
import { SunMoonToggle } from "@/features/shell/SunMoonToggle.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { roleForWho } from "./castWho.ts";
import "./sidebarW1.css";
import { openRoomSidebarThread, patchRoomPreviewEdits, useRoomPreviewEdits } from "./roomSidebarStore.ts";
import { canonicalThreadRef, sendToThread, tryThreadRoute } from "./sendToThread.ts";
import {
  planStepsToViews,
  threadDetailToTaskPage,
  type ChannelThreadItem,
  type ThreadDecisionView,
  type ThreadMessageView,
  type ThreadMilestoneView,
  type ThreadPlanStepView,
  type ThreadToolStepView,
} from "./threadModel.ts";
import { formatWaitingSince, hasOpenInlineDecision, isLegacyRecheckMessage } from "../decisionCards.ts";
import { buildOpsMenuDescriptor, formatOpsTime, getOpsReportReceiptBlock, hasIncidentReportBlock } from "../opsBlocks.ts";
import type { DesktopOpsOutboxEntry } from "../opsOutbox.ts";
import { collectThreadOutputs, fallbackCloudVmSnapshot, resolveDesktopLiveScreen } from "./threadPaneHelpers.ts";

const LazyOpsReportReceiptPill = lazy(() => import("../OpsReportReceiptPill.tsx").then((m) => ({ default: m.OpsReportReceiptPill })));

const LazyThreadOutputsPanel = lazy(() => import("./ThreadOutputsPanel.tsx").then((m) => ({ default: m.ThreadOutputsPanel })));
const LazyLiveScreenModal = lazy(() => import("@/features/cloudVm/LiveScreenModal.tsx").then((m) => ({ default: m.LiveScreenModal })));
const LazyMessageBlocks = lazy(() => import("../MessageBlocks.tsx").then((m) => ({ default: m.MessageBlocks })));
const LazyDelegationGroupCard = lazy(() => import("../DelegationGroupCard.tsx").then((m) => ({ default: m.DelegationGroupCard })));
const LazyAssignThreadPopover = lazy(() => import("./AssignThreadPopover.tsx").then((m) => ({ default: m.AssignThreadPopover })));
const LazyReportToOpsDialog = lazy(() => import("../ReportToOpsDialog.tsx").then((m) => ({ default: m.ReportToOpsDialog })));

const PANEL_CARD_CLS =
  "flex flex-col gap-3 rounded-[var(--eh-radius-card)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/40 p-4";
const FAINT_ICON_CLS = "h-4 w-4 shrink-0 text-[var(--eh-text-faint)]";
const FAINT_ICON_SM_CLS = "h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]";
const STEP_ROW_CLS = "flex h-[31px] items-center gap-2.5 text-body";
const PLAN_FOLD_ROW_CLS = cn(STEP_ROW_CLS, "text-left text-[var(--eh-text-faint)] transition-colors hover:text-[var(--eh-text-muted)]");
const HEADER_STATUS_CLS = "inline-flex shrink-0 items-center gap-[7px] text-list text-[var(--eh-text-faint)]";
const CAP_MUTED_CLS = "text-caption font-semibold text-[var(--eh-text-muted)]";
const GREEN_DOT_CLS = "h-[7px] w-[7px] rounded-full bg-[var(--eh-success)]";
const smIcon = (name: IconName) => <Icon name={name} className="h-3.5 w-3.5" aria-hidden="true" />;

export interface ThreadPaneProps {
  roomId: number;
  parentRoomName: string;
  thread: ChannelThreadItem;
  expanded: boolean;
  onToggleExpand: () => void;
  onBack: () => void;
  onCloseSidebar: () => void;
  onOpenExternal: (url: string) => void;
  onRefreshThreads?: () => void;
  linuxControls?: ReactNode;
  /**
   * `w1`: the thread is its own pane beside the list (W1.2), with a close button, the look switch and no menu;
   * `panel` (default): it fills the sidebar with Back and a menu.
   */
  layout?: "panel" | "w1";
  /** Optional test ID override for the close/back button (e.g. `task-split-close` in `TaskSplitPane`). */
  closeTestId?: string;
  /** Optional test ID override for the header title (e.g. `task-split-title` in `TaskSplitPane`). */
  titleTestId?: string;
}

/** A teammate's tile beside its turn: its character of the cast (the Lead for the main assistant). */
function TurnAvatar({ name, isLead, size = 34 }: { name: string; isLead?: boolean; size?: number }) {
  return <CastTile role={roleForWho(isLead ? "lead" : name)} size={size} radius={Math.round(size * 0.29)} />;
}

/** The plan's thin progress bar, in ink. */
function PlanBar({ pct, widthPx }: { pct: number; widthPx: number }) {
  return (
    <span className="block h-[3px] shrink-0 overflow-hidden rounded-full bg-[var(--eh-border)]" style={{ width: widthPx }}>
      <span className="block h-full rounded-full bg-[var(--eh-text)] transition-[width] duration-300" style={{ width: `${pct}%` }} />
    </span>
  );
}

/** The plan inside a thread. Its folds start fresh per thread: key it by thread id, since resetting them in an effect undoes an early click. */
function InlinePlanBlock({
  steps,
  isWorking,
  forceOpen,
  summaryNote,
  durationLabel,
  onOpenExternal,
}: {
  steps: readonly ThreadPlanStepView[];
  isWorking: boolean;
  forceOpen?: boolean;
  summaryNote?: string | null;
  durationLabel?: string | null;
  onOpenExternal: (url: string) => void;
}) {
  const [planOpen, setPlanOpen] = useState(isWorking || Boolean(forceOpen));
  const [showEarlierDone, setShowEarlierDone] = useState(false);
  const [showUpcoming, setShowUpcoming] = useState(false);

  useEffect(() => {
    if (forceOpen) setPlanOpen(true);
  }, [forceOpen]);

  if (steps.length === 0) return null;

  const doneSteps = steps.filter((s) => s.state === "done" || s.state === "skipped");
  const activeStep = steps.find((s) => s.state === "doing") ?? null;
  const upcomingSteps = steps.filter((s) => s.state === "todo" || s.state === "blocked");
  const doneCount = doneSteps.length;
  const displayedStepCount = doneCount;
  const totalCount = steps.length;
  const progressPct = totalCount > 0 ? Math.min(100, Math.round((doneCount / totalCount) * 100)) : 0;

  if (!planOpen) {
    return (
      <button
        type="button"
        data-testid="inline-plan-collapsed"
        aria-expanded={false}
        onClick={() => setPlanOpen(true)}
        className="flex w-full items-center justify-between gap-2 py-1 text-left text-body text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]"
      >
        <span className="flex min-w-0 items-center gap-2">
          <Icon name="chevron-right" className={FAINT_ICON_SM_CLS} aria-hidden="true" />
          <span>
            Plan ·{" "}
            <span className="font-semibold tabular-nums text-[var(--eh-text)]">
              {displayedStepCount} of {totalCount} steps
            </span>
          </span>
          {summaryNote && (
            <>
              <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
                ·
              </span>
              <span className="truncate">{summaryNote}</span>
            </>
          )}
        </span>
        {durationLabel && <span className="shrink-0 text-meta tabular-nums text-[var(--eh-text-faint)]">{durationLabel}</span>}
      </button>
    );
  }

  const foldEarlier = doneSteps.length > 3 && totalCount > 5 && !showEarlierDone;
  const hiddenDoneCount = foldEarlier ? doneSteps.length - 3 : 0;
  const visibleDoneSteps = foldEarlier ? doneSteps.slice(-3) : doneSteps;
  const foldUpcoming = upcomingSteps.length > 0 && totalCount > 5 && !showUpcoming;

  return (
    <div data-testid="inline-plan-expanded" aria-expanded={true} className="flex flex-col">
      <button
        type="button"
        data-testid="inline-plan-toggle"
        aria-expanded={true}
        onClick={() => setPlanOpen(false)}
        className="flex w-full items-center gap-[9px] text-left text-body text-[var(--eh-text-muted)]"
      >
        <Icon name="chevron-down" className={FAINT_ICON_SM_CLS} aria-hidden="true" />
        <span>
          Plan ·{" "}
          <span className="font-semibold tabular-nums text-[var(--eh-text)]">
            {displayedStepCount} of {totalCount} steps
          </span>
        </span>
        <span className="ml-1.5">
          <PlanBar pct={Math.max(progressPct, displayedStepCount > 0 ? 4 : 0)} widthPx={110} />
        </span>
      </button>

      <div className="mt-2 ml-[7px] grid border-l border-[var(--eh-border)] pl-[17px]">
        {hiddenDoneCount > 0 && (
          <button
            type="button"
            data-testid="inline-plan-earlier-toggle"
            onClick={() => setShowEarlierDone(true)}
            className={PLAN_FOLD_ROW_CLS}
          >
            <Icon name="chevron-right" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            <span>
              {hiddenDoneCount} earlier {hiddenDoneCount === 1 ? "step" : "steps"} done
            </span>
          </button>
        )}

        {visibleDoneSteps.map((step) => (
          <div key={step.id} className={cn(STEP_ROW_CLS, "text-[var(--eh-text-muted)]")}>
            <Icon name="check" className="h-4 w-4 shrink-0 text-[var(--eh-success)]" aria-hidden="true" />
            <span className="truncate">{step.title}</span>
            {step.linkLabel && step.linkUrl && (
              <button
                type="button"
                onClick={() => onOpenExternal(step.linkUrl!)}
                className="ml-auto shrink-0 text-list text-[var(--eh-text-faint)] underline decoration-[var(--eh-border-heavy)] underline-offset-[3px] transition-colors hover:text-[var(--eh-text)]"
              >
                {step.linkLabel}
              </button>
            )}
          </div>
        ))}

        {activeStep && (
          <div className={cn(STEP_ROW_CLS, "font-medium text-[var(--eh-text)]")}>
            <svg viewBox="0 0 18 18" fill="none" aria-hidden="true" className="h-4 w-4 shrink-0 text-[var(--eh-text)]">
              <circle cx="9" cy="9" r="7" stroke="currentColor" strokeOpacity="0.18" strokeWidth="2" />
              <path
                d="M9 2a7 7 0 1 1-6.6 4.7"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinecap="round"
                className="origin-center animate-[spin_2.4s_linear_infinite] motion-reduce:animate-none"
              />
            </svg>
            <span className="truncate">{activeStep.title}</span>
          </div>
        )}

        {foldUpcoming && (
          <button
            type="button"
            data-testid="inline-plan-upcoming-toggle"
            onClick={() => setShowUpcoming(true)}
            className={PLAN_FOLD_ROW_CLS}
          >
            <Icon name="chevron-right" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            <span>
              {upcomingSteps.length} upcoming {upcomingSteps.length === 1 ? "step" : "steps"}
            </span>
          </button>
        )}

        {!foldUpcoming &&
          upcomingSteps.map((step) => (
            <div key={step.id} className={cn(STEP_ROW_CLS, "text-[var(--eh-text-faint)]")}>
              <Icon
                name={step.state === "blocked" ? "alert-circle" : "circle"}
                className={cn("h-4 w-4 shrink-0", step.state === "blocked" && "text-[var(--eh-warn)]")}
                aria-hidden="true"
              />
              <span className="truncate">{step.title}</span>
            </div>
          ))}
      </div>
    </div>
  );
}

/** "Edited invoices.ts" with the file in code, or a command in code with what it found. */
function ToolStepLabel({ step }: { step: ThreadToolStepView }) {
  const code = "font-mono text-meta tracking-[-0.02em] text-[var(--eh-text)]";
  if (step.kind === "edit") {
    const file = step.label.replace(/^Edited\s+/i, "");
    return (
      <span className="truncate">
        Edited <code className={code}>{file}</code>
      </span>
    );
  }
  if (step.kind === "command") {
    return (
      <span className="truncate">
        <code className={code}>{step.label}</code>
        {step.detail && <> · {step.detail}</>}
      </span>
    );
  }
  return <span className="truncate">{step.label}</span>;
}

function ToolStepRow({ step }: { step: ThreadToolStepView }) {
  const icon = step.kind === "edit" ? "edit" : step.kind === "command" ? "terminal" : step.kind === "running" ? "loader" : "chevron-right";
  const diff =
    (typeof step.added === "number" && step.added > 0) || (typeof step.removed === "number" && step.removed > 0)
      ? `+${step.added ?? 0} \u2212${step.removed ?? 0}`
      : null;
  return (
    <div className="flex h-[31px] items-center gap-2.5 text-tab text-[var(--eh-text-muted)]">
      <Icon
        name={icon}
        className={cn(FAINT_ICON_CLS, step.kind === "running" && "animate-spin motion-reduce:animate-none")}
        aria-hidden="true"
      />
      <ToolStepLabel step={step} />
      <span className="ml-auto flex shrink-0 items-center gap-2 text-meta tabular-nums text-[var(--eh-text-faint)]">
        {diff && <span>{diff}</span>}
        {step.passed && <Icon name="check" className="h-3 w-3 text-[var(--eh-success)]" aria-hidden="true" />}
        {step.durationLabel && <span>{step.durationLabel}</span>}
      </span>
    </div>
  );
}

function MilestoneRow({ milestone }: { milestone: ThreadMilestoneView }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="flex flex-col">
      <button
        type="button"
        data-testid={`thread-milestone-${milestone.id}`}
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className="flex h-[31px] w-full items-center gap-2.5 text-left text-tab text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]"
      >
        <Icon name={open ? "chevron-down" : "chevron-right"} className={FAINT_ICON_CLS} aria-hidden="true" />
        <span className="truncate">{milestone.title}</span>
        {milestone.durationLabel && (
          <span className="ml-auto shrink-0 text-meta tabular-nums text-[var(--eh-text-faint)]">{milestone.durationLabel}</span>
        )}
      </button>
      {open && (
        <div className="ml-[26px] flex flex-col">
          {milestone.steps.map((s) => (
            <ToolStepRow key={s.id} step={s} />
          ))}
        </div>
      )}
    </div>
  );
}

/** Your message in a thread: a warm bubble on the right. */
function UserBubble({
  message,
  text,
  canReport,
  localOpsReport,
  serverUnreachable,
  onReport,
  onRetryOpsReport,
  onReportAgainFromCard,
  roomId,
  onNavigate,
  onOpenLink,
}: {
  message?: ThreadMessageView;
  text: string;
  canReport?: boolean;
  localOpsReport?: DesktopOpsOutboxEntry | null;
  serverUnreachable?: boolean;
  onReport?: (msg: ThreadMessageView, opts?: { localEntry?: DesktopOpsOutboxEntry | null; previousReportId?: number | null }) => void;
  onRetryOpsReport?: (messageId: number) => void;
  onReportAgainFromCard?: (block: IncidentReportBlock) => void;
  roomId?: number;
  onNavigate?: (route: DesktopRoute) => void;
  onOpenLink: (url: string) => void;
}) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const receipt = getOpsReportReceiptBlock(message?.blocks);
  const isIncident = hasIncidentReportBlock(message?.blocks);
  const reportable = Boolean(canReport && onReport && message?.messageId && message.messageId > 0 && !isIncident);
  const opsDesc = reportable ? buildOpsMenuDescriptor(receipt, localOpsReport) : null;
  const opsMenuItems =
    opsDesc && message
      ? [
          {
            id: "report-ops",
            label: opsDesc.label,
            subtitle: opsDesc.subtitle,
            disabled: opsDesc.disabled,
            icon: <Icon name="bug" className="h-3.5 w-3.5" />,
            onSelect: () => {
              if ((opsDesc.kind === "open" || opsDesc.kind === "investigating") && receipt) {
                store
                  .getState()
                  .jumpToMessage(receipt.targetRoomId, receipt.reportMessageId)
                  .then((found) => {
                    if (!found) pushToast({ title: "The message was deleted", tone: "info" });
                  })
                  .catch(() => undefined);
              } else if (opsDesc.kind === "report_again" && receipt) {
                onReport?.(message, { previousReportId: receipt.reportId });
              } else {
                onReport?.(message, { localEntry: localOpsReport });
              }
            },
          },
        ]
      : null;
  const bubbleBody = (
    <div className="group flex flex-col items-end gap-1">
      {isIncident && message?.blocks?.length && roomId != null && onNavigate ? (
        <div className="w-full max-w-[460px]">
          <Suspense fallback={null}>
            <LazyMessageBlocks
              blocks={message.blocks}
              roomId={roomId}
              messageId={message.messageId}
              messageText={text}
              onReportAgain={onReportAgainFromCard}
              onNavigate={onNavigate}
              onOpenExternal={onOpenLink}
            />
          </Suspense>
        </div>
      ) : (
        <div className="max-w-[420px] rounded-[18px] bg-[var(--eh-bubble-mine)] px-4 py-[11px] text-chat leading-[1.5] text-[var(--eh-text)]">
          <Markdown source={text} onOpenLink={onOpenLink} />
        </div>
      )}
      {(localOpsReport || receipt) && (
        <Suspense fallback={null}>
          <LazyOpsReportReceiptPill
            receipt={receipt}
            localEntry={localOpsReport}
            serverUnreachable={serverUnreachable}
            align="end"
            onOpenReview={() => message && onReport?.(message, { localEntry: localOpsReport })}
            onRetryLocal={() => message?.messageId && onRetryOpsReport?.(message.messageId)}
          />
        </Suspense>
      )}
      {opsMenuItems && message && (
        <div className="flex h-6 items-center opacity-0 transition-opacity duration-150 group-hover:opacity-100 focus-within:opacity-100">
          <DropdownMenu
            align="end"
            aria-label="Message actions"
            items={opsMenuItems}
            trigger={({ toggle, "aria-expanded": expanded, "aria-haspopup": haspopup }) => (
              <IconButton
                size="sm"
                variant="ghost"
                data-testid={`thread-more-btn-${message.messageId}`}
                aria-label="More actions"
                tooltip="More"
                aria-expanded={expanded}
                aria-haspopup={haspopup}
                icon={<Icon name="more-horizontal" className="h-3.5 w-3.5" />}
                onClick={toggle}
              />
            )}
          />
        </div>
      )}
    </div>
  );
  if (!opsMenuItems) return bubbleBody;
  return (
    <ContextMenu items={() => opsMenuItems} aria-label="Message actions">
      {bubbleBody}
    </ContextMenu>
  );
}

/** A teammate's turn: its tile, its name with where and when, its words, then anything it carries (a plan, its steps). */
function ThreadTurn({
  message,
  teammate,
  action,
  roomId,
  canReport,
  localOpsReport,
  serverUnreachable,
  onReport,
  onRetryOpsReport,
  onReportAgainFromCard,
  onNavigate,
  onOpenLink,
  onDecisionAnswered,
  children,
}: {
  message: ThreadMessageView;
  teammate?: string | null;
  action?: ReactNode;
  roomId?: number;
  canReport?: boolean;
  localOpsReport?: DesktopOpsOutboxEntry | null;
  serverUnreachable?: boolean;
  onReport?: (msg: ThreadMessageView, opts?: { localEntry?: DesktopOpsOutboxEntry | null; previousReportId?: number | null }) => void;
  onRetryOpsReport?: (messageId: number) => void;
  onReportAgainFromCard?: (block: IncidentReportBlock) => void;
  onNavigate?: (route: DesktopRoute) => void;
  onOpenLink: (url: string) => void;
  onDecisionAnswered?: () => void;
  children?: ReactNode;
}) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const meta = [message.role, message.place, message.time].filter((part) => Boolean(part && part.trim())).join(" · ");
  const receipt = getOpsReportReceiptBlock(message.blocks);
  const isIncident = hasIncidentReportBlock(message.blocks);
  const reportable = Boolean(canReport && onReport && message.messageId && message.messageId > 0 && !isIncident);
  const opsDesc = reportable ? buildOpsMenuDescriptor(receipt, localOpsReport) : null;
  const opsMenuItems = opsDesc
    ? [
        {
          id: "report-ops",
          label: opsDesc.label,
          subtitle: opsDesc.subtitle,
          disabled: opsDesc.disabled,
          icon: <Icon name="bug" className="h-3.5 w-3.5" />,
          onSelect: () => {
            if ((opsDesc.kind === "open" || opsDesc.kind === "investigating") && receipt) {
              store
                .getState()
                .jumpToMessage(receipt.targetRoomId, receipt.reportMessageId)
                .then((found) => {
                  if (!found) pushToast({ title: "The message was deleted", tone: "info" });
                })
                .catch(() => undefined);
            } else if (opsDesc.kind === "report_again" && receipt) {
              onReport?.(message, { previousReportId: receipt.reportId });
            } else {
              onReport?.(message, { localEntry: localOpsReport });
            }
          },
        },
      ]
    : null;
  const turnBody = (
    <div className="group flex gap-[13px]" data-author-agent-id={message.authorAgentId ?? undefined}>
      <TurnAvatar name={teammate ?? message.authorAgentId ?? message.author} isLead={message.role === "Lead"} />
      <div className="min-w-0 flex-1">
        <div className="flex items-start gap-2">
          <div className="flex min-w-0 items-baseline gap-2 text-row leading-[1.4] font-semibold tracking-[-0.01em] text-[var(--eh-text)]">
            <span className="truncate">{message.author}</span>
            {meta && <span className="truncate text-list font-normal tracking-normal text-[var(--eh-text-faint)]">{meta}</span>}
          </div>
          {action && <div className="ml-auto shrink-0 self-center">{action}</div>}
        </div>
        {message.text && (
          <div className="mt-0.5 text-chat leading-[1.55] text-[var(--eh-text)]">
            <Markdown source={message.text} onOpenLink={onOpenLink} />
          </div>
        )}
        {message.refs && message.refs.length > 0 && (
          <div className="mt-2.5 flex flex-wrap items-center gap-x-2 gap-y-1 text-list text-[var(--eh-text-faint)]">
            {message.refs.map((ref, idx) => (
              <span key={`${ref.label}-${idx}`} className="inline-flex items-center gap-1.5">
                {idx > 0 && <span aria-hidden="true">·</span>}
                {ref.url ? (
                  <button
                    type="button"
                    onClick={() => onOpenLink(ref.url!)}
                    className="inline-flex items-center gap-1 transition-colors hover:text-[var(--eh-text)]"
                  >
                    {ref.kind === "pr" && <Icon name="git-branch" className="h-3 w-3" aria-hidden="true" />}
                    <span>{ref.label}</span>
                    {ref.external && <span aria-hidden="true">↗</span>}
                  </button>
                ) : (
                  <span>{ref.label}</span>
                )}
              </span>
            ))}
          </div>
        )}
        {message.blocks && message.blocks.length > 0 && roomId != null && onNavigate && (
          <div className="mt-2">
            <Suspense fallback={null}>
              <LazyMessageBlocks
                blocks={message.blocks}
                roomId={roomId}
                messageId={message.messageId}
                messageText={message.text}
                onDecisionAnswered={onDecisionAnswered}
                onReportAgain={onReportAgainFromCard}
                onNavigate={onNavigate}
                onOpenExternal={onOpenLink}
              />
            </Suspense>
          </div>
        )}
        {(localOpsReport || receipt) && (
          <Suspense fallback={null}>
            <LazyOpsReportReceiptPill
              receipt={receipt}
              localEntry={localOpsReport}
              serverUnreachable={serverUnreachable}
              align="start"
              onOpenReview={() => onReport?.(message, { localEntry: localOpsReport })}
              onRetryLocal={() => message.messageId && onRetryOpsReport?.(message.messageId)}
            />
          </Suspense>
        )}
        {opsMenuItems && (
          <div className="mt-0.5 flex h-6 items-center opacity-0 transition-opacity duration-150 group-hover:opacity-100 focus-within:opacity-100">
            <DropdownMenu
              align="start"
              aria-label="Message actions"
              items={opsMenuItems}
              trigger={({ toggle, "aria-expanded": expanded, "aria-haspopup": haspopup }) => (
                <IconButton
                  size="sm"
                  variant="ghost"
                  data-testid={`thread-more-btn-${message.messageId}`}
                  aria-label="More actions"
                  tooltip="More"
                  aria-expanded={expanded}
                  aria-haspopup={haspopup}
                  icon={<Icon name="more-horizontal" className="h-3.5 w-3.5" />}
                  onClick={toggle}
                />
              )}
            />
          </div>
        )}
        {children}
      </div>
    </div>
  );
  if (!opsMenuItems) return turnBody;
  return (
    <ContextMenu items={() => opsMenuItems} aria-label="Message actions">
      {turnBody}
    </ContextMenu>
  );
}

function sessionStepsToTools(steps: readonly SessionStep[]): ThreadToolStepView[] {
  const out: ThreadToolStepView[] = [];
  for (const s of steps.slice(-12)) {
    const label = s.summary?.trim() || s.text?.trim() || s.doing?.trim() || s.name?.trim() || s.kind;
    if (!label) continue;
    const isCmd = s.kind === "tool" && /bash|cmd|test|run|shell/i.test(s.name ?? label);
    out.push({
      id: `ss-${s.seq}`,
      kind: isCmd ? "command" : s.kind === "tool" ? "edit" : "info",
      label: label.slice(0, 90),
    });
  }
  return out;
}

function ThreadDetailsPanel({
  roomId,
  thread,
  fetchedTask,
  issue,
  onTaskUpdated,
}: {
  roomId: number;
  thread: ChannelThreadItem;
  fetchedTask: TaskPage | null;
  issue: Issue | undefined;
  onTaskUpdated?: () => void;
}) {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const { pushToast } = useToast();

  const body = fetchedTask?.body ?? issue?.body ?? "";
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(body);
  const [saving, setSaving] = useState(false);

  const taskId = thread.taskId ?? fetchedTask?.id ?? issue?.id ?? null;
  const project = state?.ui?.hideProjects ? undefined : state?.projects?.find((p) => p.id === (fetchedTask?.pid ?? issue?.pid));
  const goal = state?.ui?.hideGoals ? undefined : state?.goals?.find((g) => g.id === (fetchedTask?.goal ?? issue?.goal));
  const deadline = fetchedTask?.due ?? issue?.due ?? fetchedTask?.deadline ?? issue?.deadline;
  const size = fetchedTask?.size ?? issue?.size;
  const model = fetchedTask?.model ?? issue?.model;
  const device = thread.workerPlace ?? fetchedTask?.live?.run?.place ?? issue?.live?.run?.place;
  const metaRows: Array<[string, string | null | undefined, boolean?]> = [
    ["Goal", goal?.title],
    ["Project", project?.name],
    ["Deadline", deadline],
    ["Size", size],
    ["Model", model, true],
    ["Device", device],
  ];
  const subtasks = (fetchedTask?.subtasks ?? []).filter((s) => s.status !== "canceled");

  const saveBrief = async () => {
    if (taskId == null || saving) return;
    setSaving(true);
    try {
      const client = connectionMode === "preview" ? null : store.getState().getClient();
      if (client) {
        const ref = canonicalThreadRef({ threadRoomId: thread.roomId, taskId, sessionId: thread.sessionId });
        const body = draft.trim();
        await tryThreadRoute(ref, client.updateThreadWork && ((r) => client.updateThreadWork(r, { brief: body })), () =>
          client.applySettings({ taskSet: { id: taskId, body } }),
        );
      }
      setEditing(false);
      onTaskUpdated?.();
      pushToast({ title: "Brief updated", tone: "success" });
    } catch (err) {
      pushToast({ title: "Could not save brief", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setSaving(false);
    }
  };

  return (
    <div data-testid="thread-details-panel" className={PANEL_CARD_CLS}>
      <div className="flex flex-col gap-2">
        <div className="flex items-center justify-between gap-2">
          <span className={CAP_MUTED_CLS}>Brief</span>
          {taskId != null && !editing && (
            <Button
              size="sm"
              variant="ghost"
              onClick={() => {
                setDraft(body);
                setEditing(true);
              }}
            >
              Edit
            </Button>
          )}
        </div>
        {editing ? (
          <div className="flex flex-col gap-2">
            <Textarea
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              rows={4}
              aria-label="Thread brief"
              placeholder="What done looks like…"
            />
            <div className="flex justify-end gap-1.5">
              <Button size="sm" variant="ghost" onClick={() => setEditing(false)}>
                Cancel
              </Button>
              <Button
                size="sm"
                loading={saving}
                onClick={() => {
                  saveBrief().catch(() => undefined);
                }}
              >
                Save
              </Button>
            </div>
          </div>
        ) : (
          <p className="whitespace-pre-wrap text-caption leading-relaxed text-[var(--eh-text)]">{body.trim() || "No brief yet."}</p>
        )}
      </div>

      <dl className="flex flex-col gap-1.5 border-t border-[var(--eh-border-subtle)] pt-3 text-caption">
        {metaRows.map(
          ([label, value, mono]) =>
            value && (
              <div key={label} className="flex items-baseline gap-3">
                <dt className="w-20 shrink-0 text-[var(--eh-text-faint)]">{label}</dt>
                <dd className={cn("min-w-0 truncate text-[var(--eh-text)]", mono && "font-mono")}>{value}</dd>
              </div>
            ),
        )}
        <div className="flex items-baseline gap-3">
          <dt className="w-20 shrink-0 text-[var(--eh-text-faint)]">Run</dt>
          <dd>
            <button
              type="button"
              className="text-left font-medium text-[var(--eh-text)] underline decoration-[var(--eh-border-heavy)] underline-offset-2 hover:opacity-80"
              onClick={() =>
                store.getState().openTaskLauncher({
                  mode: "run",
                  ...(taskId != null ? { taskId } : {}),
                  title: fetchedTask?.title ?? thread.title,
                })
              }
            >
              Run on device…
            </button>
          </dd>
        </div>
      </dl>

      {subtasks.length > 0 && (
        <div className="flex flex-col gap-1.5 border-t border-[var(--eh-border-subtle)] pt-3">
          <div className={CAP_MUTED_CLS}>Sub-threads ({subtasks.length})</div>
          {subtasks.map((sub) => (
            <button
              key={sub.id}
              type="button"
              onClick={() => openRoomSidebarThread(roomId, `task:${sub.id}`)}
              className="flex items-center gap-2 rounded-[var(--eh-radius-md)] px-2 py-1.5 text-left text-caption text-[var(--eh-text)] transition-colors hover:bg-[var(--eh-hover)]"
            >
              <Icon name="git-branch" className={FAINT_ICON_SM_CLS} aria-hidden="true" />
              <span className="min-w-0 flex-1 truncate">{sub.title}</span>
              {sub.plan && (
                <span className="shrink-0 tabular-nums text-[var(--eh-text-faint)]">
                  {sub.plan.done}/{sub.plan.total}
                </span>
              )}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

/**
 * Unified Desktop Thread Second-Screen: combines plan checklist, outputs/artifacts, details,
 * decision/approval actions, live screen triggers, and live SSE streaming into one split-pane view
 * with 1-click full-width expand.
 */
export function ThreadPane({
  roomId,
  parentRoomName,
  thread,
  expanded,
  onToggleExpand,
  onBack,
  onCloseSidebar,
  onOpenExternal,
  onRefreshThreads,
  linuxControls,
  layout = "panel",
  closeTestId = "thread-back-btn",
  titleTestId,
}: ThreadPaneProps) {
  const w1 = layout === "w1";
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const spaces = useWorkspace((s) => s.spaces);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const activeUrl = useWorkspace((s) => s.activeUrl);
  const accessToken = useWorkspace((s) => s.session?.accessToken ?? null);
  const approvals = useWorkspace((s) => s.state?.approvals);
  const opsOutboxByMessage = useWorkspace((s) => s.opsOutboxByMessage);
  const { pushToast } = useToast();
  const edits = useRoomPreviewEdits(roomId);

  const [fetchedTask, setFetchedTask] = useState<TaskPage | null>(null);
  const [fetchedDetail, setFetchedDetail] = useState<ThreadDetail | null>(null);
  const [fetchedMsgs, setFetchedMsgs] = useState<ChatMsg[] | null>(null);
  const [delegationGroups, setDelegationGroups] = useState<DelegationGroupSummary[]>([]);
  const [assignOpen, setAssignOpen] = useState(false);
  const [liveSession, setLiveSession] = useState<LiveSessionState>(() => createInitialSessionState(null, []));
  const [sseConnected, setSseConnected] = useState(false);
  const [activeSubPanel, setActiveSubPanel] = useState<"none" | "outputs" | "details">("none");
  const [planFocusTick, setPlanFocusTick] = useState(0);
  const [liveScreenVm, setLiveScreenVm] = useState<CloudVmSnapshot | null>(null);
  const [liveScreenOpen, setLiveScreenOpen] = useState(false);
  const [reportingState, setReportingState] = useState<{
    message: ChatMsg;
    localEntry?: DesktopOpsOutboxEntry | null;
    previousReportId?: number | null;
  } | null>(null);
  const [draft, setDraft] = useState("");
  const [pendingFiles, setPendingFiles] = useState<ChatFile[]>([]);
  const [sending, setSending] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [deciding, setDeciding] = useState(false);
  const [postSummary, setPostSummary] = useState(true);
  const [postingResolution, setPostingResolution] = useState(false);
  const [taskReloadTick, setTaskReloadTick] = useState(0);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const planRef = useRef<HTMLDivElement | null>(null);

  const threadIssue = useMemo(
    () => (thread.taskId != null ? state?.issues?.find((i) => i.id === thread.taskId) : undefined),
    [state?.issues, thread.taskId],
  );
  const threadRoomId = fetchedTask?.threadRoom ?? thread.roomId ?? threadIssue?.threadRoom ?? null;
  const activeSessionId = thread.sessionId ?? fetchedTask?.live?.run?.session ?? threadIssue?.live?.run?.session ?? null;

  useEffect(() => {
    setDraft("");
    setPendingFiles([]);
    setPostSummary(true);
    setFetchedTask(null);
    setFetchedDetail(null);
    setFetchedMsgs(null);
    setDelegationGroups([]);
    setAssignOpen(false);
    setLiveSession(createInitialSessionState(null, []));
    setSseConnected(false);
    setActiveSubPanel("none");
    setLiveScreenOpen(false);
  }, [thread.id]);

  // Hydrate canonical ThreadDetail (falling back to getTask + history on older servers).
  useEffect(() => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") return undefined;
    let cancelled = false;
    const loadLegacy = () => {
      if (thread.taskId != null) {
        client
          .getTask(thread.taskId)
          .then((page) => {
            if (!cancelled) setFetchedTask(page);
          })
          .catch(() => undefined);
      }
      const targetRoom = thread.roomId;
      if (targetRoom != null && targetRoom !== roomId) {
        client
          .history(targetRoom, { before: 0 })
          .then((page) => {
            if (!cancelled && Array.isArray(page.chat)) setFetchedMsgs(page.chat);
          })
          .catch(() => undefined);
      }
    };
    const ref = canonicalThreadRef({ threadRoomId: thread.roomId, taskId: thread.taskId, sessionId: thread.sessionId });
    tryThreadRoute(
      ref,
      client.getThread &&
        ((r) =>
          client.getThread(r).then((detail) => {
            if (cancelled) return;
            setFetchedDetail(detail);
            const page = threadDetailToTaskPage(detail);
            if (page) setFetchedTask(page);
            if (Array.isArray(detail.messages)) setFetchedMsgs(detail.messages);
          })),
      () => {
        loadLegacy();
        return Promise.resolve();
      },
    ).catch(() => undefined);
    if (ref && typeof client.listThreadDelegations === "function") {
      client
        .listThreadDelegations(ref)
        .then((res) => {
          if (!cancelled && Array.isArray(res?.groups)) setDelegationGroups(res.groups);
        })
        .catch((err) => {
          if (!isMissingRoute(err) && !cancelled) setDelegationGroups([]);
        });
    }
    return () => {
      cancelled = true;
    };
  }, [connectionMode, roomId, store, taskReloadTick, thread.roomId, thread.sessionId, thread.taskId]);

  // Hydrate runner session transcript and subscribe to live SSE stream directly inside ThreadPane.
  useEffect(() => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview" || !activeSessionId) return undefined;
    const ctrl = new AbortController();
    client
      .sessionTranscript(activeSessionId, { after: 0, limit: 40 })
      .then((tr) => {
        if (ctrl.signal.aborted) return;
        const events = Array.isArray(tr.events) ? tr.events : [];
        setLiveSession(createInitialSessionState(tr.session ?? null, events));
        if (!activeUrl) return;
        const maxSeq = events.reduce((max, e) => Math.max(max, e.seq), 0);
        followSessionLive({
          baseUrl: activeUrl,
          accessToken,
          sessionId: activeSessionId,
          after: maxSeq,
          signal: ctrl.signal,
          onConnection: setSseConnected,
          onEvent: (evt) => {
            setLiveSession((prev) => reduceSessionStream(prev, evt));
          },
        }).catch(() => undefined);
      })
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [accessToken, activeSessionId, activeUrl, connectionMode, store]);

  const effectivePlanSteps = useMemo<ThreadPlanStepView[]>(() => {
    if (thread.kind === "discussion") return [];
    if (fetchedTask?.fullPlan?.steps?.length) return planStepsToViews(fetchedTask.fullPlan.steps);
    return thread.planSteps ?? [];
  }, [fetchedTask, thread.kind, thread.planSteps]);

  const planDone = useMemo(
    () =>
      effectivePlanSteps.length > 0
        ? effectivePlanSteps.filter((s) => s.state === "done" || s.state === "skipped").length
        : (fetchedTask?.plan?.done ?? thread.planDone ?? 0),
    [effectivePlanSteps, fetchedTask?.plan?.done, thread.planDone],
  );
  const planTotal = useMemo(
    () => (effectivePlanSteps.length > 0 ? effectivePlanSteps.length : (fetchedTask?.plan?.total ?? thread.planTotal ?? 0)),
    [effectivePlanSteps.length, fetchedTask?.plan?.total, thread.planTotal],
  );

  const outputs = useMemo(() => collectThreadOutputs(fetchedTask, thread), [fetchedTask, thread]);
  const liveScreenTarget = useMemo(() => resolveDesktopLiveScreen(state), [state]);

  const matchingApproval = useMemo(() => {
    if (!approvals?.length || thread.taskId == null) return null;
    return approvals.find((a) => a.state === "pending" && a.task === thread.taskId) ?? null;
  }, [approvals, thread.taskId]);

  const pendingSessionQuestion = useMemo(() => {
    for (let i = liveSession.steps.length - 1; i >= 0; i -= 1) {
      const s = liveSession.steps[i];
      if (s?.kind === "question" && s.questions?.length) return s.questions[0]!;
      if (s?.kind === "user") break;
    }
    return null;
  }, [liveSession.steps]);

  const decision = useMemo<ThreadDecisionView | null>(() => {
    if (edits.answeredDecisions[thread.id]) return null;
    if (matchingApproval) {
      return {
        question: matchingApproval.summary || "Approval required",
        context: matchingApproval.text || matchingApproval.stateReason || null,
        refLabel: thread.prNumber != null ? `PR #${thread.prNumber}` : null,
        options: ["Approve", "Deny"],
        approvalId: matchingApproval.id,
        approvalPayloadHash: matchingApproval.payloadHash,
      };
    }
    const taskDecision = fetchedTask?.decision ?? threadIssue?.decision;
    if (taskDecision) {
      const options = taskDecision.options ?? [];
      return {
        question: taskDecision.question ?? "Decision needed",
        context: taskDecision.context ?? null,
        refLabel: thread.prNumber != null ? `PR #${thread.prNumber}` : null,
        options: options.length > 0 ? options : ["Approve", "Ask for changes"],
      };
    }
    if (pendingSessionQuestion) {
      return {
        question: pendingSessionQuestion.question,
        context: pendingSessionQuestion.header ?? null,
        refLabel: null,
        options: pendingSessionQuestion.options.map((o) => o.label),
      };
    }
    return thread.group === "waiting" ? (thread.decision ?? null) : null;
  }, [
    edits.answeredDecisions,
    fetchedTask?.decision,
    matchingApproval,
    pendingSessionQuestion,
    thread.decision,
    thread.group,
    thread.id,
    thread.prNumber,
    threadIssue?.decision,
  ]);

  const decisionDraft = (fetchedTask?.decision ?? threadIssue?.decision)?.draft ?? null;
  const waitingSinceLabel = useMemo(
    () => formatWaitingSince((fetchedTask?.decision ?? threadIssue?.decision)?.asked ?? matchingApproval?.createdAt ?? null),
    [fetchedTask?.decision, matchingApproval?.createdAt, threadIssue?.decision],
  );
  const effectiveTitle = fetchedTask?.title || threadIssue?.title || thread.title;
  const effectiveGroup = thread.group;
  const isWorking = effectiveGroup === "working" || Boolean(liveSession.head?.running);
  const isWaiting = effectiveGroup === "waiting" || Boolean(pendingSessionQuestion);
  const isDiscussion = thread.kind === "discussion" && effectivePlanSteps.length === 0;
  const showPillBar = !isDiscussion || outputs.totalCount > 0 || liveScreenTarget !== null;

  const messages = useMemo<ThreadMessageView[]>(() => {
    const raw =
      fetchedMsgs && fetchedMsgs.length > 0
        ? fetchedMsgs.map((m) => {
            const matched = m.authorAgentId ? state?.agents?.find((a) => a.id === m.authorAgentId) : undefined;
            return {
              id: String(m.id),
              messageId: m.id,
              mine: m.mine,
              author: m.mine ? "You" : (matched?.name ?? m.authorAgentId ?? thread.workerName ?? "OpenSecond"),
              authorAgentId: m.authorAgentId ?? null,
              role: m.authorAgentId === "main" ? "Lead" : null,
              place: null,
              time: m.time,
              text: m.text,
              refs: undefined,
              blocks: m.blocks ?? undefined,
            };
          })
        : (thread.messages ?? []);
    return raw.filter((m) => !isLegacyRecheckMessage(m));
  }, [fetchedMsgs, state?.agents, thread.messages, thread.workerName]);
  const hasInlineDecision = useMemo(
    () => hasOpenInlineDecision(messages, thread.taskId ?? fetchedTask?.id ?? threadIssue?.id),
    [fetchedTask?.id, messages, thread.taskId, threadIssue?.id],
  );

  const effectiveAssigneeKind = fetchedDetail?.assigneeKind ?? thread.assigneeKind ?? (thread.assigneeAgentId ? "agent" : "human");
  const effectiveAssigneeAgentId = fetchedDetail?.assigneeAgentId ?? thread.assigneeAgentId ?? null;
  const effectiveAssigneeAgent = effectiveAssigneeAgentId ? state?.agents?.find((a) => a.id === effectiveAssigneeAgentId) : undefined;
  const assigneeLabel =
    effectiveAssigneeKind === "agent" && effectiveAssigneeAgentId ? (effectiveAssigneeAgent?.name ?? effectiveAssigneeAgentId) : "You";
  const effectiveBudgetCap =
    fetchedDetail?.budgetAllocatedCents ?? fetchedDetail?.work?.budgetAllocatedCents ?? thread.budgetAllocatedCents ?? null;
  const effectiveBudgetSpent = fetchedDetail?.budgetSpentCents ?? fetchedDetail?.work?.budgetSpentCents ?? thread.budgetSpentCents ?? 0;
  const showBudgetPill = effectiveBudgetCap != null && effectiveBudgetCap > 0;
  const threadAssignRef = canonicalThreadRef({ threadRoomId, taskId: thread.taskId, sessionId: activeSessionId }) ?? thread.id;
  const threadSpaceId = fetchedDetail?.spaceId ?? state?.rooms?.find((r) => r.id === roomId)?.space ?? 1;
  const navigateRoute = (route: DesktopRoute) => store.getState().navigate(route);
  const canReportInThread = Boolean(
    fetchedDetail?.canReport ??
    (threadRoomId != null ? state?.rooms?.find((r) => r.id === threadRoomId)?.canReport : undefined) ??
    state?.rooms?.find((r) => r.id === roomId)?.canReport,
  );
  const serverUnreachable = connectionMode === "offline";
  const openReportForThreadMessage = (
    view: ThreadMessageView,
    opts?: { localEntry?: DesktopOpsOutboxEntry | null; previousReportId?: number | null },
  ) => {
    if (!view.messageId || view.messageId <= 0) return;
    const match = fetchedMsgs?.find((m) => m.id === view.messageId);
    setReportingState({
      message: match ?? {
        id: view.messageId,
        mine: view.mine,
        text: view.text,
        time: view.time,
        at: new Date().toISOString(),
        blocks: view.blocks ? [...view.blocks] : undefined,
      },
      localEntry: opts?.localEntry ?? null,
      previousReportId: opts?.previousReportId ?? null,
    });
  };
  const retryThreadOpsReport = (messageId: number) => {
    store.getState().retryOpsReport(messageId);
  };
  const handleReportAgainFromCard = (block: IncidentReportBlock) => {
    setReportingState({
      message: {
        id: block.source.messageId,
        mine: block.source.authorKind === "owner",
        text: block.source.excerpt,
        time: formatOpsTime(block.source.messageAt),
        at: block.source.messageAt,
      },
      previousReportId: block.reportId,
    });
  };

  const inlineGroupIds = useMemo(() => {
    const ids = new Set<string>();
    for (const msg of fetchedMsgs ?? []) {
      for (const block of msg.blocks ?? []) {
        if (block.kind === "delegation_group" && block.payload && typeof block.payload === "object" && "groupId" in block.payload) {
          ids.add(String((block.payload as DelegationGroupBlock).groupId));
        }
      }
    }
    return ids;
  }, [fetchedMsgs]);
  const liveDelegationBlocks = useMemo<DelegationGroupBlock[]>(
    () =>
      delegationGroups
        .filter((g) => !inlineGroupIds.has(g.groupId))
        .map((g) => ({
          groupId: g.groupId,
          parentThreadId: g.parentThreadId,
          summaryTitle: g.summaryTitle ?? null,
          rollupPolicy: g.rollupPolicy,
          completed: g.children.filter((c) => c.state === "completed").length,
          failed: g.children.filter((c) => c.state === "failed").length,
          canceled: g.children.filter((c) => c.state === "canceled").length,
          total: g.expectedCount || g.children.length,
          children: g.children,
        })),
    [delegationGroups, inlineGroupIds],
  );
  const refreshThreadDetail = async () => {
    setTaskReloadTick((t) => t + 1);
    onRefreshThreads?.();
    const client = liveClient();
    const ref = canonicalThreadRef({ threadRoomId, taskId: thread.taskId, sessionId: activeSessionId });
    if (client && ref && typeof client.getThread === "function") {
      const detail = await client.getThread(ref);
      setFetchedDetail(detail);
      const page = threadDetailToTaskPage(detail);
      if (page) setFetchedTask(page);
      if (Array.isArray(detail.messages)) setFetchedMsgs(detail.messages);
    }
  };

  const fetchedTools = useMemo(() => sessionStepsToTools(liveSession.steps), [liveSession.steps]);
  const activeTools = fetchedTools.length > 0 ? fetchedTools : (thread.activeToolSteps ?? []);
  const resolutionDismissed = edits.dismissedResolutionIds.includes(thread.id) || edits.postedResolutionIds.includes(thread.id);
  const showResolutionBar = isDiscussion && !resolutionDismissed && Boolean(thread.consensusSummary || messages.length >= 2);

  const appendParentChannelMessage = (text: string) => {
    const now = new Date();
    const time = now.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    const msg: ChatMsg = {
      id: Math.floor(Date.now() % 1_000_000_000) + 100_000,
      mine: false,
      text,
      time,
      at: now.toISOString(),
    };
    store.getState().appendRoomMessages(roomId, [msg]);
  };

  const liveClient = () => (connectionMode === "preview" ? null : store.getState().getClient());
  const toastErr = (title: string, err: unknown, fallback = "Error") =>
    pushToast({ title, description: err instanceof Error ? err.message : fallback, tone: "danger" });

  const handleOpenLiveScreen = async () => {
    if (!liveScreenTarget) return;
    if (liveScreenTarget.kind === "browser") {
      store.getState().navigate({ kind: "browser" });
      return;
    }
    let snapshot = fallbackCloudVmSnapshot(liveScreenTarget.vmId, liveScreenTarget.hostname);
    const client = liveClient();
    if (client) {
      try {
        const list = await client.listCloudVms();
        const found = list.vms.find((v) => v.id === liveScreenTarget.vmId);
        if (found) snapshot = found;
      } catch {
        // Use minimal snapshot fallback so modal can still initiate signaling.
      }
    }
    setLiveScreenVm(snapshot);
    setLiveScreenOpen(true);
  };

  const handleStop = async () => {
    if (stopping) return;
    setStopping(true);
    try {
      const client = liveClient();
      if (!client) {
        patchRoomPreviewEdits(roomId, (prev) => ({ ...prev, stoppedThreadIds: [...prev.stoppedThreadIds, thread.id] }));
      } else {
        const ref = canonicalThreadRef({ threadRoomId, taskId: thread.taskId, sessionId: activeSessionId });
        await tryThreadRoute(ref, client.updateThread && ((r) => client.updateThread(r, { stop: true })), async () => {
          if (thread.taskId != null) await client.applySettings({ taskStop: thread.taskId });
          else if (activeSessionId) await client.stopSession(activeSessionId);
        });
        onRefreshThreads?.();
      }
      pushToast({ title: "Stopped worker", description: effectiveTitle, tone: "info" });
    } catch (err) {
      toastErr("Could not stop", err);
    } finally {
      setStopping(false);
    }
  };

  const handleStartNow = async () => {
    if (thread.taskId == null) return;
    try {
      const client = liveClient();
      if (client) {
        const ref = canonicalThreadRef({ threadRoomId, taskId: thread.taskId, sessionId: activeSessionId });
        await tryThreadRoute(ref, client.updateThread && ((r) => client.updateThread(r, { start: true })), () =>
          client.applySettings({ taskStart: thread.taskId! }),
        );
      }
      onRefreshThreads?.();
      pushToast({ title: "Started", description: effectiveTitle, tone: "success" });
    } catch (err) {
      toastErr("Could not start", err);
    }
  };

  const handleDecision = async (choice: string, index: number) => {
    if (!decision || deciding) return;
    setDeciding(true);
    const summaryText = `**${effectiveTitle}** — ${choice}${thread.prNumber != null ? ` (PR #${thread.prNumber})` : ""}.`;
    try {
      const client = liveClient();
      if (!client) {
        patchRoomPreviewEdits(roomId, (prev) => ({
          ...prev,
          answeredDecisions: { ...prev.answeredDecisions, [thread.id]: choice },
          repliesByThread: {
            ...prev.repliesByThread,
            [thread.id]: [
              ...(prev.repliesByThread[thread.id] ?? []),
              { id: `dec-${Date.now()}`, mine: true, author: "Alex", time: "just now", text: choice },
            ],
          },
        }));
        if (postSummary) appendParentChannelMessage(summaryText);
        pushToast({ title: choice, description: effectiveTitle, tone: "success" });
        return;
      }
      if (decision.approvalId != null && decision.approvalPayloadHash) {
        await client.decideApproval(decision.approvalId, index === 0 ? "approve" : "reject", decision.approvalPayloadHash);
      } else if (pendingSessionQuestion && !fetchedTask?.decision && !threadIssue?.decision) {
        await sendToThread(
          client,
          { threadRoomId, parentRoomId: roomId, taskId: thread.taskId, sessionId: activeSessionId, isWorking },
          { text: choice, files: [] },
        );
      } else if (thread.taskId != null) {
        const ref = canonicalThreadRef({ threadRoomId, taskId: thread.taskId, sessionId: activeSessionId });
        await tryThreadRoute(ref, client.updateThreadWork && ((r) => client.updateThreadWork(r, { decideChoice: choice })), () =>
          client.applySettings({ taskDecide: thread.taskId!, choice }),
        );
      }
      if (postSummary) {
        await client.postTalk({ room: roomId, text: summaryText, files: [] });
        await store
          .getState()
          .refreshRoomState(roomId)
          .catch(() => undefined);
      }
      onRefreshThreads?.();
      pushToast({ title: choice, description: effectiveTitle, tone: "success" });
    } catch (err) {
      toastErr("Action failed", err);
    } finally {
      setDeciding(false);
    }
  };

  const handlePostResolution = async () => {
    if (postingResolution) return;
    setPostingResolution(true);
    const summary = thread.consensusSummary ?? `${effectiveTitle} — agreed in thread.`;
    const channelText = `**${effectiveTitle}** — ${summary}`;
    try {
      const client = liveClient();
      if (!client) {
        appendParentChannelMessage(channelText);
        patchRoomPreviewEdits(roomId, (prev) => ({
          ...prev,
          postedResolutionIds: [...prev.postedResolutionIds, thread.id],
          facts: [
            {
              id: `mem-${Date.now()}`,
              category: "decisions",
              title: effectiveTitle,
              text: summary,
              source: `Saved from ${effectiveTitle}`,
              updated: new Date().toISOString(),
            },
            ...(prev.facts ?? []),
          ],
        }));
      } else {
        await client.postTalk({ room: roomId, text: channelText, files: [] });
        await client
          .applySettings({ factSet: { category: "decisions", title: effectiveTitle, text: summary, project: parentRoomName } })
          .catch(() => undefined);
        patchRoomPreviewEdits(roomId, (prev) => ({ ...prev, postedResolutionIds: [...prev.postedResolutionIds, thread.id] }));
        await store
          .getState()
          .refreshRoomState(roomId)
          .catch(() => undefined);
      }
      pushToast({ title: `Posted to #${parentRoomName}`, description: "Saved decision to channel memory.", tone: "success" });
    } catch (err) {
      toastErr("Could not post summary", err);
    } finally {
      setPostingResolution(false);
    }
  };

  const handleAttachFiles = async (files: FileList | null) => {
    if (!files || files.length === 0) return;
    const client = liveClient();
    for (const file of Array.from(files)) {
      if (!client) {
        setPendingFiles((prev) => [
          ...prev,
          { name: file.name, url: `preview://${file.name}`, kind: file.type.startsWith("image/") ? "image" : "file" },
        ]);
        continue;
      }
      try {
        const uploaded = await client.uploadFile(file, file.name, file.type || "application/octet-stream");
        setPendingFiles((prev) => [...prev, uploaded]);
      } catch (err) {
        toastErr("Upload failed", err, file.name);
      }
    }
  };

  const handleSend = async () => {
    const text = draft.trim();
    if ((!text && pendingFiles.length === 0) || sending) return;
    setSending(true);
    const filesToSend = pendingFiles;
    setDraft("");
    setPendingFiles([]);
    try {
      const client = liveClient();
      if (!client) {
        patchRoomPreviewEdits(roomId, (prev) => ({
          ...prev,
          repliesByThread: {
            ...prev.repliesByThread,
            [thread.id]: [
              ...(prev.repliesByThread[thread.id] ?? []),
              { id: `reply-${Date.now()}`, mine: true, author: "Alex", time: "just now", text },
            ],
          },
        }));
        return;
      }
      await sendToThread(
        client,
        { threadRoomId, parentRoomId: roomId, taskId: thread.taskId, sessionId: activeSessionId, isWorking },
        { text, files: filesToSend },
      );
      onRefreshThreads?.();
    } catch (err) {
      setDraft(text);
      setPendingFiles(filesToSend);
      toastErr("Could not send", err);
    } finally {
      setSending(false);
    }
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      handleSend().catch(() => undefined);
    }
  };

  const workerFirstName = (thread.workerName || "").trim();
  const placeholder = isWorking
    ? workerFirstName
      ? `Steer ${workerFirstName}, or add a note`
      : "Steer this thread, or add a note"
    : isWaiting
      ? "Reply or ask for changes"
      : "Reply to this thread";

  const firstUserMsg = !isDiscussion ? messages.find((m) => m.mine) : undefined;
  const workerMsgs = !isDiscussion ? messages.filter((m) => !m.mine) : [];
  const hasWorkerActivity =
    !isDiscussion &&
    (effectivePlanSteps.length > 0 ||
      (thread.milestones?.length ?? 0) > 0 ||
      activeTools.length > 0 ||
      Boolean(thread.activeHeadline) ||
      Boolean(liveSession.streamingText) ||
      Boolean(liveSession.thinkingText));
  const openingDiscussionMsg = isDiscussion ? messages[0] : undefined;
  const discussionReplies = isDiscussion ? messages.slice(1) : [];

  const pillCls = (active: boolean) =>
    cn(
      "inline-flex h-7 shrink-0 items-center gap-1.5 rounded-full border px-2.5 text-caption font-medium transition-colors",
      active
        ? "border-[var(--eh-border-heavy)] bg-[var(--eh-surface-raised)] text-[var(--eh-text)]"
        : "border-[var(--eh-border-subtle)] bg-transparent text-[var(--eh-text-muted)] hover:border-[var(--eh-border)] hover:text-[var(--eh-text)]",
    );

  const planBlock = (working: boolean) => (
    <InlinePlanBlock
      key={thread.id}
      steps={effectivePlanSteps}
      isWorking={working}
      forceOpen={planFocusTick > 0}
      summaryNote={thread.planSummaryNote}
      durationLabel={thread.planDurationLabel}
      onOpenExternal={onOpenExternal}
    />
  );

  const pillBtn = (
    id: string,
    icon: IconName,
    label: ReactNode,
    onClick: () => void,
    active = false,
    extraCls?: string,
    pressed?: boolean,
    dot?: boolean,
  ) => (
    <button type="button" data-testid={id} aria-pressed={pressed} onClick={onClick} className={cn(pillCls(active), extraCls)}>
      {dot && <span aria-hidden="true" className="h-1.5 w-1.5 rounded-full bg-[var(--eh-success)]" />}
      {smIcon(icon)}
      <span>{label}</span>
    </button>
  );

  return (
    <div
      data-testid="thread-detail-view"
      data-thread-pane="true"
      className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]"
    >
      {/* Clean single header line: close (or back), title + status, expand to full width, Thread actions menu */}
      <header
        className={cn(
          "flex shrink-0 items-center gap-2.5 border-b border-[var(--eh-border-subtle)]",
          w1 ? "h-[60px] pr-[18px] pl-6" : "h-[60px] pr-3 pl-4",
        )}
      >
        <IconButton
          size="sm"
          variant="ghost"
          data-testid={closeTestId}
          aria-label={w1 ? "Close thread" : "Back to threads"}
          className="-ml-2"
          icon={<Icon name={w1 ? "x" : "chevron-left"} className="h-4 w-4" />}
          onClick={onBack}
        />
        <div className="flex min-w-0 flex-1 items-center gap-2">
          <span data-testid={titleTestId} className="truncate text-header font-semibold tracking-[-0.015em] text-[var(--eh-text)]">
            {effectiveTitle}
          </span>
          {isWorking && (
            <span className={HEADER_STATUS_CLS}>
              <span aria-hidden="true" className={GREEN_DOT_CLS} />
              <span>Working</span>
            </span>
          )}
          {sseConnected && (
            <span data-testid="thread-sse-live" className="shrink-0 text-micro font-medium text-[var(--eh-success)]">
              Live
            </span>
          )}
          {isWaiting && (
            <span
              data-testid="thread-status-pill"
              className="text-caption inline-flex h-6 shrink-0 items-center gap-1.5 rounded-full border bg-[var(--eh-sun-soft)] px-2.5 whitespace-nowrap"
              style={{ borderColor: "color-mix(in srgb, var(--eh-sun) 38%, transparent)" }}
            >
              <span aria-hidden="true" className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--eh-sun)]" />
              <span className="font-semibold text-[var(--eh-sun-text)]">Needs you</span>
              {waitingSinceLabel && <span className="font-medium text-[var(--eh-text-muted)]">· {waitingSinceLabel}</span>}
            </span>
          )}
          {isDiscussion && (
            <span className="inline-flex min-w-0 items-center gap-1.5 text-list text-[var(--eh-text-faint)]">
              <span>
                {thread.repliesCount} {thread.repliesCount === 1 ? "reply" : "replies"}
              </span>
              <span aria-hidden="true">·</span>
              <span className="truncate">in #{parentRoomName}</span>
            </span>
          )}
          {effectiveGroup === "resolved" && !isDiscussion && (
            <span className="inline-flex shrink-0 items-center gap-1.5 text-list text-[var(--eh-text-faint)]">Resolved</span>
          )}
          <div className="relative shrink-0">
            <button
              type="button"
              data-testid="thread-assignee-chip"
              aria-expanded={assignOpen}
              onClick={() => setAssignOpen((open) => !open)}
              className={cn(
                "inline-flex h-6 shrink-0 items-center gap-1.5 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/60 px-2 text-caption font-medium text-[var(--eh-text-muted)] transition-colors hover:border-[var(--eh-border)] hover:text-[var(--eh-text)]",
                assignOpen && "border-[var(--eh-border-heavy)] text-[var(--eh-text)]",
              )}
            >
              {effectiveAssigneeKind === "agent" && effectiveAssigneeAgentId ? (
                <CastTile role={roleForWho(effectiveAssigneeAgent?.name ?? effectiveAssigneeAgentId)} size={14} radius={4} />
              ) : (
                <Icon name="user" className="h-3 w-3" aria-hidden="true" />
              )}
              <span className="max-w-[96px] truncate">{assigneeLabel}</span>
              <Icon name="chevron-down" className="h-3 w-3 opacity-70" aria-hidden="true" />
            </button>
            {assignOpen && (
              <Suspense fallback={null}>
                <LazyAssignThreadPopover
                  threadRef={threadAssignRef}
                  spaceId={threadSpaceId}
                  assigneeKind={effectiveAssigneeKind}
                  assigneeAgentId={effectiveAssigneeAgentId}
                  agents={state?.agents ?? []}
                  onAssigned={(res) => {
                    setFetchedDetail((prev) =>
                      prev
                        ? {
                            ...prev,
                            assigneeKind: res.assigneeKind,
                            assigneeAgentId: res.assigneeAgentId ?? null,
                            fenceToken: res.fenceToken,
                          }
                        : prev,
                    );
                    onRefreshThreads?.();
                  }}
                  onRefreshThread={refreshThreadDetail}
                  onClose={() => setAssignOpen(false)}
                />
              </Suspense>
            )}
          </div>
          {showBudgetPill && (
            <span
              data-testid="thread-budget-pill"
              className="inline-flex h-6 shrink-0 items-center rounded-full border border-[var(--eh-border-subtle)] px-2 text-micro tabular-nums text-[var(--eh-text-faint)]"
            >
              ${(effectiveBudgetSpent / 100).toFixed(2)} / ${(effectiveBudgetCap / 100).toFixed(2)}
            </span>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-1">
          <IconButton
            size="sm"
            variant="ghost"
            data-testid="sidebar-expand-toggle"
            aria-label={expanded ? "Restore sidebar width" : w1 ? "Full width" : "Expand thread"}
            tooltip={expanded ? "Restore width" : "Full width"}
            icon={<Icon name={expanded ? "minimize" : "maximize"} className="h-4 w-4" />}
            onClick={onToggleExpand}
          />
          {!w1 && (
            <DropdownMenu
              align="end"
              aria-label="Thread actions"
              items={[
                ...(thread.taskId != null
                  ? [
                      {
                        id: "run-on-device",
                        label: "Run on device…",
                        icon: smIcon("laptop"),
                        onSelect: () =>
                          store.getState().openTaskLauncher({
                            mode: "run",
                            taskId: thread.taskId!,
                            title: effectiveTitle,
                          }),
                      },
                    ]
                  : []),
                ...(isWorking
                  ? [
                      {
                        id: "stop-thread",
                        label: "Stop",
                        icon: smIcon("square"),
                        onSelect: () => {
                          handleStop().catch(() => undefined);
                        },
                      },
                    ]
                  : thread.taskId != null && effectiveGroup !== "resolved"
                    ? [
                        {
                          id: "start-thread",
                          label: "Start now",
                          icon: smIcon("play"),
                          onSelect: () => {
                            handleStartNow().catch(() => undefined);
                          },
                        },
                      ]
                    : []),
                {
                  id: "toggle-resolved",
                  label: effectiveGroup === "resolved" ? "Reopen thread" : "Mark resolved",
                  icon: smIcon("check-circle"),
                  onSelect: () => {
                    const resolved = effectiveGroup === "resolved";
                    patchRoomPreviewEdits(roomId, (prev) => ({
                      ...prev,
                      resolvedThreadIds: resolved
                        ? prev.resolvedThreadIds.filter((id) => id !== thread.id)
                        : [...prev.resolvedThreadIds, thread.id],
                      reopenedThreadIds: resolved
                        ? [...prev.reopenedThreadIds, thread.id]
                        : prev.reopenedThreadIds.filter((id) => id !== thread.id),
                    }));
                    pushToast({ title: resolved ? "Thread reopened" : "Thread resolved", tone: "info" });
                  },
                },
                { kind: "separator", id: "sep" },
                {
                  id: "close-sidebar",
                  label: "Close thread pane",
                  icon: smIcon("x"),
                  onSelect: onCloseSidebar,
                },
              ]}
              trigger={({ toggle, ...aria }) => (
                <IconButton
                  size="sm"
                  variant="ghost"
                  data-testid="thread-menu-trigger"
                  aria-label="Thread actions"
                  icon={smIcon("more-horizontal")}
                  onClick={toggle}
                  {...aria}
                />
              )}
            />
          )}
          {w1 && <SunMoonToggle />}
          {linuxControls}
        </div>
      </header>

      {/* Compact second-screen pill strip: Plan, Outputs, Details, and Live Screen when active */}
      {showPillBar && (
        <div
          data-testid="thread-pill-bar"
          className="flex shrink-0 items-center gap-1.5 overflow-x-auto border-b border-[var(--eh-border-subtle)] px-6 py-2"
        >
          {effectivePlanSteps.length > 0 &&
            pillBtn(
              "thread-pill-plan",
              "check-circle",
              <span className="tabular-nums">
                Plan · {planDone}/{planTotal}
              </span>,
              () => {
                setActiveSubPanel("none");
                setPlanFocusTick((t) => t + 1);
                planRef.current?.scrollIntoView?.({ behavior: "smooth", block: "nearest" });
              },
              activeSubPanel === "none" && planFocusTick > 0,
            )}
          {pillBtn(
            "thread-pill-outputs",
            "file-text",
            outputs.totalCount > 0 ? `Outputs · ${outputs.totalCount}` : "Outputs",
            () => setActiveSubPanel((cur) => (cur === "outputs" ? "none" : "outputs")),
            activeSubPanel === "outputs",
            undefined,
            activeSubPanel === "outputs",
          )}
          {pillBtn(
            "thread-pill-details",
            "info",
            "Details",
            () => setActiveSubPanel((cur) => (cur === "details" ? "none" : "details")),
            activeSubPanel === "details",
            undefined,
            activeSubPanel === "details",
          )}
          {liveScreenTarget &&
            pillBtn(
              "thread-pill-live-screen",
              "monitor",
              liveScreenTarget.label,
              () => {
                handleOpenLiveScreen().catch(() => undefined);
              },
              false,
              "border-[var(--eh-border-heavy)] text-[var(--eh-text)]",
              undefined,
              true,
            )}
        </div>
      )}

      {/* Scrollable thread conversation stream */}
      <div className="min-h-0 flex-1 overflow-y-auto px-6 pt-5 pb-4">
        <div className="flex flex-col gap-[22px]">
          {activeSubPanel === "outputs" && (
            <Suspense fallback={<div className="text-caption text-[var(--eh-text-faint)]">Loading outputs…</div>}>
              <LazyThreadOutputsPanel outputs={outputs} onOpenExternal={onOpenExternal} />
            </Suspense>
          )}
          {activeSubPanel === "details" && (
            <ThreadDetailsPanel
              roomId={roomId}
              thread={thread}
              fetchedTask={fetchedTask}
              issue={threadIssue}
              onTaskUpdated={() => {
                setTaskReloadTick((t) => t + 1);
                onRefreshThreads?.();
              }}
            />
          )}

          {isDiscussion ? (
            <>
              {openingDiscussionMsg &&
                (openingDiscussionMsg.mine ? (
                  <UserBubble
                    message={openingDiscussionMsg}
                    text={openingDiscussionMsg.text}
                    canReport={canReportInThread}
                    localOpsReport={openingDiscussionMsg.messageId ? (opsOutboxByMessage[openingDiscussionMsg.messageId] ?? null) : null}
                    serverUnreachable={serverUnreachable}
                    onReport={openReportForThreadMessage}
                    onRetryOpsReport={retryThreadOpsReport}
                    onReportAgainFromCard={handleReportAgainFromCard}
                    roomId={threadRoomId ?? roomId}
                    onNavigate={navigateRoute}
                    onOpenLink={onOpenExternal}
                  />
                ) : (
                  <ThreadTurn
                    message={openingDiscussionMsg}
                    roomId={threadRoomId ?? roomId}
                    canReport={canReportInThread}
                    localOpsReport={openingDiscussionMsg.messageId ? (opsOutboxByMessage[openingDiscussionMsg.messageId] ?? null) : null}
                    serverUnreachable={serverUnreachable}
                    onReport={openReportForThreadMessage}
                    onRetryOpsReport={retryThreadOpsReport}
                    onReportAgainFromCard={handleReportAgainFromCard}
                    onDecisionAnswered={() => {
                      refreshThreadDetail().catch(() => undefined);
                    }}
                    onNavigate={navigateRoute}
                    onOpenLink={onOpenExternal}
                  />
                ))}

              {discussionReplies.length > 0 && (
                <div className="text-meta text-[var(--eh-text-faint)]">
                  {thread.repliesCount} {thread.repliesCount === 1 ? "reply" : "replies"}
                </div>
              )}

              {discussionReplies.map((reply) =>
                reply.mine ? (
                  <UserBubble
                    key={reply.id}
                    message={reply}
                    text={reply.text}
                    canReport={canReportInThread}
                    localOpsReport={reply.messageId ? (opsOutboxByMessage[reply.messageId] ?? null) : null}
                    serverUnreachable={serverUnreachable}
                    onReport={openReportForThreadMessage}
                    onRetryOpsReport={retryThreadOpsReport}
                    onReportAgainFromCard={handleReportAgainFromCard}
                    roomId={threadRoomId ?? roomId}
                    onNavigate={navigateRoute}
                    onOpenLink={onOpenExternal}
                  />
                ) : (
                  <ThreadTurn
                    key={reply.id}
                    message={reply}
                    roomId={threadRoomId ?? roomId}
                    canReport={canReportInThread}
                    localOpsReport={reply.messageId ? (opsOutboxByMessage[reply.messageId] ?? null) : null}
                    serverUnreachable={serverUnreachable}
                    onReport={openReportForThreadMessage}
                    onRetryOpsReport={retryThreadOpsReport}
                    onReportAgainFromCard={handleReportAgainFromCard}
                    onDecisionAnswered={() => {
                      refreshThreadDetail().catch(() => undefined);
                    }}
                    onNavigate={navigateRoute}
                    onOpenLink={onOpenExternal}
                  />
                ),
              )}
            </>
          ) : (
            <>
              {firstUserMsg && (
                <UserBubble
                  message={firstUserMsg}
                  text={firstUserMsg.text}
                  canReport={canReportInThread}
                  localOpsReport={firstUserMsg.messageId ? (opsOutboxByMessage[firstUserMsg.messageId] ?? null) : null}
                  serverUnreachable={serverUnreachable}
                  onReport={openReportForThreadMessage}
                  onRetryOpsReport={retryThreadOpsReport}
                  onReportAgainFromCard={handleReportAgainFromCard}
                  roomId={threadRoomId ?? roomId}
                  onNavigate={navigateRoute}
                  onOpenLink={onOpenExternal}
                />
              )}

              {isWorking && hasWorkerActivity && (
                <ThreadTurn
                  message={
                    workerMsgs[0] ?? {
                      id: "worker",
                      mine: false,
                      author: thread.workerName || "Coding Worker",
                      place: thread.workerPlace,
                      time: "",
                      text: liveSession.streamingText || thread.activeHeadline || "",
                    }
                  }
                  teammate={thread.teammate ?? thread.workerName}
                  roomId={threadRoomId ?? roomId}
                  canReport={canReportInThread}
                  localOpsReport={workerMsgs[0]?.messageId ? (opsOutboxByMessage[workerMsgs[0].messageId] ?? null) : null}
                  serverUnreachable={serverUnreachable}
                  onReport={openReportForThreadMessage}
                  onRetryOpsReport={retryThreadOpsReport}
                  onReportAgainFromCard={handleReportAgainFromCard}
                  onDecisionAnswered={() => {
                    refreshThreadDetail().catch(() => undefined);
                  }}
                  onNavigate={navigateRoute}
                  onOpenLink={onOpenExternal}
                  action={
                    <Button
                      size="sm"
                      variant="secondary"
                      data-testid="thread-stop-btn"
                      disabled={stopping}
                      className="h-8 px-[13px] text-list"
                      iconLeft={<Icon name="square" weight="fill" className="h-3 w-3" aria-hidden="true" />}
                      onClick={() => {
                        handleStop().catch(() => undefined);
                      }}
                    >
                      Stop
                    </Button>
                  }
                >
                  <div ref={planRef} className="mt-3">
                    {planBlock(true)}
                  </div>
                  {liveSession.thinkingText && (
                    <div data-testid="thread-live-thinking" className="mt-2 truncate text-caption italic text-[var(--eh-text-faint)]">
                      {liveSession.thinkingText}
                    </div>
                  )}
                  {workerMsgs[0] && liveSession.streamingText && (
                    <div data-testid="thread-live-stream" className="mt-2 text-chat leading-[1.55] text-[var(--eh-text)]">
                      <Markdown source={liveSession.streamingText} onOpenLink={onOpenExternal} />
                    </div>
                  )}
                  {((thread.milestones?.length ?? 0) > 0 || activeTools.length > 0 || (workerMsgs[0] && thread.activeHeadline)) && (
                    <div className="mt-4 grid">
                      {(thread.milestones ?? []).map((ms) => (
                        <MilestoneRow key={ms.id} milestone={ms} />
                      ))}
                      {workerMsgs[0] && thread.activeHeadline && (
                        <div className="flex h-[31px] items-center gap-2.5 text-tab font-medium text-[var(--eh-text)]">
                          <span aria-hidden="true" className={cn("ml-1 shrink-0", GREEN_DOT_CLS)} />
                          <span className="truncate">{thread.activeHeadline}</span>
                        </div>
                      )}
                      {activeTools.map((step) => (
                        <ToolStepRow key={step.id} step={step} />
                      ))}
                    </div>
                  )}
                </ThreadTurn>
              )}

              {!isWorking && effectivePlanSteps.length > 0 && <div ref={planRef}>{planBlock(false)}</div>}

              {(isWorking && hasWorkerActivity ? workerMsgs.slice(1) : workerMsgs).map((msg) => (
                <ThreadTurn
                  key={msg.id}
                  message={msg}
                  teammate={msg.authorAgentId ?? thread.teammate ?? msg.author}
                  roomId={threadRoomId ?? roomId}
                  canReport={canReportInThread}
                  localOpsReport={msg.messageId ? (opsOutboxByMessage[msg.messageId] ?? null) : null}
                  serverUnreachable={serverUnreachable}
                  onReport={openReportForThreadMessage}
                  onRetryOpsReport={retryThreadOpsReport}
                  onReportAgainFromCard={handleReportAgainFromCard}
                  onDecisionAnswered={() => {
                    refreshThreadDetail().catch(() => undefined);
                  }}
                  onNavigate={navigateRoute}
                  onOpenLink={onOpenExternal}
                />
              ))}

              {liveDelegationBlocks.map((block) => (
                <Suspense key={block.groupId} fallback={null}>
                  <LazyDelegationGroupCard
                    block={block}
                    roomId={roomId}
                    onGroupUpdated={() => {
                      setTaskReloadTick((t) => t + 1);
                      onRefreshThreads?.();
                    }}
                  />
                </Suspense>
              ))}

              {messages
                .filter((m) => m.mine && m.id !== firstUserMsg?.id)
                .map((msg) => (
                  <UserBubble
                    key={msg.id}
                    message={msg}
                    text={msg.text}
                    canReport={canReportInThread}
                    localOpsReport={msg.messageId ? (opsOutboxByMessage[msg.messageId] ?? null) : null}
                    serverUnreachable={serverUnreachable}
                    onReport={openReportForThreadMessage}
                    onRetryOpsReport={retryThreadOpsReport}
                    onReportAgainFromCard={handleReportAgainFromCard}
                    roomId={threadRoomId ?? roomId}
                    onNavigate={navigateRoute}
                    onOpenLink={onOpenExternal}
                  />
                ))}

              {isWaiting && decision && (!hasInlineDecision || Boolean(matchingApproval)) && (
                <div
                  data-testid="thread-waiting-callout"
                  className="flex flex-col gap-3 rounded-[var(--eh-radius-card)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)]/55 p-4"
                >
                  <div className="flex items-center justify-between gap-2 text-caption">
                    <span className="inline-flex items-center gap-1.5 font-medium text-[var(--eh-warn-text)]">
                      <span aria-hidden="true" className="h-1.5 w-1.5 rounded-full bg-[var(--eh-warn)]" />
                      <span>Waiting on you</span>
                    </span>
                    {decision.refLabel && <span className="tabular-nums text-[var(--eh-text-faint)]">{decision.refLabel}</span>}
                  </div>
                  <div className="flex flex-col gap-1">
                    <div className="text-body font-semibold text-[var(--eh-text)]">{decision.question}</div>
                    {decision.context && <p className="text-caption leading-relaxed text-[var(--eh-text-muted)]">{decision.context}</p>}
                  </div>
                  {decisionDraft && (
                    <div className="flex flex-col gap-1.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-2">
                      <div className="flex items-center justify-between text-micro text-[var(--eh-text-faint)]">
                        <span>Draft message</span>
                        <button
                          type="button"
                          onClick={() => {
                            copyToClipboard(decisionDraft)
                              .then((ok) => ok && pushToast({ title: "Copied draft", tone: "info" }))
                              .catch(() => undefined);
                          }}
                          className="font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
                        >
                          Copy
                        </button>
                      </div>
                      <p className="whitespace-pre-wrap text-caption text-[var(--eh-text)]">{decisionDraft}</p>
                    </div>
                  )}
                  <div className="flex flex-wrap items-center gap-2 pt-0.5">
                    {decision.options.map((opt, idx) => (
                      <Button
                        key={opt}
                        size="sm"
                        variant={idx === 0 ? "yes" : "secondary"}
                        disabled={deciding}
                        data-testid={`thread-decision-opt-${idx}`}
                        onClick={() => {
                          handleDecision(opt, idx).catch(() => undefined);
                        }}
                      >
                        {opt}
                      </Button>
                    ))}
                    <div className="ml-auto flex items-center">
                      <Checkbox
                        data-testid="thread-post-summary-checkbox"
                        checked={postSummary}
                        onCheckedChange={setPostSummary}
                        label={`Post summary to #${parentRoomName}`}
                      />
                    </div>
                  </div>
                </div>
              )}
            </>
          )}
        </div>
      </div>

      {showResolutionBar && (
        <div
          data-testid="thread-resolution-bar"
          className="mx-3 mb-2 flex shrink-0 items-center justify-between gap-3 rounded-[var(--eh-radius-card)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/65 px-3.5 py-2.5"
        >
          <div className="min-w-0 flex-1">
            <div className="truncate text-list font-semibold text-[var(--eh-text)]">{thread.consensusSummary ?? "Ready to wrap up?"}</div>
            <div className="truncate text-caption text-[var(--eh-text-muted)]">Post to channel &amp; save to memory?</div>
          </div>
          <div className="flex shrink-0 items-center gap-1.5">
            <Button
              size="sm"
              variant="ghost"
              data-testid="thread-keep-talking-btn"
              onClick={() =>
                patchRoomPreviewEdits(roomId, (prev) => ({
                  ...prev,
                  dismissedResolutionIds: [...prev.dismissedResolutionIds, thread.id],
                }))
              }
            >
              Keep talking
            </Button>
            <Button
              size="sm"
              variant="primary"
              data-testid="thread-post-channel-btn"
              loading={postingResolution}
              onClick={() => {
                handlePostResolution().catch(() => undefined);
              }}
            >
              Post to channel
            </Button>
          </div>
        </div>
      )}

      {/* Single unified composer dispatching via sendToThread() */}
      <div className="shrink-0 px-6 pb-[18px]">
        <div className="flex flex-col rounded-[20px] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] pt-3.5 pr-3 pb-2.5 pl-[18px] eh-w1-lift transition-colors focus-within:border-[var(--eh-border-heavy)] hover:border-[var(--eh-border-heavy)]">
          {pendingFiles.length > 0 && (
            <div className="mb-2 flex flex-wrap gap-1.5">
              {pendingFiles.map((f, idx) => (
                <span
                  key={`${f.name}-${idx}`}
                  className="inline-flex items-center gap-1 rounded-[var(--eh-radius-sm)] bg-[var(--eh-surface-raised)] px-2 py-0.5 text-micro text-[var(--eh-text-muted)]"
                >
                  <Icon name="paperclip" className="h-3 w-3" aria-hidden="true" />
                  <span className="max-w-[140px] truncate">{f.name}</span>
                  <button
                    type="button"
                    aria-label={`Remove ${f.name}`}
                    onClick={() => setPendingFiles((prev) => prev.filter((_, i) => i !== idx))}
                    className="text-[var(--eh-text-faint)] hover:text-[var(--eh-text)]"
                  >
                    <Icon name="x" className="h-2.5 w-2.5" aria-hidden="true" />
                  </button>
                </span>
              ))}
            </div>
          )}

          <textarea
            data-testid="thread-composer-input"
            rows={1}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={handleKeyDown}
            placeholder={placeholder}
            aria-label={placeholder}
            className="w-full resize-none bg-transparent text-chat leading-[1.5] text-[var(--eh-text)] placeholder:text-[var(--eh-text-faint)] focus:outline-none"
          />

          <div className="mt-2.5 -ml-2 flex items-center gap-0.5">
            <input
              ref={fileInputRef}
              type="file"
              multiple
              className="hidden"
              onChange={(e) => {
                handleAttachFiles(e.target.files).catch(() => undefined);
                e.target.value = "";
              }}
            />
            <IconButton
              size="sm"
              variant="ghost"
              aria-label="Attach file"
              icon={<Icon name="plus" className="h-4 w-4" aria-hidden="true" />}
              onClick={() => fileInputRef.current?.click()}
            />
            <IconButton
              size="sm"
              variant="ghost"
              aria-label="Apps"
              icon={<Icon name="layout-grid" className="h-4 w-4" aria-hidden="true" />}
              onClick={() => store.getState().navigate({ kind: "connections" })}
            />
            <span className="flex-1" />
            {isWorking && <span className="mr-1.5 text-meta text-[var(--eh-text-faint)]">Sent after this step</span>}
            <button
              type="button"
              data-testid="thread-composer-send"
              aria-label="Send thread message"
              disabled={sending || (!draft.trim() && pendingFiles.length === 0)}
              onClick={() => {
                handleSend().catch(() => undefined);
              }}
              className={cn(
                "ml-1 inline-flex h-[34px] w-[34px] items-center justify-center rounded-full transition-colors",
                draft.trim() || pendingFiles.length > 0
                  ? "bg-[var(--eh-cta)] text-[var(--eh-cta-fg)] hover:bg-[var(--eh-cta-hover)]"
                  : "bg-[var(--eh-pressed)] text-[var(--eh-text-muted)]",
              )}
            >
              <Icon name="arrow-up" className="h-4 w-4" aria-hidden="true" />
            </button>
          </div>
        </div>
      </div>

      {liveScreenOpen && liveScreenVm && (
        <Suspense fallback={null}>
          <LazyLiveScreenModal
            open={liveScreenOpen}
            vm={liveScreenVm}
            onOpenChange={(open) => {
              setLiveScreenOpen(open);
              if (!open) setLiveScreenVm(null);
            }}
          />
        </Suspense>
      )}
      {reportingState && (
        <Suspense fallback={null}>
          <LazyReportToOpsDialog
            message={reportingState.message}
            roomId={threadRoomId ?? roomId}
            roomName={thread.title || parentRoomName}
            spaceName={spaces.find((s) => s.id === threadSpaceId)?.name}
            localEntry={reportingState.localEntry ?? null}
            previousReportId={reportingState.previousReportId ?? null}
            onClose={() => setReportingState(null)}
          />
        </Suspense>
      )}
    </div>
  );
}
